import AVFoundation
import CoreGraphics
import CoreImage
import Foundation
import TapSnapCore

// MARK: - 画幅比例、背景材质与一键预设

public enum RecordingStudioAspect: String, CaseIterable, Codable, Sendable {
    case original
    case landscape16x9
    case square1x1
    case portrait9x16

    public var title: String {
        switch self {
        case .original: return "原始"
        case .landscape16x9: return "16:9"
        case .square1x1: return "1:1"
        case .portrait9x16: return "9:16"
        }
    }

    public var targetRatio: CGFloat? {
        switch self {
        case .original: return nil
        case .landscape16x9: return 16.0 / 9.0
        case .square1x1: return 1.0
        case .portrait9x16: return 9.0 / 16.0
        }
    }

    /// 输出 H.264 友好的偶数像素尺寸。
    public func outputSize(for sourceSize: CGSize) -> CGSize {
        let srcW = max(2, sourceSize.width.isFinite ? sourceSize.width : 1280)
        let srcH = max(2, sourceSize.height.isFinite ? sourceSize.height : 720)
        func even(_ value: CGFloat) -> CGFloat {
            CGFloat(max(2, Int(value.rounded()) & ~1))
        }
        guard let ratio = targetRatio else {
            return CGSize(width: even(srcW), height: even(srcH))
        }
        let longEdge = min(1920, max(720, max(srcW, srcH)))
        if ratio >= 1 {
            let width = even(longEdge)
            let height = even(width / ratio)
            return CGSize(width: width, height: height)
        } else {
            let height = even(min(1920, max(1080, longEdge)))
            let width = even(height * ratio)
            return CGSize(width: width, height: height)
        }
    }
}

public enum RecordingStudioBackdrop: String, CaseIterable, Codable, Sendable {
    case aurora
    case sunset
    case mint
    case obsidian
    case paper
    case blurSelf

    public var title: String {
        switch self {
        case .aurora: return "极光蓝"
        case .sunset: return "落日霓虹"
        case .mint: return "薄荷青"
        case .obsidian: return "暗夜黑"
        case .paper: return "极简纸白"
        case .blurSelf: return "原片虚化"
        }
    }

    public var gradientColors: [RGBAColor] {
        switch self {
        case .aurora:
            return [
                RGBAColor(rgb: 0x1D4ED8),
                RGBAColor(rgb: 0x3B82F6),
                RGBAColor(rgb: 0x7C3AED),
            ]
        case .sunset:
            return [
                RGBAColor(rgb: 0xFB7185),
                RGBAColor(rgb: 0xF97316),
                RGBAColor(rgb: 0xF59E0B),
            ]
        case .mint:
            return [
                RGBAColor(rgb: 0x0D9488),
                RGBAColor(rgb: 0x14B8A6),
                RGBAColor(rgb: 0x38BDF8),
            ]
        case .obsidian:
            return [
                RGBAColor(rgb: 0x0F172A),
                RGBAColor(rgb: 0x1E293B),
                RGBAColor(rgb: 0x312E81),
            ]
        case .paper:
            return [
                RGBAColor(rgb: 0xF8FAFC),
                RGBAColor(rgb: 0xE2E8F0),
                RGBAColor(rgb: 0xF1F5F9),
            ]
        case .blurSelf:
            return [
                RGBAColor(rgb: 0x1E293B),
                RGBAColor(rgb: 0x334155),
                RGBAColor(rgb: 0x0F172A),
            ]
        }
    }
}

public enum RecordingStudioPreset: String, CaseIterable, Codable, Sendable {
    case auroraCinema
    case verticalSocial
    case minimalCard
    case darkCode
    case raw

    public var title: String {
        switch self {
        case .auroraCinema: return "极光电影"
        case .verticalSocial: return "竖屏爆款"
        case .minimalCard: return "极简白卡"
        case .darkCode: return "暗夜代码"
        case .raw: return "纯原片"
        }
    }
}

public enum RecordingZoomEasing: String, CaseIterable, Codable, Sendable {
    case cinema
    case snappy
    case spring

    public var title: String {
        switch self {
        case .cinema: return "电影柔缓"
        case .snappy: return "干脆利落"
        case .spring: return "轻弹跟焦"
        }
    }

    public func evaluate(_ rawT: Double) -> Double {
        let t = min(1, max(0, rawT))
        switch self {
        case .cinema:
            // Smoothstep quintic (Smootherstep) — 电影推镜感
            return t * t * t * (t * (t * 6 - 15) + 10)
        case .snappy:
            // Cubic ease-in-out — 干脆利落
            return t < 0.5 ? 4 * t * t * t : 1 - pow(-2 * t + 2, 3) / 2
        case .spring:
            // 轻微过冲回弹
            let c1 = 1.4
            let c3 = c1 + 1
            let x = t - 1
            return min(1.06, max(0, 1 + c3 * x * x * x + c1 * x * x))
        }
    }
}

// MARK: - 点击轨迹与自动缩放镜头

/// 仅记录点击时刻与归一化坐标（0...1，左上为原点），绝不存储任何键盘输入文本。
public struct RecordingClickSample: Codable, Equatable, Sendable {
    public var time: TimeInterval
    public var x: Double
    public var y: Double

    public init(time: TimeInterval, x: Double, y: Double) {
        self.time = max(0, time)
        self.x = min(1, max(0, x))
        self.y = min(1, max(0, y))
    }
}

public struct RecordingZoomSegment: Codable, Equatable, Sendable, Identifiable {
    public var id: UUID
    public var start: TimeInterval
    public var end: TimeInterval
    public var scale: Double
    public var focusX: Double
    public var focusY: Double
    public var label: String

    public init(
        id: UUID = UUID(),
        start: TimeInterval,
        end: TimeInterval,
        scale: Double = 1.8,
        focusX: Double = 0.5,
        focusY: Double = 0.5,
        label: String = "点击聚焦"
    ) {
        self.id = id
        self.start = max(0, start)
        self.end = max(self.start + 0.2, end)
        self.scale = min(2.6, max(1.15, scale))
        self.focusX = min(0.92, max(0.08, focusX))
        self.focusY = min(0.92, max(0.08, focusY))
        self.label = label
    }

