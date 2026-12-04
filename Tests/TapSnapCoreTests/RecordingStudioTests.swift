import AppKit
import AVFoundation
import CoreGraphics
import ImageIO
import os
import TapSnapCore
import TapSnapMedia
import XCTest
@testable import TapSnapApp

final class RecordingStudioTests: XCTestCase {
    func testAutoZoomPlannerClustersNearbyClicksAndAvoidsOverlap() {
        let clicks: [RecordingClickSample] = [
            .init(time: 1.0, x: 0.30, y: 0.40),
            .init(time: 1.5, x: 0.34, y: 0.42),
            .init(time: 4.5, x: 0.78, y: 0.22),
        ]
        let segments = RecordingAutoZoomPlanner.generateSegments(from: clicks, duration: 8.0)
        XCTAssertEqual(segments.count, 2)
        XCTAssertLessThan(segments[0].end, segments[1].start)
        XCTAssertEqual(segments[0].focusX, 0.32, accuracy: 0.01)
        XCTAssertEqual(segments[1].focusX, 0.78, accuracy: 0.01)
        XCTAssertEqual(segments[0].scale, 1.5, accuracy: 0.001)
    }

    func testInsertNonOverlappingZoomFindsOpenGap() {
        let existing = [
            RecordingZoomSegment(start: 0.0, end: 2.2, scale: 1.8),
            RecordingZoomSegment(start: 5.0, end: 8.0, scale: 1.8),
        ]
        let inserted = RecordingAutoZoomPlanner.insertNonOverlapping(at: 3.5, duration: 8.0, existing: existing)
        XCTAssertNotNil(inserted)
        if let inserted {
            XCTAssertGreaterThanOrEqual(inserted.start, 2.2)
            XCTAssertLessThanOrEqual(inserted.end, 5.0)
        }
    }

    func testCameraEvaluateRampsSmoothlyAndComputesVelocity() {
        let seg = RecordingZoomSegment(start: 1.0, end: 3.0, scale: 2.0, focusX: 0.7, focusY: 0.3)
        let before = RecordingStudioCamera.evaluate(at: 0.5, segments: [seg], enabled: true, easing: .cinema)
        XCTAssertEqual(before.scale, 1.0, accuracy: 0.0001)
        XCTAssertNil(before.activeSegmentID)

        let rampIn = RecordingStudioCamera.evaluate(at: 1.18, segments: [seg], enabled: true, easing: .cinema)
        XCTAssertGreaterThan(rampIn.scale, 1.05)
        XCTAssertLessThan(rampIn.scale, 1.95)
        XCTAssertGreaterThan(rampIn.velocity, 0.1)

        let hold = RecordingStudioCamera.evaluate(at: 2.0, segments: [seg], enabled: true, easing: .cinema)
        XCTAssertEqual(hold.scale, 2.0, accuracy: 0.001)
        XCTAssertEqual(hold.focusX, 0.7, accuracy: 0.001)
        XCTAssertEqual(hold.velocity, 0, accuracy: 0.001)
        XCTAssertEqual(hold.activeSegmentID, seg.id)

        let disabled = RecordingStudioCamera.evaluate(at: 2.0, segments: [seg], enabled: false, easing: .cinema)
        XCTAssertEqual(disabled.scale, 1.0, accuracy: 0.0001)
    }

    func testAspectOutputSizesAreEvenAndMatchTargetRatios() {
        let source = CGSize(width: 801, height: 601)
        for aspect in RecordingStudioAspect.allCases {
            let out = aspect.outputSize(for: source)
            XCTAssertEqual(Int(out.width) % 2, 0)
            XCTAssertEqual(Int(out.height) % 2, 0)
            if let ratio = aspect.targetRatio {
                XCTAssertEqual(out.width / out.height, ratio, accuracy: 0.02)
            }
        }
    }

    func testAudioProcessorAppliesGainClippingAndMonoDownmix() {
        var stereo: [Float] = [0.6, 0.0, -0.8, 0.0]
        RecordingAudioProcessor.processInterleavedFloat32(
            &stereo,
            channels: 2,
            edits: .init(isMuted: false, volumePercent: 200, convertToMono: true)
        )
        // (0.6 + 0) / 2 * 2.0 = 0.6; (-0.8 + 0) / 2 * 2.0 = -0.8
        XCTAssertEqual(stereo[0], 0.6, accuracy: 0.001)
        XCTAssertEqual(stereo[1], 0.6, accuracy: 0.001)
        XCTAssertEqual(stereo[2], -0.8, accuracy: 0.001)
        XCTAssertEqual(stereo[3], -0.8, accuracy: 0.001)

        RecordingAudioProcessor.processInterleavedFloat32(
            &stereo,
            channels: 2,
            edits: .init(isMuted: true, volumePercent: 150, convertToMono: false)
        )
        XCTAssertTrue(stereo.allSatisfy { $0 == 0 })
    }

