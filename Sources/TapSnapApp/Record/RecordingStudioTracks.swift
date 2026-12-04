import AppKit
import CoreImage
import TapSnapCore
import TapSnapMedia

// MARK: - 缩放关键帧时间轴轨道（Indigo 胶囊 + 缓入缓出肩部 + 拖动调节）

@MainActor
final class RecordingZoomTimeline: NSView {
    var duration: TimeInterval = 0 { didSet { refresh() } }
    var playhead: TimeInterval = 0 { didSet { if playhead != oldValue { needsDisplay = true } } }
    var trimRange: RecordingTimeRange? { didSet { needsDisplay = true } }
    var segments: [RecordingZoomSegment] = [] { didSet { if segments != oldValue { refresh() } } }
    var selectedID: UUID? { didSet { if selectedID != oldValue { refresh() } } }
    var selectedIDs: Set<UUID> = [] { didSet { if selectedIDs != oldValue { refresh() } } }
    var isEnabled = false {
        didSet {
            if !isEnabled { drag = nil; isScrubbing = false }
            refresh()
        }
    }
    var isDark = true { didSet { needsDisplay = true } }
    var isZoomActive = false { didSet { if isZoomActive != oldValue { needsDisplay = true } } }

    var onSelect: ((UUID, Bool, Bool) -> Void)?
    var onSeek: ((TimeInterval, Bool) -> Void)?
    var onChangeSegment: ((RecordingZoomSegment) -> Void)?
    var onActivateTrack: (() -> Void)?
    var onSelectAll: (() -> Void)?
    var onDeleteSelected: (() -> Void)?
    var onClearAll: (() -> Void)?
    var onApplySelectedScaleToAll: ((UUID) -> Void)?

    private enum DragTarget { case start, end, body }
    private struct Drag {
        let original: RecordingZoomSegment
        let target: DragTarget
        let originX: CGFloat
        var current: RecordingZoomSegment
    }

    private var drag: Drag?
    private var isScrubbing = false
    private var track: CGRect { bounds.insetBy(dx: 11, dy: 2) }