    public var duration: TimeInterval { max(0, end - start) }
}

public enum RecordingAutoZoomPlanner {
    /// 根据录制时的鼠标点击轨迹，自动聚类为互不重叠的平滑缩放镜头段。
    public static func generateSegments(
        from clicks: [RecordingClickSample],
        duration: TimeInterval,
        defaultScale: Double = 1.5
    ) -> [RecordingZoomSegment] {
        guard duration >= 0.6, !clicks.isEmpty else { return [] }
        let sorted = clicks
            .filter { $0.time.isFinite && $0.time >= 0 && $0.time <= duration }
            .sorted { $0.time < $1.time }
        guard !sorted.isEmpty else { return [] }

        var clusters: [[RecordingClickSample]] = []
        for sample in sorted {
            if var last = clusters.last, let prev = last.last,
               sample.time - prev.time <= 1.35,
               hypot(sample.x - prev.x, sample.y - prev.y) <= 0.28 {
                last.append(sample)
                clusters[clusters.count - 1] = last
            } else {
                clusters.append([sample])
            }
        }

        var segments: [RecordingZoomSegment] = []
        for (idx, cluster) in clusters.enumerated() {
            let firstTime = cluster.first!.time
            let lastTime = cluster.last!.time
            let avgX = cluster.map(\.x).reduce(0, +) / Double(cluster.count)
            let avgY = cluster.map(\.y).reduce(0, +) / Double(cluster.count)
            var start = max(0, firstTime - 0.35)
            var end = min(duration, max(lastTime + 0.85, start + 1.45))
            if end - start < 0.8 {
                end = min(duration, start + 0.8)
                start = max(0, end - 0.8)
            }
            if let previous = segments.last {
                if start < previous.end + 0.35 {
                    let mid = (previous.end + start) / 2
                    let minGap = 0.08
                    if mid - previous.start >= 0.7 && end - mid >= 0.7 {
                        segments[segments.count - 1].end = max(previous.start + 0.6, mid - minGap)
                        start = min(end - 0.6, mid + minGap)
                    } else {
                        // 太近则合并成一个平滑段
                        segments[segments.count - 1].end = max(previous.end, end)
                        segments[segments.count - 1].focusX = min(0.88, max(0.12, (previous.focusX + avgX) / 2))
                        segments[segments.count - 1].focusY = min(0.88, max(0.12, (previous.focusY + avgY) / 2))
                        continue
                    }
                }
            }
            guard end - start >= 0.45 else { continue }
            segments.append(RecordingZoomSegment(
                start: start,
                end: end,
                scale: defaultScale,
                focusX: min(0.88, max(0.12, avgX)),
                focusY: min(0.88, max(0.12, avgY)),
                label: "点击聚焦 #\(idx + 1)"
            ))
        }
        return segments
    }

    /// 在指定时刻附近寻找一个不与已有缩放段重叠的合法空位，插入手动缩放点。
    public static func insertNonOverlapping(
        at time: TimeInterval,
        duration: TimeInterval,
        existing: [RecordingZoomSegment],
        scale: Double = 1.5,
        focusX: Double = 0.5,
        focusY: Double = 0.5
    ) -> RecordingZoomSegment? {
        guard duration >= 0.5 else { return nil }
        let sorted = existing.sorted { $0.start < $1.start }
        let desired = min(1.8, max(0.7, duration * 0.22))
        let gap: TimeInterval = 0.08
        let target = min(max(0, time), duration)

        // 先构造所有可用空隙区间
        var freeSlots: [(start: TimeInterval, end: TimeInterval)] = []
        var cursor: TimeInterval = 0
        for seg in sorted {
            let slotEnd = max(cursor, seg.start - gap)
            if slotEnd - cursor >= 0.45 {
                freeSlots.append((cursor, slotEnd))
            }
            cursor = max(cursor, seg.end + gap)
        }
        if duration - cursor >= 0.45 {
            freeSlots.append((cursor, duration))
        }
        guard !freeSlots.isEmpty else { return nil }

        // 优先选择包含 target 或离 target 最近的空隙
        let chosen = freeSlots.min { lhs, rhs in
            let d1 = target < lhs.start ? lhs.start - target : (target > lhs.end ? target - lhs.end : 0)
            let d2 = target < rhs.start ? rhs.start - target : (target > rhs.end ? target - rhs.end : 0)
            return d1 < d2
        }!

        let span = min(desired, chosen.end - chosen.start)
        let clampedCenter = min(max(target, chosen.start + span / 2), chosen.end - span / 2)
        let start = max(chosen.start, clampedCenter - span / 2)
        let end = min(chosen.end, start + span)
        guard end - start >= 0.4 else { return nil }
        return RecordingZoomSegment(
            start: start,
            end: end,
            scale: scale,
            focusX: focusX,
            focusY: focusY,
            label: String(format: "手动缩放 @ %.1fs", start)
        )
    }
}

public enum RecordingStudioCamera {
    public struct State: Equatable, Sendable {
        public var scale: Double
        public var focusX: Double
        public var focusY: Double
        /// 镜头推拉速度（每秒倍率变化量），用于驱动过渡动态模糊。
        public var velocity: Double
        public var activeSegmentID: UUID?

        public static let identity = State(scale: 1.0, focusX: 0.5, focusY: 0.5, velocity: 0, activeSegmentID: nil)
    }