    func testStudioRendererAndExportsProduceStyledMP4AndGIF() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("studio-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let sourceURL = dir.appendingPathComponent("raw.mp4")
        try await makeSampleVideo(at: sourceURL, width: 320, height: 240)

        var studio = RecordingStudioSettings.raw
        studio.apply(preset: .auroraCinema)
        studio.zoomSegments = [RecordingZoomSegment(start: 0.2, end: 1.4, scale: 1.8, focusX: 0.6, focusY: 0.4)]
        studio.audio = RecordingAudioEdits(isMuted: true, volumePercent: 100, convertToMono: false)

        // 1. 单帧合成验证
        let sampleFrame = makeSolidImage(width: 320, height: 240, r: 0.95, g: 0.95, b: 0.95)
        let rendered = try RecordingStudioRenderer.renderFrame(sampleFrame, at: 0.8, settings: studio, annotations: [])
        XCTAssertGreaterThan(rendered.width, rendered.height, "16:9 预设输出宽应大于高")
        XCTAssertEqual(Double(rendered.width) / Double(rendered.height), 16.0 / 9.0, accuracy: 0.02)

        // 2. Studio MP4 导出验证（画幅 + 静音）
        let mp4Out = dir.appendingPathComponent("studio.mp4")
        let range = try RecordingTimeRange(start: 0, end: 1.5)
        try await VideoTrimmer.export(videoURL: sourceURL, to: mp4Out, range: range, annotations: [], studio: studio)
        let outAsset = AVURLAsset(url: mp4Out)
        let loadedVideoTrack = try await outAsset.loadTracks(withMediaType: .video).first
        let videoTrack = try XCTUnwrap(loadedVideoTrack)
        let outSize = try await videoTrack.load(.naturalSize)
        XCTAssertEqual(outSize.width / outSize.height, 16.0 / 9.0, accuracy: 0.02)
        let outAudioTracks = try await outAsset.loadTracks(withMediaType: .audio)
        XCTAssertTrue(outAudioTracks.isEmpty, "导出静音应移除音频轨道")

        // 3. Studio GIF 导出验证
        let gifOut = dir.appendingPathComponent("studio.gif")
        try await GifExporter.export(
            videoURL: sourceURL,
            to: gifOut,
            sampleInterval: 0.25,
            maximumPixelDimension: 640,
            timeRange: range,
            studio: studio
        )
        let gifData = try Data(contentsOf: gifOut)
        let gifSource = try XCTUnwrap(CGImageSourceCreateWithData(gifData as CFData, nil))
        XCTAssertGreaterThan(CGImageSourceGetCount(gifSource), 2)
        let firstGifFrame = try XCTUnwrap(CGImageSourceCreateImageAtIndex(gifSource, 0, nil))
        XCTAssertEqual(Double(firstGifFrame.width) / Double(firstGifFrame.height), 16.0 / 9.0, accuracy: 0.03)

        // 4. 纯自动缩放（原始画幅无画框）GPU 直通导出与进度回调验证
        let zoomOnlyOut = dir.appendingPathComponent("zoom-only.mp4")
        var zoomOnly = RecordingStudioSettings.raw
        zoomOnly.autoZoomEnabled = true
        zoomOnly.zoomRampDuration = 0.22
        zoomOnly.zoomSegments = [RecordingZoomSegment(start: 0.2, end: 1.2, scale: 1.5, focusX: 0.5, focusY: 0.5)]
        let progressCollector = OSAllocatedUnfairLock(initialState: [Double]())
        try await VideoTrimmer.export(
            videoURL: sourceURL,
            to: zoomOnlyOut,
            range: range,
            annotations: [],
            studio: zoomOnly,
            progress: { value in
                progressCollector.withLock { $0.append(value) }
            }
        )
        XCTAssertTrue(FileManager.default.fileExists(atPath: zoomOnlyOut.path))
        XCTAssertEqual(progressCollector.withLock { $0.last ?? 0 }, 1.0, accuracy: 0.001)
    }