    override var isFlipped: Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityRole(.group)
        setAccessibilityLabel("缩放关键帧轨道")
        toolTip = "点按缩放段跳转并编辑焦点，拖动左右两端调节时长"
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private func refresh() {
        needsDisplay = true
        window?.invalidateCursorRects(for: self)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard track.width > 0, track.height > 0, let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.saveGState()
        let bgPath = NSBezierPath(roundedRect: track, xRadius: 7, yRadius: 7)
        (isDark
            ? NSColor(srgbRed: 0.14, green: 0.16, blue: 0.25, alpha: 0.52)
            : NSColor(srgbRed: 0.92, green: 0.93, blue: 0.98, alpha: 0.85)).setFill()
        bgPath.fill()
        bgPath.addClip()

        if segments.isEmpty {
            let text = "点击左侧「+」在当前时刻插入平滑缩放镜头" as NSString
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 10, weight: .medium),
                .foregroundColor: NSColor.secondaryLabelColor.withAlphaComponent(0.72),
            ]
            let size = text.size(withAttributes: attrs)
            text.draw(at: CGPoint(x: track.minX + 10, y: track.midY - size.height / 2), withAttributes: attrs)
        } else {
            ctx.saveGState()
            if !isZoomActive {
                ctx.setAlpha(0.36)
            }
            for seg in segments {
                let effective = (drag?.original.id == seg.id ? drag?.current : nil) ?? seg
                let isSelected = selectedIDs.contains(seg.id) || seg.id == selectedID
                drawSegment(effective, selected: isSelected, in: ctx)
            }
            ctx.restoreGState()
        }

        if let trimRange {
            NSColor.windowBackgroundColor.withAlphaComponent(0.50).setFill()
            let left = x(at: trimRange.start), right = x(at: trimRange.end)
            CGRect(x: track.minX, y: track.minY, width: max(0, left - track.minX), height: track.height).fill()
            CGRect(x: right, y: track.minY, width: max(0, track.maxX - right), height: track.height).fill()
        }

        if duration > 0 {
            let px = x(at: playhead)
            (isDark ? NSColor.white.withAlphaComponent(0.85) : NSColor.labelColor.withAlphaComponent(0.75)).setFill()
            CGRect(x: px - 0.5, y: track.minY, width: 1, height: track.height).fill()
        }
        ctx.restoreGState()

        (isDark ? NSColor.white.withAlphaComponent(0.08) : NSColor.black.withAlphaComponent(0.06)).setStroke()
        let border = NSBezierPath(roundedRect: track.insetBy(dx: 0.5, dy: 0.5), xRadius: 7, yRadius: 7)
        border.lineWidth = 1
        border.stroke()
    }

    private func drawSegment(_ seg: RecordingZoomSegment, selected: Bool, in ctx: CGContext) {
        let rect = frame(for: seg)
        let capsule = NSBezierPath(roundedRect: rect.insetBy(dx: 0.5, dy: 0.5), xRadius: 6, yRadius: 6)
        let indigo = NSColor(srgbRed: 0.388, green: 0.400, blue: 0.945, alpha: 1) // #6366F1
        let fill = selected
            ? indigo.withAlphaComponent(isDark ? 0.46 : 0.30)
            : indigo.withAlphaComponent(isDark ? 0.28 : 0.16)
        fill.setFill()
        capsule.fill()

        // 左右缓入缓出肩部高光
        let rampW = min(rect.width * 0.24, 14)
        if rampW >= 4 {
            ctx.saveGState()
            capsule.addClip()
            indigo.withAlphaComponent(selected ? 0.35 : 0.20).setFill()
            CGRect(x: rect.minX, y: rect.minY, width: rampW, height: rect.height).fill()
            CGRect(x: rect.maxX - rampW, y: rect.minY, width: rampW, height: rect.height).fill()
            ctx.restoreGState()
        }

        (selected ? indigo : indigo.withAlphaComponent(0.55)).setStroke()
        capsule.lineWidth = selected ? 1.4 : 1.0
        capsule.stroke()

        if rect.width >= 36 {
            let label = String(format: "%.1f× · %@", seg.scale, seg.label) as NSString
            let para = NSMutableParagraphStyle()
            para.lineBreakMode = .byTruncatingTail
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: selected ? .semibold : .medium),
                .foregroundColor: isDark ? NSColor.white : NSColor(srgbRed: 0.18, green: 0.19, blue: 0.52, alpha: 1),
                .paragraphStyle: para,
            ]
            label.draw(in: rect.insetBy(dx: 7, dy: 2), withAttributes: attrs)
        }

        if selected && rect.width >= 16 {
            indigo.setFill()
            for hx in [rect.minX + 2, rect.maxX - 4.5] {
                NSBezierPath(roundedRect: CGRect(x: hx, y: rect.minY + 4, width: 2.5, height: rect.height - 8),
                             xRadius: 1.2, yRadius: 1.2).fill()
            }
        }
    }

    private func frame(for seg: RecordingZoomSegment) -> CGRect {
        let left = x(at: seg.start), right = x(at: seg.end)
        let width = min(track.width, max(8, right - left))
        let origin = min(max(track.minX, left), track.maxX - width)
        return CGRect(x: origin, y: track.minY + 2, width: width, height: max(10, track.height - 4))
    }

    override func resetCursorRects() {
        guard isEnabled, duration > 0, track.width > 0 else { return }
        addCursorRect(track, cursor: .crosshair)
        for seg in segments {
            let rect = frame(for: seg)
            addCursorRect(rect, cursor: .openHand)
            let edge = min(6, rect.width / 3)
            addCursorRect(CGRect(x: rect.minX - 2, y: rect.minY, width: edge + 2, height: rect.height), cursor: .resizeLeftRight)
            addCursorRect(CGRect(x: rect.maxX - edge, y: rect.minY, width: edge + 2, height: rect.height), cursor: .resizeLeftRight)
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard isEnabled, duration > 0, track.width > 0 else { return }
        onActivateTrack?()
        let point = convert(event.locationInWindow, from: nil)
        if let seg = segments.last(where: { frame(for: $0).insetBy(dx: -3, dy: 0).contains(point) }) {
            let additive = event.modifierFlags.contains(.command)
            let rangeExtend = event.modifierFlags.contains(.shift)
            if additive || rangeExtend {
                onSelect?(seg.id, additive, rangeExtend)
                return
            }
            let rect = frame(for: seg)
            let edge = min(7, rect.width / 3)
            let target: DragTarget
            if abs(point.x - rect.minX) <= edge { target = .start }
            else if abs(point.x - rect.maxX) <= edge { target = .end }
            else { target = .body }
            drag = Drag(original: seg, target: target, originX: point.x, current: seg)
            onSelect?(seg.id, false, false)
            return
        }
        if track.contains(point) {
            isScrubbing = true
            onSeek?(time(at: point.x), true)
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard isEnabled, !segments.isEmpty else { return nil }
        let point = convert(event.locationInWindow, from: nil)
        let hit = segments.last(where: { frame(for: $0).insetBy(dx: -3, dy: 0).contains(point) })
        if let hit, !selectedIDs.contains(hit.id) {
            onSelect?(hit.id, false, false)
        }
        let menu = NSMenu()
        let selectAllItem = NSMenuItem(title: "全选全部缩放段 (⌘A)", action: #selector(contextSelectAll), keyEquivalent: "")
        selectAllItem.target = self
        menu.addItem(selectAllItem)

        if let targetSeg = hit ?? segments.first(where: { $0.id == selectedID }) {
            let applyAll = NSMenuItem(
                title: String(format: "将 %.2f× 倍率应用到全部", targetSeg.scale),
                action: #selector(contextApplyScaleToAll(_:)),
                keyEquivalent: ""
            )
            applyAll.target = self
            applyAll.representedObject = targetSeg.id
            menu.addItem(applyAll)
        }

        menu.addItem(.separator())
        let deleteCount = max(selectedIDs.count, hit != nil ? 1 : 0)
        if deleteCount > 0 {
            let del = NSMenuItem(
                title: deleteCount > 1 ? "删除所选 \(deleteCount) 个缩放段 (⌫)" : "删除该缩放段 (⌫)",
                action: #selector(contextDeleteSelected),
                keyEquivalent: ""
            )
            del.target = self
            menu.addItem(del)
        }
        let clearAll = NSMenuItem(title: "清空全部缩放段", action: #selector(contextClearAll), keyEquivalent: "")
        clearAll.target = self
        menu.addItem(clearAll)
        return menu
    }

    @objc private func contextSelectAll() { onSelectAll?() }
    @objc private func contextDeleteSelected() { onDeleteSelected?() }
    @objc private func contextClearAll() { onClearAll?() }
    @objc private func contextApplyScaleToAll(_ sender: NSMenuItem) {
        if let id = sender.representedObject as? UUID { onApplySelectedScaleToAll?(id) }
    }

    override func mouseDragged(with event: NSEvent) {
        guard isEnabled, duration > 0, track.width > 0 else { return }
        let px = convert(event.locationInWindow, from: nil).x
        if var drag {
            let delta = duration * Double((px - drag.originX) / track.width)
            let minSpan = min(0.4, duration)
            let sorted = segments.filter { $0.id != drag.original.id }.sorted { $0.start < $1.start }
            let leftLimit = (sorted.last { $0.end <= drag.original.start + 0.01 }?.end ?? 0) + (sorted.contains { $0.end <= drag.original.start + 0.01 } ? 0.05 : 0)
            let rightLimit = (sorted.first { $0.start >= drag.original.end - 0.01 }?.start ?? duration) - (sorted.contains { $0.start >= drag.original.end - 0.01 } ? 0.05 : 0)

            var next = drag.original
            switch drag.target {
            case .start:
                next.start = min(max(leftLimit, drag.original.start + delta), drag.original.end - minSpan)
            case .end:
                next.end = max(min(rightLimit, drag.original.end + delta), drag.original.start + minSpan)
            case .body:
                let span = drag.original.end - drag.original.start
                let shifted = min(max(leftLimit, drag.original.start + delta), max(leftLimit, rightLimit - span))
                next.start = shifted
                next.end = shifted + span
            }
            drag.current = next
            self.drag = drag
            needsDisplay = true
        } else if isScrubbing {
            onSeek?(time(at: px), true)
        }
    }

    override func mouseUp(with event: NSEvent) {
        let px = convert(event.locationInWindow, from: nil).x
        let finished = drag
        let wasScrubbing = isScrubbing
        drag = nil
        isScrubbing = false
        refresh()
        if let finished, finished.current != finished.original {
            onChangeSegment?(finished.current)
        } else if wasScrubbing, track.width > 0 {
            onSeek?(time(at: px), false)
        }
    }

    private func x(at time: TimeInterval) -> CGFloat {
        track.minX + track.width * (duration > 0 ? min(1, max(0, time / duration)) : 0)
    }

    private func time(at x: CGFloat) -> TimeInterval {
        duration * Double(min(1, max(0, (x - track.minX) / track.width)))
    }
}

// MARK: - 音频波形时间轴轨道（真实 PCM 峰值 + 音量增益/静音实时反馈）

@MainActor
final class RecordingAudioWaveformTrack: NSView {
    var duration: TimeInterval = 0 { didSet { needsDisplay = true } }
    var playhead: TimeInterval = 0 { didSet { if playhead != oldValue { needsDisplay = true } } }
    var trimRange: RecordingTimeRange? { didSet { needsDisplay = true } }
    var peaks: [Float] = [] { didSet { needsDisplay = true } }
    var audioEdits = RecordingAudioEdits() { didSet { if audioEdits != oldValue { needsDisplay = true } } }
    var hasAudioTrack = false { didSet { needsDisplay = true } }
    var isEnabled = false
    var isDark = true { didSet { needsDisplay = true } }

    var onSeek: ((TimeInterval, Bool) -> Void)?
    var onActivateTrack: (() -> Void)?

    private var isScrubbing = false
    private var track: CGRect { bounds.insetBy(dx: 11, dy: 2) }

    override var isFlipped: Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityRole(.group)
        setAccessibilityLabel("音频波形轨道")
        toolTip = "点击切换至音频面板，拖动定位播放头"
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func draw(_ dirtyRect: NSRect) {
        guard track.width > 0, track.height > 0, let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.saveGState()
        let bgPath = NSBezierPath(roundedRect: track, xRadius: 7, yRadius: 7)
        (isDark
            ? NSColor(srgbRed: 0.08, green: 0.16, blue: 0.14, alpha: 0.52)
            : NSColor(srgbRed: 0.91, green: 0.97, blue: 0.95, alpha: 0.88)).setFill()
        bgPath.fill()
        bgPath.addClip()

        if !hasAudioTrack {
            let text = "当前录屏未包含音频轨" as NSString
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 10, weight: .medium),
                .foregroundColor: NSColor.secondaryLabelColor.withAlphaComponent(0.72),
            ]
            let size = text.size(withAttributes: attrs)
            text.draw(at: CGPoint(x: track.minX + 10, y: track.midY - size.height / 2), withAttributes: attrs)
        } else {
            let barSamples = peaks.isEmpty ? [Float](repeating: 0.12, count: 64) : peaks
            let count = barSamples.count
            let slotW = track.width / CGFloat(max(1, count))
            let barW = max(1.5, min(3.4, slotW * 0.56))
            let gain = CGFloat(audioEdits.gain)
            let emerald = audioEdits.isMuted
                ? NSColor.secondaryLabelColor.withAlphaComponent(0.28)
                : NSColor(srgbRed: 0.063, green: 0.725, blue: 0.506, alpha: isDark ? 0.86 : 0.78) // #10B981
            emerald.setFill()
            let maxBarH = max(4, track.height - 6)
            for (idx, peak) in barSamples.enumerated() {
                let amp = audioEdits.isMuted ? 0.08 : min(1.0, max(0.08, CGFloat(peak) * gain))
                let h = max(2, amp * maxBarH)
                let x = track.minX + (CGFloat(idx) + 0.5) * slotW - barW / 2
                let rect = CGRect(x: x, y: track.midY - h / 2, width: barW, height: h)
                NSBezierPath(roundedRect: rect, xRadius: barW / 2, yRadius: barW / 2).fill()
            }

            if audioEdits.isMuted || audioEdits.volumePercent != 100 || audioEdits.convertToMono {
                var tags: [String] = []
                if audioEdits.isMuted { tags.append("已静音") }
                else if audioEdits.volumePercent != 100 { tags.append("\(audioEdits.volumePercent)%") }
                if audioEdits.convertToMono && !audioEdits.isMuted { tags.append("单声道") }
                let badge = tags.joined(separator: " · ") as NSString
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: NSFont.monospacedDigitSystemFont(ofSize: 9.5, weight: .semibold),
                    .foregroundColor: isDark ? NSColor.white : NSColor(srgbRed: 0.04, green: 0.36, blue: 0.25, alpha: 1),
                ]
                let sz = badge.size(withAttributes: attrs)
                let pill = CGRect(x: track.maxX - sz.width - 14, y: track.midY - (sz.height + 4) / 2,
                                  width: sz.width + 10, height: sz.height + 4)
                (isDark ? NSColor.black.withAlphaComponent(0.55) : NSColor.white.withAlphaComponent(0.82)).setFill()
                NSBezierPath(roundedRect: pill, xRadius: pill.height / 2, yRadius: pill.height / 2).fill()
                badge.draw(at: CGPoint(x: pill.minX + 5, y: pill.minY + 2), withAttributes: attrs)
            }
        }

        if let trimRange {
            NSColor.windowBackgroundColor.withAlphaComponent(0.50).setFill()
            let left = x(at: trimRange.start), right = x(at: trimRange.end)
            CGRect(x: track.minX, y: track.minY, width: max(0, left - track.minX), height: track.height).fill()
            CGRect(x: right, y: track.minY, width: max(0, track.maxX - right), height: track.height).fill()
        }

        if duration > 0 {
            let px = x(at: playhead)
            (isDark ? NSColor.white.withAlphaComponent(0.85) : NSColor.labelColor.withAlphaComponent(0.75)).setFill()
            CGRect(x: px - 0.5, y: track.minY, width: 1, height: track.height).fill()
        }
        ctx.restoreGState()

        (isDark ? NSColor.white.withAlphaComponent(0.08) : NSColor.black.withAlphaComponent(0.06)).setStroke()
        let border = NSBezierPath(roundedRect: track.insetBy(dx: 0.5, dy: 0.5), xRadius: 7, yRadius: 7)
        border.lineWidth = 1
        border.stroke()
    }

    override func mouseDown(with event: NSEvent) {
        onActivateTrack?()
        guard isEnabled, duration > 0, track.width > 0 else { return }
        let point = convert(event.locationInWindow, from: nil)
        guard track.contains(point) else { return }
        isScrubbing = true
        onSeek?(time(at: point.x), true)
    }

    override func mouseDragged(with event: NSEvent) {
        guard isScrubbing, duration > 0, track.width > 0 else { return }
        let px = convert(event.locationInWindow, from: nil).x
        onSeek?(time(at: px), true)
    }

    override func mouseUp(with event: NSEvent) {
        guard isScrubbing else { return }
        isScrubbing = false
        guard duration > 0, track.width > 0 else { return }
        onSeek?(time(at: convert(event.locationInWindow, from: nil).x), false)
    }

    private func x(at time: TimeInterval) -> CGFloat {
        track.minX + track.width * (duration > 0 ? min(1, max(0, time / duration)) : 0)
    }

    private func time(at x: CGFloat) -> TimeInterval {
        duration * Double(min(1, max(0, (x - track.minX) / track.width)))
    }
}