    public static func evaluate(
        at time: TimeInterval,
        segments: [RecordingZoomSegment],
        enabled: Bool,
        easing: RecordingZoomEasing,
        rampDuration: TimeInterval = 0.38
    ) -> State {
        guard enabled, !segments.isEmpty, time.isFinite else { return .identity }
        let clampedRamp = min(0.85, max(0.10, rampDuration))
        for seg in segments {
            guard time >= seg.start && time <= seg.end else { continue }
            let segDur = max(0.001, seg.end - seg.start)
            let ramp = min(clampedRamp, segDur * 0.32)
            let weight: Double
            var slope: Double = 0
            if time < seg.start + ramp {
                let u = (time - seg.start) / ramp
                weight = easing.evaluate(u)
                let du = 0.02
                let wNext = easing.evaluate(min(1, u + du))
                slope = abs(wNext - weight) / (du * ramp)
            } else if time > seg.end - ramp {
                let u = (seg.end - time) / ramp
                weight = easing.evaluate(u)
                let du = 0.02
                let wNext = easing.evaluate(min(1, u + du))
                slope = abs(wNext - weight) / (du * ramp)
            } else {
                weight = 1.0
            }
            let scale = 1.0 + (seg.scale - 1.0) * weight
            let velocity = abs(seg.scale - 1.0) * slope
            return State(
                scale: max(1.0, scale),
                focusX: seg.focusX,
                focusY: seg.focusY,
                velocity: velocity,
                activeSegmentID: seg.id
            )
        }
        return .identity
    }
}

// MARK: - 音频后期参数与完整 Studio 配置

public struct RecordingAudioEdits: Codable, Equatable, Sendable {
    public var isMuted: Bool
    /// 主音量增益百分比（0...200，默认 100）。
    public var volumePercent: Int
    /// 立体声转单声道（修复单声道麦克风只响一边）。
    public var convertToMono: Bool

    public init(isMuted: Bool = false, volumePercent: Int = 100, convertToMono: Bool = false) {
        self.isMuted = isMuted
        self.volumePercent = min(200, max(0, volumePercent))
        self.convertToMono = convertToMono
    }

    public var gain: Float {
        isMuted ? 0 : Float(min(200, max(0, volumePercent))) / 100.0
    }

    public var isIdentity: Bool {
        !isMuted && volumePercent == 100 && !convertToMono
    }
}

public struct RecordingStudioSettings: Codable, Equatable, Sendable {
    public var aspect: RecordingStudioAspect
    public var backdrop: RecordingStudioBackdrop
    /// 画面四周外边距占比（相对输出短边，0...0.22）。
    public var padding: Double
    /// 视频画面圆角（以 720p 短边为参考，0...32）。
    public var cornerRadius: Double
    /// 投影强度（0...1）。
    public var shadowIntensity: Double
    public var autoZoomEnabled: Bool
    public var motionBlurEnabled: Bool
    public var zoomEasing: RecordingZoomEasing
    /// 全局默认放大倍率（新建缩放点及批量应用时参考，1.15...2.6）。
    public var defaultZoomScale: Double
    /// 全局缩放进出过渡时长（秒，0.12...0.80，默认 0.38s）。
    public var zoomRampDuration: TimeInterval
    public var zoomSegments: [RecordingZoomSegment]
    public var audio: RecordingAudioEdits

    public init(
        aspect: RecordingStudioAspect = .original,
        backdrop: RecordingStudioBackdrop = .aurora,
        padding: Double = 0,
        cornerRadius: Double = 0,
        shadowIntensity: Double = 0,
        autoZoomEnabled: Bool = false,
        motionBlurEnabled: Bool = true,
        zoomEasing: RecordingZoomEasing = .cinema,
        defaultZoomScale: Double = 1.5,
        zoomRampDuration: TimeInterval = 0.38,
        zoomSegments: [RecordingZoomSegment] = [],
        audio: RecordingAudioEdits = .init()
    ) {
        self.aspect = aspect
        self.backdrop = backdrop
        self.padding = min(0.22, max(0, padding))
        self.cornerRadius = min(32, max(0, cornerRadius))
        self.shadowIntensity = min(1, max(0, shadowIntensity))
        self.autoZoomEnabled = autoZoomEnabled
        self.motionBlurEnabled = motionBlurEnabled
        self.zoomEasing = zoomEasing
        self.defaultZoomScale = min(2.6, max(1.15, defaultZoomScale))
        self.zoomRampDuration = min(0.80, max(0.12, zoomRampDuration))
        self.zoomSegments = zoomSegments
        self.audio = audio
    }

    public static let raw = RecordingStudioSettings()

    public var isVideoIdentity: Bool {
        aspect == .original
            && padding <= 0.0001
            && cornerRadius <= 0.01
            && shadowIntensity <= 0.01
            && (!autoZoomEnabled || zoomSegments.isEmpty)
    }

    public var isIdentity: Bool {
        isVideoIdentity && audio.isIdentity
    }

    public mutating func apply(preset: RecordingStudioPreset) {
        switch preset {
        case .auroraCinema:
            aspect = .landscape16x9
            backdrop = .aurora
            padding = 0.085
            cornerRadius = 16
            shadowIntensity = 0.65
            autoZoomEnabled = true
        case .verticalSocial:
            aspect = .portrait9x16
            backdrop = .sunset
            padding = 0.06
            cornerRadius = 18
            shadowIntensity = 0.55
            autoZoomEnabled = true
        case .minimalCard:
            aspect = .square1x1
            backdrop = .paper
            padding = 0.10
            cornerRadius = 14
            shadowIntensity = 0.35
            autoZoomEnabled = false
        case .darkCode:
            aspect = .landscape16x9
            backdrop = .obsidian
            padding = 0.075
            cornerRadius = 14
            shadowIntensity = 0.72
            autoZoomEnabled = true
        case .raw:
            aspect = .original
            padding = 0
            cornerRadius = 0
            shadowIntensity = 0
            autoZoomEnabled = false
        }
    }
}

// MARK: - Studio 画面合成渲染器（MP4 & GIF 导出共享）

public enum RecordingStudioRenderer {
    private static let ciContext = CIContext(options: [.useSoftwareRenderer: false])