    private func makeSolidImage(width: Int, height: Int, r: CGFloat, g: CGFloat, b: CGFloat) -> CGImage {
        let ctx = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        )!
        ctx.setFillColor(CGColor(red: r, green: g, blue: b, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return ctx.makeImage()!
    }

    @MainActor
    private func makeSampleVideo(at url: URL, width: Int, height: Int) async throws {
        let encoder = VideoEncoder(configuration: .init(width: width, height: height, frameRate: 10, includesAudio: false))
        try encoder.prepare(outputURL: url)
        let frame = makeSolidImage(width: width, height: height, r: 0.9, g: 0.9, b: 0.9)
        for i in 0..<16 {
            try encoder.append(frame, at: Double(i) * 0.1)
        }
        _ = try await encoder.finish(endingAt: 1.6)
    }

    @MainActor
    func testZoomedStageViewHitTestsAnnotationAtVisualCoordinatesAndThroughReticle() throws {
        let stage = RecordingStudioStageView(frame: CGRect(x: 0, y: 0, width: 640, height: 360))
        stage.videoNaturalSize = CGSize(width: 1280, height: 720)
        var settings = RecordingStudioSettings.raw
        settings.autoZoomEnabled = true
        stage.settings = settings

        let canvas = RecordingAnnotationCanvas()
        canvas.videoSize = CGSize(width: 1280, height: 720)
        canvas.isInteractionEnabled = true
        let range = try RecordingTimeRange(start: 0, end: 5)
        let box = RecordingAnnotation(
            kind: .rectangle,
            startPoint: CGPoint(x: 0.65, y: 0.25),
            endPoint: CGPoint(x: 0.85, y: 0.45),
            range: range
        )
        canvas.visibleAnnotations = [box]
        stage.mediaTransformContainer.addSubview(canvas)
        stage.shouldPassReticleHitThrough = { [weak stage, weak canvas] ptInClip in
            guard let stage, let canvas else { return false }
            let ptInTransform = stage.mediaTransformContainer.convert(ptInClip, from: stage.mediaClipView)
            return canvas.hitTest(ptInTransform) === canvas
        }

        let zoomSeg = RecordingZoomSegment(start: 0, end: 5, scale: 1.5, focusX: 0.75, focusY: 0.35)
        stage.cameraState = RecordingStudioCamera.evaluate(at: 2.5, segments: [zoomSeg], enabled: true, easing: settings.zoomEasing)
        stage.showsFocusReticle = true
        stage.focusPoint = CGPoint(x: 0.20, y: 0.80)
        stage.layoutSubtreeIfNeeded()

        // 计算标注中心 (0.75, 0.35) 在缩放后 stage 坐标系中的真实视觉位置
        let canvasPoint = CGPoint(x: 0.75 * canvas.bounds.width, y: 0.35 * canvas.bounds.height)
        let stagePoint = stage.convert(canvasPoint, from: canvas)
        XCTAssertTrue(stage.hitTest(stagePoint) === canvas,
                      "Zoomed annotation must be hit-testable at its visually zoomed stage coordinates even with reticle active")
    }

    @MainActor
    func testAnnotationTimelineShowsThreeRowsWithoutScrollingAndCompactsEmptyRows() throws {
        let timeline = RecordingAnnotationTimeline(frame: CGRect(x: 0, y: 0, width: 600, height: 72))
        timeline.duration = 50
        let a1 = RecordingAnnotation(kind: .text, startPoint: .zero, endPoint: .zero, range: try .init(start: 2, end: 5))
        let a2 = RecordingAnnotation(kind: .text, startPoint: .zero, endPoint: .zero, range: try .init(start: 7, end: 10))
        let a3 = RecordingAnnotation(kind: .text, startPoint: .zero, endPoint: .zero, range: try .init(start: 20, end: 25))
        let a4 = RecordingAnnotation(kind: .rectangle, startPoint: .zero, endPoint: .init(x: 0.2, y: 0.2), range: try .init(start: 21, end: 24))
        let a5 = RecordingAnnotation(kind: .arrow, startPoint: .zero, endPoint: .init(x: 0.2, y: 0.2), range: try .init(start: 22, end: 23))
        timeline.annotations = [a1, a2, a3, a4, a5]
        timeline.selectedID = a5.id
        XCTAssertEqual(timeline.debugRowCount, 3)
        XCTAssertEqual(timeline.debugRowOffset, 0, "All 3 rows should fit inside 72pt lane without scrolling Row 0 out of view")

        // 删除第 0 行所有标注后，剩余行必须上移收拢，不能保留空白第 0 行
        timeline.annotations = [a4, a5]
        XCTAssertEqual(timeline.debugRowCount, 2)
        XCTAssertEqual(timeline.debugRowOffset, 0)
    }

    func testPreGeneratedZoomSegmentsStayInactiveWhenAutoZoomDisabledByDefault() {
        let clicks = [
            RecordingClickSample(time: 1.0, x: 0.3, y: 0.4),
            RecordingClickSample(time: 4.0, x: 0.7, y: 0.6),
        ]
        let generated = RecordingAutoZoomPlanner.generateSegments(from: clicks, duration: 8.0)
        XCTAssertEqual(generated.count, 2)

        var studio = RecordingStudioSettings()
        studio.zoomSegments = generated
        XCTAssertFalse(studio.autoZoomEnabled, "录屏后默认不开启自动缩放")
        XCTAssertTrue(studio.isVideoIdentity, "关闭自动缩放时即使保留候选缩放段也应保持原画直通")

        let mid = (generated[0].start + generated[0].end) / 2
        let cam = RecordingStudioCamera.evaluate(at: mid, segments: studio.zoomSegments, enabled: studio.autoZoomEnabled, easing: studio.zoomEasing)
        XCTAssertEqual(cam.scale, 1.0, accuracy: 0.0001)
    }
}