// MARK: - Studio 实时舞台视图（背景材质 + 画幅裁框 + 圆角阴影 + 实时缩放 + 焦点靶心）

@MainActor
final class RecordingStudioStageView: NSView {
    let mediaClipView = NSView()
    let mediaTransformContainer = NSView()

    private let backdropHost = NSView()
    private let backdropGradient = CAGradientLayer()
    private let blurImageLayer = CALayer()
    private let cardShadowHost = NSView()
    private let cardBorderLayer = CAShapeLayer()
    private let reticleOverlay = ZoomFocusReticleView()

    var isDark = true { didSet { updateVisuals() } }
    var videoNaturalSize: CGSize = .zero { didSet { needsLayout = true } }
    var settings: RecordingStudioSettings = .raw { didSet { updateVisuals(); needsLayout = true } }
    var compareOriginal = false { didSet { updateVisuals(); needsLayout = true } }
    var cameraState: RecordingStudioCamera.State = .identity { didSet { applyCameraTransform() } }
    var blurPosterImage: CGImage? {
        didSet {
            blurImageLayer.contents = blurPosterImage
            updateVisuals()
        }
    }
    var showsFocusReticle = false {
        didSet {
            reticleOverlay.isHidden = !showsFocusReticle
            reticleOverlay.needsDisplay = true
        }
    }
    var focusPoint: CGPoint = CGPoint(x: 0.5, y: 0.5) {
        didSet { reticleOverlay.focusPoint = focusPoint }
    }
    var onChangeFocusPoint: ((CGPoint) -> Void)? {
        didSet { reticleOverlay.onChangeFocus = onChangeFocusPoint }
    }
    var shouldPassReticleHitThrough: ((NSPoint) -> Bool)? {
        didSet { reticleOverlay.shouldPassThrough = shouldPassReticleHitThrough }
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = false

        backdropHost.wantsLayer = true
        backdropHost.layer?.cornerRadius = 12
        backdropHost.layer?.masksToBounds = true
        backdropGradient.startPoint = CGPoint(x: 0, y: 1)
        backdropGradient.endPoint = CGPoint(x: 1, y: 0)
        blurImageLayer.contentsGravity = .resizeAspectFill
        backdropHost.layer?.addSublayer(backdropGradient)
        backdropHost.layer?.addSublayer(blurImageLayer)
        addSubview(backdropHost)

        cardShadowHost.wantsLayer = true
        cardShadowHost.layer?.masksToBounds = false
        backdropHost.addSubview(cardShadowHost)

        mediaClipView.wantsLayer = true
        mediaClipView.clipsToBounds = true
        mediaClipView.layer?.masksToBounds = true
        cardShadowHost.addSubview(mediaClipView)

        mediaTransformContainer.wantsLayer = true
        mediaTransformContainer.layer?.masksToBounds = false
        mediaClipView.addSubview(mediaTransformContainer)

        cardBorderLayer.fillColor = NSColor.clear.cgColor
        cardBorderLayer.lineWidth = 1
        cardShadowHost.layer?.addSublayer(cardBorderLayer)

        reticleOverlay.isHidden = true
        mediaClipView.addSubview(reticleOverlay)
        updateVisuals()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private var effectiveSettings: RecordingStudioSettings {
        compareOriginal ? .raw : settings
    }

    private func updateVisuals() {
        let s = effectiveSettings
        let isRaw = s.isVideoIdentity

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        if isRaw {
            backdropGradient.isHidden = true
            blurImageLayer.isHidden = true
            backdropHost.layer?.backgroundColor = (isDark
                ? NSColor(srgbRed: 0.08, green: 0.10, blue: 0.15, alpha: 0.65)
                : NSColor.white.withAlphaComponent(0.55)).cgColor
            backdropHost.layer?.borderWidth = 1
            backdropHost.layer?.borderColor = (isDark
                ? NSColor.white.withAlphaComponent(0.10)
                : NSColor.black.withAlphaComponent(0.07)).cgColor
        } else {
            backdropHost.layer?.backgroundColor = NSColor.clear.cgColor
            backdropHost.layer?.borderWidth = 1
            backdropHost.layer?.borderColor = (isDark
                ? NSColor.white.withAlphaComponent(0.14)
                : NSColor.black.withAlphaComponent(0.08)).cgColor
            if s.backdrop == .blurSelf, blurPosterImage != nil {
                backdropGradient.isHidden = true
                blurImageLayer.isHidden = false
                blurImageLayer.opacity = 0.85
            } else {
                blurImageLayer.isHidden = true
                backdropGradient.isHidden = false
                backdropGradient.colors = s.backdrop.gradientColors.map(\.cgColor)
            }
        }

        let hasFrame = !isRaw && s.padding > 0.001
        if hasFrame && s.shadowIntensity > 0.01 {
            cardShadowHost.layer?.shadowColor = NSColor.black.cgColor
            cardShadowHost.layer?.shadowOpacity = Float(0.22 + s.shadowIntensity * 0.36)
            cardShadowHost.layer?.shadowRadius = CGFloat(8 + s.shadowIntensity * 22)
            cardShadowHost.layer?.shadowOffset = CGSize(width: 0, height: -CGFloat(4 + s.shadowIntensity * 10))
        } else {
            cardShadowHost.layer?.shadowOpacity = 0
        }

        cardBorderLayer.isHidden = !hasFrame
        cardBorderLayer.strokeColor = (s.backdrop == .paper
            ? NSColor.black.withAlphaComponent(0.12)
            : NSColor.white.withAlphaComponent(0.26)).cgColor

        CATransaction.commit()
        applyCameraTransform()
    }

    override func layout() {
        super.layout()
        guard bounds.width > 4, bounds.height > 4 else { return }
        let s = effectiveSettings
        let isRaw = s.isVideoIdentity

        let canvasRect: CGRect
        if isRaw {
            canvasRect = bounds
        } else {
            let source = videoNaturalSize.width > 0 && videoNaturalSize.height > 0 ? videoNaturalSize : CGSize(width: 16, height: 9)
            let outSize = s.aspect.outputSize(for: source)
            let scale = min(bounds.width / outSize.width, bounds.height / outSize.height)
            let w = outSize.width * scale
            let h = outSize.height * scale
            canvasRect = CGRect(x: (bounds.width - w) / 2, y: (bounds.height - h) / 2, width: w, height: h).integral
        }

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        backdropHost.frame = canvasRect
        backdropGradient.frame = backdropHost.bounds
        blurImageLayer.frame = backdropHost.bounds

        let cardRect: CGRect
        if isRaw {
            cardRect = backdropHost.bounds
        } else {
            let source = videoNaturalSize.width > 0 && videoNaturalSize.height > 0 ? videoNaturalSize : canvasRect.size
            cardRect = RecordingStudioRenderer.cardRect(sourceSize: source, canvasSize: backdropHost.bounds.size, padding: s.padding).integral
        }

        cardShadowHost.frame = cardRect
        mediaClipView.frame = cardShadowHost.bounds
        let radius = isRaw
            ? CGFloat(12)
            : CGFloat(s.cornerRadius) * min(backdropHost.bounds.width, backdropHost.bounds.height) / 720.0
        let clampedR = min(radius, min(cardRect.width, cardRect.height) / 2)
        mediaClipView.layer?.cornerRadius = clampedR
        cardShadowHost.layer?.cornerRadius = clampedR
        cardBorderLayer.frame = cardShadowHost.bounds
        cardBorderLayer.path = CGPath(roundedRect: cardShadowHost.bounds.insetBy(dx: 0.5, dy: 0.5),
                                      cornerWidth: max(0, clampedR - 0.5),
                                      cornerHeight: max(0, clampedR - 0.5), transform: nil)

        mediaTransformContainer.layer?.transform = CATransform3DIdentity
        reticleOverlay.frame = mediaClipView.bounds
        CATransaction.commit()
        applyCameraTransform()
    }

    private func applyCameraTransform() {
        let s = effectiveSettings
        let cam = compareOriginal ? .identity : cameraState
        let w = mediaClipView.bounds.width
        let h = mediaClipView.bounds.height
        guard w > 1, h > 1 else { return }

        // 使用真实 NSView.frame 缩放而非 CALayer.transform：
        // AppKit 的 hitTest / convert(_:from:) 会忽略 CALayer.transform，
        // 改为驱动 frame 缩放后，放大态下的标注点选、拖动、缩放与新建全部像素级精准对齐。
        let targetFrame: CGRect
        if !s.autoZoomEnabled || cam.scale <= 1.002 {
            targetFrame = mediaClipView.bounds
        } else {
            let scale = CGFloat(cam.scale)
            // 在 AppKit 默认左下原点坐标里，focusY 是左上原点 (0=顶, 1=底)
            let desiredOffsetX = (0.5 - CGFloat(cam.focusX)) * w * scale
            let desiredOffsetY = (CGFloat(cam.focusY) - 0.5) * h * scale
            let maxShiftX = (w * scale - w) / 2
            let maxShiftY = (h * scale - h) / 2
            let tx = min(max(-maxShiftX, desiredOffsetX), maxShiftX)
            let ty = min(max(-maxShiftY, desiredOffsetY), maxShiftY)
            let scaledW = w * scale
            let scaledH = h * scale
            targetFrame = CGRect(
                x: (w - scaledW) / 2 + tx,
                y: (h - scaledH) / 2 + ty,
                width: scaledW,
                height: scaledH
            )
        }

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        mediaTransformContainer.layer?.transform = CATransform3DIdentity
        if mediaTransformContainer.frame != targetFrame {
            mediaTransformContainer.frame = targetFrame
        }
        let targetBounds = mediaTransformContainer.bounds
        for sub in mediaTransformContainer.subviews where sub.frame != targetBounds {
            sub.frame = targetBounds
        }
        CATransaction.commit()
    }
}

/// 缩放焦点可视化靶心：用户处于「缩放」面板时点击/拖动画布即可直改放大焦点；
/// 若点中下方已有标注（且不在靶心圆环内），自动穿透给标注画布，避免遮挡标注选中与编辑。
@MainActor
private final class ZoomFocusReticleView: NSView {
    var focusPoint = CGPoint(x: 0.5, y: 0.5) { didSet { needsDisplay = true } }
    var onChangeFocus: ((CGPoint) -> Void)?
    var shouldPassThrough: ((NSPoint) -> Bool)?