    /// 计算视频卡片在目标画布中的矩形（CoreGraphics 左下原点或左上原点均可使用同尺寸居中坐标）。
    public static func cardRect(sourceSize: CGSize, canvasSize: CGSize, padding: Double) -> CGRect {
        let shortEdge = min(canvasSize.width, canvasSize.height)
        let pad = shortEdge * CGFloat(min(0.22, max(0, padding)))
        let availW = max(2, canvasSize.width - pad * 2)
        let availH = max(2, canvasSize.height - pad * 2)
        let scale = min(availW / max(1, sourceSize.width), availH / max(1, sourceSize.height))
        let w = sourceSize.width * scale
        let h = sourceSize.height * scale
        return CGRect(
            x: (canvasSize.width - w) / 2,
            y: (canvasSize.height - h) / 2,
            width: w,
            height: h
        )
    }

    /// 渲染单帧（支持背景画框、圆角、阴影、自动缩放、过渡动态模糊和时段标注）。
    public static func renderFrame(
        _ source: CGImage,
        at time: TimeInterval,
        settings: RecordingStudioSettings,
        annotations: [RecordingAnnotation]
    ) throws -> CGImage {
        let active = annotations.filter { RecordingAnnotationRenderer.isActive($0, at: time) }
        if settings.isVideoIdentity {
            return try RecordingAnnotationRenderer.render(active, over: source)
        }

        // 先把时段标注画在原始视频帧坐标系上，这样缩放时会和画面内容精准贴合！
        let annotated = try RecordingAnnotationRenderer.render(active, over: source)
        let sourceSize = CGSize(width: annotated.width, height: annotated.height)
        let canvasSize = settings.aspect.outputSize(for: sourceSize)
        let outW = Int(canvasSize.width)
        let outH = Int(canvasSize.height)
        guard outW >= 2, outH >= 2,
              let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(
                data: nil,
                width: outW,
                height: outH,
                bitsPerComponent: 8,
                bytesPerRow: 0,
                space: colorSpace,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
              )
        else {
            throw VideoTrimError.failed("无法创建 Studio 渲染画布")
        }

        ctx.interpolationQuality = .high
        let fullRect = CGRect(origin: .zero, size: canvasSize)

        // 1. 绘制背景材质
        drawBackdrop(settings.backdrop, source: annotated, in: ctx, rect: fullRect, colorSpace: colorSpace)

        // 2. 计算缩放后的画面源图（带可选过渡动态模糊）
        let camera = RecordingStudioCamera.evaluate(
            at: time,
            segments: settings.zoomSegments,
            enabled: settings.autoZoomEnabled,
            easing: settings.zoomEasing,
            rampDuration: settings.zoomRampDuration
        )
        let zoomedImage = applyCamera(camera, motionBlur: settings.motionBlurEnabled, to: annotated)

        // 3. 计算视频卡片位置、圆角与投影
        let card = cardRect(sourceSize: sourceSize, canvasSize: canvasSize, padding: settings.padding)
        let radius = CGFloat(settings.cornerRadius) * min(canvasSize.width, canvasSize.height) / 720.0
        let clippedRadius = min(radius, min(card.width, card.height) / 2)
        let cardPath = CGPath(roundedRect: card, cornerWidth: clippedRadius, cornerHeight: clippedRadius, transform: nil)

        if settings.shadowIntensity > 0.01 && settings.padding > 0.001 {
            ctx.saveGState()
            let blur = CGFloat(14 + settings.shadowIntensity * 34) * min(canvasSize.width, canvasSize.height) / 720.0
            let offsetY = -CGFloat(6 + settings.shadowIntensity * 14) * min(canvasSize.width, canvasSize.height) / 720.0
            ctx.setShadow(
                offset: CGSize(width: 0, height: offsetY),
                blur: blur,
                color: CGColor(red: 0.03, green: 0.05, blue: 0.12, alpha: CGFloat(0.22 + settings.shadowIntensity * 0.36))
            )
            ctx.addPath(cardPath)
            ctx.setFillColor(CGColor(red: 0.06, green: 0.08, blue: 0.14, alpha: 1))
            ctx.fillPath()
            ctx.restoreGState()
        }

        ctx.saveGState()
        ctx.addPath(cardPath)
        ctx.clip()
        ctx.draw(zoomedImage, in: card)
        ctx.restoreGState()

        // 细微高光描边，提升暗底/亮底层次
        if settings.padding > 0.001 {
            ctx.saveGState()
            ctx.addPath(cardPath)
            let borderAlpha: CGFloat = settings.backdrop == .paper ? 0.12 : 0.22
            ctx.setStrokeColor(
                settings.backdrop == .paper
                    ? CGColor(red: 0.06, green: 0.09, blue: 0.16, alpha: borderAlpha)
                    : CGColor(red: 1, green: 1, blue: 1, alpha: borderAlpha)
            )
            ctx.setLineWidth(max(1, min(canvasSize.width, canvasSize.height) / 720.0))
            ctx.strokePath()
            ctx.restoreGState()
        }

        guard let output = ctx.makeImage() else {
            throw VideoTrimError.failed("无法生成 Studio 合成帧")
        }
        return output
    }

