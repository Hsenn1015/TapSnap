import AVFoundation
import Foundation

public struct RecordingTimeRange: Equatable, Sendable {
    public let start: TimeInterval
    public let end: TimeInterval
    public var duration: TimeInterval { end - start }
    public var cmTimeRange: CMTimeRange {
        CMTimeRange(start: CMTime(seconds: start, preferredTimescale: 60_000),
                    duration: CMTime(seconds: duration, preferredTimescale: 60_000))
    }

    public init(start: TimeInterval, end: TimeInterval) throws {
        guard start.isFinite, end.isFinite, start >= 0, end > start else { throw VideoTrimError.invalidRange }
        self.start = start
        self.end = end
    }
}

public enum VideoTrimError: LocalizedError {
    case invalidRange, unavailable, failed(String)
    public var errorDescription: String? {
        switch self {
        case .invalidRange: return "裁剪起止时间无效"
        case .unavailable: return "此视频无法导出片段"
        case .failed(let message): return "片段导出失败：\(message)"
        }
    }
}

public enum VideoTrimmer {
    /// AVFoundation 允许正在导出的会话被另一线程取消；其它属性仍只在导出任务中访问。
    private final class Cancellation: @unchecked Sendable {
        let session: AVAssetExportSession
        init(_ session: AVAssetExportSession) { self.session = session }
        func cancel() { session.cancelExport() }
    }

    /// 保留选区内的音视频，重新编码以避免非关键帧起点产生多余画面。
    public static func export(videoURL: URL, to outputURL: URL, range: RecordingTimeRange,
                              annotations: [RecordingAnnotation] = [],
                              studio: RecordingStudioSettings = .raw,
                              progress: (@Sendable (Double) -> Void)? = nil) async throws {
        guard videoURL.standardizedFileURL != outputURL.standardizedFileURL else { throw VideoTrimError.invalidRange }
        try Task.checkCancellation()
        let asset = AVURLAsset(url: videoURL)
        let duration = try await asset.load(.duration).seconds
        guard duration.isFinite, range.end <= duration + 0.001 else { throw VideoTrimError.invalidRange }
        try Task.checkCancellation()

        // 处理音频编辑（静音、增益 0-200%、立体声转单声道）时使用 AVMutableComposition 重组音轨。
        let exportAsset: AVAsset
        let exportTimeRange: CMTimeRange
        let timeOffset: TimeInterval
        var processedAudioURL: URL?
        defer {
            if let processedAudioURL { try? FileManager.default.removeItem(at: processedAudioURL) }
        }

        if !studio.audio.isIdentity {
            let composition = AVMutableComposition()
            guard let sourceVideo = try await asset.loadTracks(withMediaType: .video).first,
                  let compVideo = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
            else { throw VideoTrimError.unavailable }
            try compVideo.insertTimeRange(range.cmTimeRange, of: sourceVideo, at: .zero)
            compVideo.preferredTransform = try await sourceVideo.load(.preferredTransform)

            if !studio.audio.isMuted {
                if let audioURL = try await RecordingAudioProcessor.renderProcessedAudio(from: asset, range: range, edits: studio.audio) {
                    processedAudioURL = audioURL
                    let audioAsset = AVURLAsset(url: audioURL)
                    if let processedTrack = try await audioAsset.loadTracks(withMediaType: .audio).first,
                       let compAudio = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
                        let audioDur = try await audioAsset.load(.duration)
                        let insertDur = CMTimeMinimum(audioDur, range.cmTimeRange.duration)
                        try compAudio.insertTimeRange(CMTimeRange(start: .zero, duration: insertDur), of: processedTrack, at: .zero)
                    }
                }
            }
            exportAsset = composition
            exportTimeRange = CMTimeRange(start: .zero, duration: range.cmTimeRange.duration)
            timeOffset = range.start
        } else {
            exportAsset = asset
            exportTimeRange = range.cmTimeRange
            timeOffset = 0
        }

        guard let exporter = AVAssetExportSession(asset: exportAsset, presetName: AVAssetExportPresetHighestQuality),
              exporter.supportedFileTypes.contains(.mp4) else { throw VideoTrimError.unavailable }
        let temporary = outputURL.deletingLastPathComponent().appendingPathComponent(".tapsnap-trim-\(UUID().uuidString).mp4")
        defer { try? FileManager.default.removeItem(at: temporary) }
        exporter.outputURL = temporary
        exporter.outputFileType = .mp4
        exporter.timeRange = exportTimeRange

        let rawEdits = annotations.filter { $0.range.start < range.end && range.start < $0.range.end }
        let shiftedEdits: [RecordingAnnotation]
        let shiftedStudio: RecordingStudioSettings
        if timeOffset > 0 {
            shiftedEdits = rawEdits.compactMap { item in
                let s = max(0, item.range.start - timeOffset)
                let e = max(s + 0.001, item.range.end - timeOffset)
                guard let newRange = try? RecordingTimeRange(start: s, end: e) else { return nil }
                var copy = item
                copy.range = newRange
                return copy
            }
            var sCopy = studio
            sCopy.zoomSegments = studio.zoomSegments.compactMap { seg in
                let s = max(0, seg.start - timeOffset)
                let e = seg.end - timeOffset
                guard e > s + 0.05 else { return nil }
                var copy = seg
                copy.start = s
                copy.end = e
                return copy
            }
            shiftedStudio = sCopy
        } else {
            shiftedEdits = rawEdits
            shiftedStudio = studio
        }

        if !shiftedStudio.isVideoIdentity {
            exporter.videoComposition = try await RecordingStudioRenderer.composition(
                for: exportAsset,
                settings: shiftedStudio,
                annotations: shiftedEdits
            )
        } else if !shiftedEdits.isEmpty {
            exporter.videoComposition = try await RecordingAnnotationRenderer.composition(for: exportAsset, annotations: shiftedEdits)
        }
        try Task.checkCancellation()
        let cancellation = Cancellation(exporter)
        progress?(0)
        let progressTask: Task<Void, Never>? = progress.map { callback in
            Task.detached(priority: .utility) {
                while !Task.isCancelled {
                    let current = Double(cancellation.session.progress)
                    callback(min(0.99, max(0, current)))
                    try? await Task.sleep(nanoseconds: 60_000_000)
                }
            }
        }
        defer { progressTask?.cancel() }
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                exporter.exportAsynchronously { continuation.resume() }
            }
        } onCancel: { cancellation.cancel() }
        progressTask?.cancel()
        try Task.checkCancellation()
        guard exporter.status == .completed else {
            throw VideoTrimError.failed(exporter.error?.localizedDescription ?? "编码器未完成")
        }
        if FileManager.default.fileExists(atPath: outputURL.path) {
            _ = try FileManager.default.replaceItemAt(outputURL, withItemAt: temporary)
        } else {
            try FileManager.default.moveItem(at: temporary, to: outputURL)
        }
        progress?(1)
    }
}