    override var isFlipped: Bool { true }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden else { return nil }
        let local = convert(point, from: superview)
        guard bounds.contains(local) else { return nil }
        let px = focusPoint.x * bounds.width
        let py = focusPoint.y * bounds.height
        let onReticleRing = hypot(local.x - px, local.y - py) <= 24
        if !onReticleRing, shouldPassThrough?(point) == true {
            return nil
        }
        return self
    }

    override func draw(_ dirtyRect: NSRect) {
        guard bounds.width > 10, bounds.height > 10 else { return }
        let px = focusPoint.x * bounds.width
        let py = focusPoint.y * bounds.height
        let indigo = NSColor(srgbRed: 0.388, green: 0.400, blue: 0.945, alpha: 0.95)

        let outer = CGRect(x: px - 18, y: py - 18, width: 36, height: 36)
        indigo.withAlphaComponent(0.16).setFill()
        NSBezierPath(ovalIn: outer).fill()
        indigo.setStroke()
        let ring = NSBezierPath(ovalIn: outer)
        ring.lineWidth = 1.6
        ring.stroke()

        let cross = NSBezierPath()
        cross.move(to: CGPoint(x: px - 24, y: py))
        cross.line(to: CGPoint(x: px - 10, y: py))
        cross.move(to: CGPoint(x: px + 10, y: py))
        cross.line(to: CGPoint(x: px + 24, y: py))
        cross.move(to: CGPoint(x: px, y: py - 24))
        cross.line(to: CGPoint(x: px, y: py - 10))
        cross.move(to: CGPoint(x: px, y: py + 10))
        cross.line(to: CGPoint(x: px, y: py + 24))
        cross.lineWidth = 1.4
        cross.stroke()

        NSColor.white.setFill()
        NSBezierPath(ovalIn: CGRect(x: px - 3.5, y: py - 3.5, width: 7, height: 7)).fill()
    }

    override func mouseDown(with event: NSEvent) {
        updateFocus(from: event)
    }

    override func mouseDragged(with event: NSEvent) {
        updateFocus(from: event)
    }

    private func updateFocus(from event: NSEvent) {
        guard bounds.width > 1, bounds.height > 1 else { return }
        let local = convert(event.locationInWindow, from: nil)
        let nx = min(0.92, max(0.08, local.x / bounds.width))
        let ny = min(0.92, max(0.08, local.y / bounds.height))
        focusPoint = CGPoint(x: nx, y: ny)
        onChangeFocus?(focusPoint)
    }
}