    /// 构建供 AVAssetExportSession 使用的全 GPU CoreImage 视频合成器（零逐帧 CPU 回读，10×+ 加速）。
    public static func composition(
        for asset: AVAsset,
        settings: RecordingStudioSettings,
        annotations: [RecordingAnnotation]
    ) async throws -> AVVideoComposition {
        guard let track = try await asset.loadTracks(withMediaType: .video).first else {
            throw VideoTrimError.unavailable
        }
        let natural = try await track.load(.naturalSize)
        let transform = try await track.load(.preferredTransform)
        let oriented = CGRect(origin: .zero, size: natural).applying(transform).standardized.size
        let targetSize = settings.aspect.outputSize(for: oriented)
        let targetRect = CGRect(origin: .zero, size: targetSize)

        let hasFrameChrome = settings.aspect != .original
            || settings.padding > 0.0001
            || settings.cornerRadius > 0.01
            || settings.shadowIntensity > 0.01

        // 预渲染静态图层（渐变背景 + 卡片投影 + 圆角遮罩 + 高光描边），全片只画一次！
        let card = hasFrameChrome
            ? cardRect(sourceSize: oriented, canvasSize: targetSize, padding: settings.padding)
            : targetRect
        let staticLayers: GPUStaticLayers? = hasFrameChrome
            ? makeGPUStaticLayers(canvasSize: targetSize, cardRect: card, settings: settings)
            : nil
        let overlayCache = GPUAnnotationCache()
        let gpuContext = ciContext

        let composition = try await AVMutableVideoComposition.videoComposition(with: asset) { request in
            let time = request.compositionTime.seconds
            var frameCI = request.sourceImage
            let srcExtent = frameCI.extent
            guard srcExtent.width > 0, srcExtent.height > 0 else {
                request.finish(with: frameCI, context: gpuContext)
                return
            }
            if srcExtent.minX != 0 || srcExtent.minY != 0 {
                frameCI = frameCI.transformed(by: CGAffineTransform(translationX: -srcExtent.minX, y: -srcExtent.minY))
            }
            let srcSize = srcExtent.size

            // 1. 叠加当前时段的缓存标注图层（仅当有标注时触发，同一时段 0 重绘）
            if !annotations.isEmpty {
                let active = annotations.indices.filter { RecordingAnnotationRenderer.isActive(annotations[$0], at: time) }
                if !active.isEmpty, let overlayCI = try? overlayCache.image(for: active, in: annotations, size: srcSize) {
                    frameCI = overlayCI.composited(over: frameCI)
                }
            }

            // 2. 纯 GPU 自动缩放裁切（CoreImage 为左下原点，focusY 为左上原点需翻转）
            let camera = RecordingStudioCamera.evaluate(
                at: time,
                segments: settings.zoomSegments,
                enabled: settings.autoZoomEnabled,
                easing: settings.zoomEasing,
                rampDuration: settings.zoomRampDuration
            )
            var zoomedCI = frameCI
            if camera.scale > 1.002 {
                let cropW = max(2, srcSize.width / CGFloat(camera.scale))
                let cropH = max(2, srcSize.height / CGFloat(camera.scale))
                let cx = CGFloat(camera.focusX) * srcSize.width
                let cy = (1.0 - CGFloat(camera.focusY)) * srcSize.height
                let minX = min(max(0, cx - cropW / 2), srcSize.width - cropW)
                let minY = min(max(0, cy - cropH / 2), srcSize.height - cropH)
                let cropRect = CGRect(x: minX, y: minY, width: cropW, height: cropH)
                zoomedCI = frameCI
                    .cropped(to: cropRect)
                    .transformed(by: CGAffineTransform(translationX: -minX, y: -minY))

                if settings.motionBlurEnabled && camera.velocity > 0.25 {
                    let blurAmount = min(5.0, (camera.velocity - 0.25) * 1.6)
                    if let filter = CIFilter(name: "CIZoomBlur") {
                        filter.setValue(zoomedCI.clampedToExtent(), forKey: kCIInputImageKey)
                        filter.setValue(CIVector(x: cropW / 2, y: cropH / 2), forKey: kCIInputCenterKey)
                        filter.setValue(blurAmount, forKey: kCIInputAmountKey)
                        if let blurred = filter.outputImage {
                            zoomedCI = blurred.cropped(to: CGRect(origin: .zero, size: CGSize(width: cropW, height: cropH)))
                        }
                    }
                }
            }

            // 3. 极速直通：纯缩放/无画框时单次 GPU 缩放即完成，零背景/阴影开销！
            if !hasFrameChrome {
                let zExt = zoomedCI.extent
                let sx = targetSize.width / max(1, zExt.width)
                let sy = targetSize.height / max(1, zExt.height)
                let outCI: CIImage
                if abs(sx - 1) > 0.0005 || abs(sy - 1) > 0.0005 {
                    outCI = zoomedCI
                        .clampedToExtent()
                        .transformed(by: CGAffineTransform(scaleX: sx, y: sy))
                        .cropped(to: targetRect)
                } else {
                    outCI = zoomedCI.cropped(to: targetRect)
                }
                request.finish(with: outCI, context: gpuContext)
                return
            }

            // 4. 完整成片画框（全 GPU 合成：背景 + 阴影 + 圆角卡片 + 描边）
            let zExt = zoomedCI.extent
            let cardTransform = CGAffineTransform(translationX: card.minX, y: card.minY)
                .scaledBy(x: card.width / max(1, zExt.width), y: card.height / max(1, zExt.height))
            var positionedCard = zoomedCI
                .clampedToExtent()
                .transformed(by: cardTransform)
                .cropped(to: card)

            let backdropCI: CIImage
            if settings.backdrop == .blurSelf {
                let fillScale = max(targetSize.width / max(1, srcSize.width), targetSize.height / max(1, srcSize.height))
                let drawW = srcSize.width * fillScale
                let drawH = srcSize.height * fillScale
                let bgTransform = CGAffineTransform(translationX: (targetSize.width - drawW) / 2,
                                                    y: (targetSize.height - drawH) / 2)
                    .scaledBy(x: fillScale, y: fillScale)
                let sigma = max(16.0, Double(min(targetSize.width, targetSize.height)) * 0.035)
                var blurred = frameCI
                    .clampedToExtent()
                    .transformed(by: bgTransform)
                    .applyingGaussianBlur(sigma: sigma)
                    .cropped(to: targetRect)
                let dim = CIImage(color: CIColor(red: 0.04, green: 0.06, blue: 0.12, alpha: 0.24)).cropped(to: targetRect)
                blurred = dim.composited(over: blurred)
                if let shadow = staticLayers?.shadowOnly {
                    blurred = shadow.composited(over: blurred)
                }
                backdropCI = blurred
            } else {
                backdropCI = staticLayers?.backdropWithShadow
                    ?? CIImage(color: .black).cropped(to: targetRect)
            }

            if let maskCI = staticLayers?.cardAlphaMask,
               let blend = CIFilter(name: "CIBlendWithAlphaMask") {
                blend.setValue(positionedCard, forKey: kCIInputImageKey)
                blend.setValue(backdropCI, forKey: kCIInputBackgroundImageKey)
                blend.setValue(maskCI, forKey: kCIInputMaskImageKey)
                if let masked = blend.outputImage {
                    positionedCard = masked.cropped(to: targetRect)
                } else {
                    positionedCard = positionedCard.composited(over: backdropCI).cropped(to: targetRect)
                }
            } else {
                positionedCard = positionedCard.composited(over: backdropCI).cropped(to: targetRect)
            }

            if let borderCI = staticLayers?.cardBorder {
                positionedCard = borderCI.composited(over: positionedCard).cropped(to: targetRect)
            }

            request.finish(with: positionedCard, context: gpuContext)
        }
        composition.renderSize = targetSize
        composition.sourceTrackIDForFrameTiming = track.trackID
        return composition
    }

    private struct GPUStaticLayers: @unchecked Sendable {
        let backdropWithShadow: CIImage?
        let shadowOnly: CIImage?
        let cardAlphaMask: CIImage?
        let cardBorder: CIImage?
    }

    private static func makeGPUStaticLayers(
        canvasSize: CGSize,
        cardRect: CGRect,
        settings: RecordingStudioSettings
    ) -> GPUStaticLayers? {
        let w = Int(canvasSize.width), h = Int(canvasSize.height)
        guard w >= 2, h >= 2, let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let fullRect = CGRect(origin: .zero, size: canvasSize)
        let shortEdge = min(canvasSize.width, canvasSize.height)
        let radius = min(CGFloat(settings.cornerRadius) * shortEdge / 720.0, min(cardRect.width, cardRect.height) / 2)
        let cardPath = CGPath(roundedRect: cardRect, cornerWidth: radius, cornerHeight: radius, transform: nil)

        func makeBitmap(_ draw: (CGContext) -> Void) -> CIImage? {
            guard let ctx = CGContext(
                data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                space: colorSpace, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return nil }
            draw(ctx)
            guard let img = ctx.makeImage() else { return nil }
            return CIImage(cgImage: img)
        }

        let drawShadow: (CGContext) -> Void = { ctx in
            guard settings.shadowIntensity > 0.01 && settings.padding > 0.001 else { return }
            ctx.saveGState()
            let blur = CGFloat(14 + settings.shadowIntensity * 34) * shortEdge / 720.0
            let offsetY = -CGFloat(6 + settings.shadowIntensity * 14) * shortEdge / 720.0
            ctx.setShadow(
                offset: CGSize(width: 0, height: offsetY),
                blur: blur,
                color: CGColor(red: 0.03, green: 0.05, blue: 0.12, alpha: CGFloat(0.22 + settings.shadowIntensity * 0.36))
            )
            ctx.addPath(cardPath)
            ctx.setFillColor(CGColor(red: 0.06, green: 0.08, blue: 0.14, alpha: 1))
            ctx.fillPath()
            ctx.restoreGState()
        }

        let backdropWithShadow: CIImage? = settings.backdrop == .blurSelf ? nil : makeBitmap { ctx in
            let colors = settings.backdrop.gradientColors.map(\.cgColor) as CFArray
            let locations: [CGFloat] = [0.0, 0.52, 1.0]
            if let gradient = CGGradient(colorsSpace: colorSpace, colors: colors, locations: locations) {
                ctx.drawLinearGradient(
                    gradient,
                    start: CGPoint(x: fullRect.minX, y: fullRect.maxY),
                    end: CGPoint(x: fullRect.maxX, y: fullRect.minY),
                    options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
                )
            }
            drawShadow(ctx)
        }

        let shadowOnly: CIImage? = settings.backdrop == .blurSelf && settings.shadowIntensity > 0.01 && settings.padding > 0.001
            ? makeBitmap(drawShadow)
            : nil

        let cardAlphaMask: CIImage? = radius > 0.5 ? makeBitmap { ctx in
            ctx.addPath(cardPath)
            ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
            ctx.fillPath()
        } : nil

        let cardBorder: CIImage? = settings.padding > 0.001 ? makeBitmap { ctx in
            ctx.addPath(cardPath)
            let borderAlpha: CGFloat = settings.backdrop == .paper ? 0.12 : 0.22
            ctx.setStrokeColor(
                settings.backdrop == .paper
                    ? CGColor(red: 0.06, green: 0.09, blue: 0.16, alpha: borderAlpha)
                    : CGColor(red: 1, green: 1, blue: 1, alpha: borderAlpha)
            )
            ctx.setLineWidth(max(1, shortEdge / 720.0))
            ctx.strokePath()
        } : nil

        return GPUStaticLayers(
            backdropWithShadow: backdropWithShadow,
            shadowOnly: shadowOnly,
            cardAlphaMask: cardAlphaMask,
            cardBorder: cardBorder
        )
    }

    private final class GPUAnnotationCache: @unchecked Sendable {
        private let cache = NSCache<NSString, CIImage>()

        init() {
            cache.countLimit = 4
            cache.totalCostLimit = 48 * 1024 * 1024
        }

        func image(for indices: [Int], in annotations: [RecordingAnnotation], size: CGSize) throws -> CIImage? {
            let key = "\(Int(size.width))x\(Int(size.height)):\(indices)" as NSString
            if let cached = cache.object(forKey: key) { return cached }
            guard let ctx = CGContext(
                data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return nil }
            ctx.translateBy(x: 0, y: size.height)
            ctx.scaleBy(x: 1, y: -1)
            RecordingAnnotationRenderer.draw(indices.map { annotations[$0] }, in: ctx, size: size)
            guard let cg = ctx.makeImage() else { return nil }
            let ci = CIImage(cgImage: cg)
            cache.setObject(ci, forKey: key, cost: cg.bytesPerRow * cg.height)
            return ci
        }
    }

    private static func drawBackdrop(
        _ backdrop: RecordingStudioBackdrop,
        source: CGImage,
        in ctx: CGContext,
        rect: CGRect,
        colorSpace: CGColorSpace
    ) {
        if backdrop == .blurSelf {
            let ci = CIImage(cgImage: source)
            let clamped = ci.clampedToExtent()
            let blurRadius = max(18, min(rect.width, rect.height) * 0.045)
            let blurred = clamped
                .applyingGaussianBlur(sigma: Double(blurRadius))
                .cropped(to: ci.extent)
            if let cgBlur = ciContext.createCGImage(blurred, from: ci.extent) {
                let scale = max(rect.width / CGFloat(cgBlur.width), rect.height / CGFloat(cgBlur.height))
                let drawW = CGFloat(cgBlur.width) * scale
                let drawH = CGFloat(cgBlur.height) * scale
                let drawRect = CGRect(
                    x: rect.midX - drawW / 2,
                    y: rect.midY - drawH / 2,
                    width: drawW,
                    height: drawH
                )
                ctx.draw(cgBlur, in: drawRect)
                ctx.setFillColor(CGColor(red: 0.04, green: 0.06, blue: 0.12, alpha: 0.24))
                ctx.fill(rect)
                return
            }
        }

        let colors = backdrop.gradientColors.map(\.cgColor) as CFArray
        let locations: [CGFloat] = [0.0, 0.52, 1.0]
        if let gradient = CGGradient(colorsSpace: colorSpace, colors: colors, locations: locations) {
            ctx.drawLinearGradient(
                gradient,
                start: CGPoint(x: rect.minX, y: rect.maxY),
                end: CGPoint(x: rect.maxX, y: rect.minY),
                options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
            )
        }
    }

    private static func applyCamera(
        _ camera: RecordingStudioCamera.State,
        motionBlur: Bool,
        to image: CGImage
    ) -> CGImage {
        guard camera.scale > 1.002 else { return image }
        let w = CGFloat(image.width)
        let h = CGFloat(image.height)
        let cropW = max(2, w / CGFloat(camera.scale))
        let cropH = max(2, h / CGFloat(camera.scale))
        // CoreGraphics cropping(to:) 使用左上为原点的像素坐标，与 focusX/focusY 完全一致
        let cx = CGFloat(camera.focusX) * w
        let cy = CGFloat(camera.focusY) * h
        let minX = min(max(0, cx - cropW / 2), w - cropW)
        let minY = min(max(0, cy - cropH / 2), h - cropH)
        let cropRect = CGRect(x: minX, y: minY, width: cropW, height: cropH).integral
        guard let cropped = image.cropping(to: cropRect) else { return image }

        // 推镜过渡时叠加轻微动态模糊
        if motionBlur && camera.velocity > 0.25 {
            let blurAmount = min(5.0, (camera.velocity - 0.25) * 1.6)
            let ci = CIImage(cgImage: cropped)
            if let filter = CIFilter(name: "CIZoomBlur") {
                filter.setValue(ci.clampedToExtent(), forKey: kCIInputImageKey)
                filter.setValue(CIVector(x: ci.extent.midX, y: ci.extent.midY), forKey: kCIInputCenterKey)
                filter.setValue(blurAmount, forKey: kCIInputAmountKey)
                if let output = filter.outputImage?.cropped(to: ci.extent),
                   let cg = ciContext.createCGImage(output, from: ci.extent) {
                    return cg
                }
            }
        }
        return cropped
    }
}

// MARK: - 音频波形提取与 PCM 后期处理

public enum RecordingAudioWaveform {
    /// 从视频音轨提取归一化峰值波形（0...1），无音轨时返回空数组。
    public static func extract(from asset: AVURLAsset, bucketCount: Int = 72) async -> [Float] {
        guard bucketCount > 0 else { return [] }
        guard let track = try? await asset.loadTracks(withMediaType: .audio).first else { return [] }
        let duration = (try? await asset.load(.duration).seconds) ?? 0
        guard duration.isFinite, duration > 0 else { return [] }
        guard let reader = try? AVAssetReader(asset: asset) else { return [] }
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVLinearPCMBitDepthKey: 32,
            AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ]
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: settings)
        output.alwaysCopiesSampleData = false
        guard reader.canAdd(output) else { return [] }
        reader.add(output)
        guard reader.startReading() else { return [] }

        var peaks = [Float](repeating: 0, count: bucketCount)
        var maxPeak: Float = 0.001

        while let sampleBuffer = output.copyNextSampleBuffer() {
            if Task.isCancelled {
                reader.cancelReading()
                return []
            }
            let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer).seconds
            let bucket = min(bucketCount - 1, max(0, Int((pts / duration) * Double(bucketCount))))
            guard let blockBuffer = CMSampleBufferGetDataBuffer(sampleBuffer) else { continue }
            var lengthAtOffset = 0
            var totalLength = 0
            var dataPointer: UnsafeMutablePointer<Int8>?
            let status = CMBlockBufferGetDataPointer(
                blockBuffer,
                atOffset: 0,
                lengthAtOffsetOut: &lengthAtOffset,
                totalLengthOut: &totalLength,
                dataPointerOut: &dataPointer
            )
            guard status == kCMBlockBufferNoErr, let dataPointer, totalLength >= 4 else { continue }
            let floatCount = totalLength / MemoryLayout<Float>.size
            let samples = UnsafeRawPointer(dataPointer).bindMemory(to: Float.self, capacity: floatCount)
            var localPeak: Float = peaks[bucket]
            let step = max(1, floatCount / 128)
            var idx = 0
            while idx < floatCount {
                let value = abs(samples[idx])
                if value > localPeak { localPeak = value }
                idx += step
            }
            peaks[bucket] = localPeak
            if localPeak > maxPeak { maxPeak = localPeak }
        }

        // 轻度归一化，让语音波形清晰可见
        let scale = maxPeak > 0.02 ? (1.0 / maxPeak) : 1.0
        return peaks.map { min(1.0, max(0.06, $0 * scale)) }
    }
}

public enum RecordingAudioProcessor {
    /// 处理单帧 Float32 交错 PCM 缓冲：支持增益放大（带软限幅）与立体声转单声道（L+R 平均写入双声道）。
    public static func processInterleavedFloat32(
        _ samples: inout [Float],
        channels: Int,
        edits: RecordingAudioEdits
    ) {
        guard channels >= 1, !samples.isEmpty else { return }
        if edits.isMuted {
            for i in samples.indices { samples[i] = 0 }
            return
        }
        let gain = edits.gain
        let frameCount = samples.count / channels
        for f in 0..<frameCount {
            let base = f * channels
            if edits.convertToMono && channels >= 2 {
                var sum: Float = 0
                for c in 0..<channels { sum += samples[base + c] }
                let mono = softClip((sum / Float(channels)) * gain)
                for c in 0..<channels { samples[base + c] = mono }
            } else {
                for c in 0..<channels {
                    samples[base + c] = softClip(samples[base + c] * gain)
                }
            }
        }
    }

    private static func softClip(_ value: Float) -> Float {
        if value > 1.0 { return 1.0 }
        if value < -1.0 { return -1.0 }
        return value
    }

    /// 将源视频的指定时间段音轨按 `edits`（增益 / 转单声道）离线渲染成临时 M4A 文件。
    static func renderProcessedAudio(
        from asset: AVURLAsset,
        range: RecordingTimeRange,
        edits: RecordingAudioEdits
    ) async throws -> URL? {
        guard !edits.isMuted else { return nil }
        guard let track = try await asset.loadTracks(withMediaType: .audio).first else { return nil }

        let reader = try AVAssetReader(asset: asset)
        reader.timeRange = range.cmTimeRange
        let sampleRate = 48_000.0
        let channels = 2
        let readSettings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: sampleRate,
            AVNumberOfChannelsKey: channels,
            AVLinearPCMBitDepthKey: 32,
            AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ]
        let readerOutput = AVAssetReaderTrackOutput(track: track, outputSettings: readSettings)
        guard reader.canAdd(readerOutput) else { return nil }
        reader.add(readerOutput)

        let outURL = FileManager.default.temporaryDirectory
            .appendingPathComponent(".tapsnap-audio-\(UUID().uuidString).m4a")
        let writer = try AVAssetWriter(outputURL: outURL, fileType: .m4a)
        let writeSettings: [String: Any] = [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: sampleRate,
            AVNumberOfChannelsKey: channels,
            AVEncoderBitRateKey: 128_000,
        ]
        let writerInput = AVAssetWriterInput(mediaType: .audio, outputSettings: writeSettings)
        writerInput.expectsMediaDataInRealTime = false
        guard writer.canAdd(writerInput) else { return nil }
        writer.add(writerInput)

        guard reader.startReading(), writer.startWriting() else {
            try? FileManager.default.removeItem(at: outURL)
            throw VideoTrimError.failed("无法处理录屏音频轨道")
        }
        writer.startSession(atSourceTime: .zero)

        let startPTS = range.cmTimeRange.start
        var formatDesc: CMAudioFormatDescription?
        var asbd = AudioStreamBasicDescription(
            mSampleRate: sampleRate,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: UInt32(channels * 4),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(channels * 4),
            mChannelsPerFrame: UInt32(channels),
            mBitsPerChannel: 32,
            mReserved: 0
        )
        CMAudioFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            asbd: &asbd,
            layoutSize: 0,
            layout: nil,
            magicCookieSize: 0,
            magicCookie: nil,
            extensions: nil,
            formatDescriptionOut: &formatDesc
        )

        while let buffer = readerOutput.copyNextSampleBuffer() {
            try Task.checkCancellation()
            while !writerInput.isReadyForMoreMediaData {
                try await Task.sleep(nanoseconds: 2_000_000)
            }
            guard let block = CMSampleBufferGetDataBuffer(buffer) else { continue }
            let length = CMBlockBufferGetDataLength(block)
            guard length >= 4 else { continue }
            var floats = [Float](repeating: 0, count: length / MemoryLayout<Float>.size)
            floats.withUnsafeMutableBytes { raw in
                if let base = raw.baseAddress {
                    _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: base)
                }
            }
            processInterleavedFloat32(&floats, channels: channels, edits: edits)

            let numSamples = floats.count / channels
            let originalPTS = CMSampleBufferGetPresentationTimeStamp(buffer)
            let shiftedPTS = CMTimeMaximum(.zero, CMTimeSubtract(originalPTS, startPTS))

            var newBlock: CMBlockBuffer?
            let byteCount = floats.count * MemoryLayout<Float>.size
            CMBlockBufferCreateWithMemoryBlock(
                allocator: kCFAllocatorDefault,
                memoryBlock: nil,
                blockLength: byteCount,
                blockAllocator: kCFAllocatorDefault,
                customBlockSource: nil,
                offsetToData: 0,
                dataLength: byteCount,
                flags: 0,
                blockBufferOut: &newBlock
            )
            guard let newBlock, let formatDesc else { continue }
            floats.withUnsafeBytes { raw in
                if let base = raw.baseAddress {
                    _ = CMBlockBufferReplaceDataBytes(with: base, blockBuffer: newBlock, offsetIntoDestination: 0, dataLength: byteCount)
                }
            }
            var timing = CMSampleTimingInfo(
                duration: CMTime(value: 1, timescale: CMTimeScale(sampleRate)),
                presentationTimeStamp: shiftedPTS,
                decodeTimeStamp: .invalid
            )
            var outBuffer: CMSampleBuffer?
            CMSampleBufferCreate(
                allocator: kCFAllocatorDefault,
                dataBuffer: newBlock,
                dataReady: true,
                makeDataReadyCallback: nil,
                refcon: nil,
                formatDescription: formatDesc,
                sampleCount: numSamples,
                sampleTimingEntryCount: 1,
                sampleTimingArray: &timing,
                sampleSizeEntryCount: 0,
                sampleSizeArray: nil,
                sampleBufferOut: &outBuffer
            )
            if let outBuffer {
                writerInput.append(outBuffer)
            }
        }

        writerInput.markAsFinished()
        await writer.finishWriting()
        guard writer.status == .completed else {
            try? FileManager.default.removeItem(at: outURL)
            throw VideoTrimError.failed(writer.error?.localizedDescription ?? "音频导出失败")
        }
        return outURL
    }
}
