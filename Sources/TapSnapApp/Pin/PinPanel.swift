import AppKit
import Foundation
import os
import TapSnapConfig
import TapSnapCore
import TapSnapSystem
import TapSnapTheme
import TapSnapToast
import Vision

/// 一个贴图面板。
///
/// 无边框、非激活窗口，支持置顶、鼠标穿透、滚轮缩放、原位划词复制、右键菜单和可配置的双击关闭。
final class PinPanel: NSPanel, NSWindowDelegate {
    var onFrameChanged: ((CGRect) -> Void)?
    private var halo: PinHaloPanel?
    private var haloEnabled = false
    private var haloAppearance = PinShadowAppearance()
    private var placingInitialFrame = true
    private var suppressFrameNotification = false

    init(frame: CGRect) {
        super.init(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        // 拖动交由 PinImageView.mouseDown 在非文字区域调用 performDrag，避免抢占贴图上的直接划词选字。
        isMovableByWindowBackground = false
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        level = .floating
        animationBehavior = .none
        // NSPanel 默认随 App 失活隐藏；贴图必须一直贴着，不然切个 App 就没了。
        hidesOnDeactivate = false
        // 默认贴图自身不出现在截图结果里；开启演示模式后允许被截屏/录屏捕获。
        ScreenCaptureProtection.apply(to: self, isPin: true)
        if self.frame != frame { setFrame(frame, display: false) }
        delegate = self
    }

    // 截图可跨屏或覆盖菜单栏，长图也可以从源选区向屏幕下方延伸。
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        placingInitialFrame ? frameRect : super.constrainFrameRect(frameRect, to: screen)
    }

    func windowDidMove(_ notification: Notification) {
        guard !suppressFrameNotification else { return }
        onFrameChanged?(frame)
    }
    func windowWillClose(_ notification: Notification) {
        if let pinView = contentView as? PinImageView {
            pinView.recognitionTask?.cancel()
            pinView.cancelTextRecognition()
        }
        removeHalo()
    }
    func windowDidResize(_ notification: Notification) {
        guard !suppressFrameNotification else { return }
        halo?.follow(pinFrame: frame, interactive: false)
        onFrameChanged?(frame)
    }

    /// 原子更新贴图与阴影外框；交互缩放期间跳过 `windowDidResize` 回调和 CPU 阴影重绘，保持高帧率。
    func applyZoomFrame(_ newFrame: CGRect, interactive: Bool) {
        suppressFrameNotification = true
        defer { suppressFrameNotification = false }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            context.allowsImplicitAnimation = false
            setFrame(newFrame, display: !interactive)
            contentView?.frame = CGRect(origin: .zero, size: newFrame.size)
            halo?.follow(pinFrame: newFrame, interactive: interactive)
        }
        CATransaction.commit()
    }

    func finishInteractiveZoom() {
        halo?.finishInteractiveResize()
    }

    func updateHalo(enabled: Bool, appearance: PinShadowAppearance? = nil) {
        haloEnabled = enabled
        if let appearance { haloAppearance = appearance }
        guard enabled, isVisible else {
            removeHalo()
            return
        }

        let halo = self.halo ?? PinHaloPanel(pinFrame: frame, appearance: haloAppearance)
        halo.update(appearance: haloAppearance, pinFrame: frame)
        if halo.level != level { halo.level = level }
        if halo.alphaValue != alphaValue { halo.alphaValue = alphaValue }
        if self.halo == nil {
            self.halo = halo
            addChildWindow(halo, ordered: .below)
        }
    }

    override func orderFrontRegardless() {
        super.orderFrontRegardless()
        placingInitialFrame = false
        updateHalo(enabled: haloEnabled)
    }

    override func orderOut(_ sender: Any?) {
        removeHalo()
        super.orderOut(sender)
    }

    private func removeHalo() {
        guard let halo else { return }
        self.halo = nil
        removeChildWindow(halo)
        halo.close()
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

// MARK: - 贴图原位 Vision 字符级选字模型与绘制层

struct PinTextCharacter: Sendable, Equatable {
    let lineIndex: Int
    let character: String
    /// Vision 归一化坐标（原点在左下，与 AppKit 非翻转坐标系一致）。
    let normalizedBounds: CGRect
}

struct PinTextLine: Sendable, Equatable {
    let lineIndex: Int
    let text: String
    let normalizedBounds: CGRect
    let charStart: Int
    let charEnd: Int
}

struct PinTextDocument: Sendable, Equatable {
    let lines: [PinTextLine]
    let chars: [PinTextCharacter]
    var isEmpty: Bool { chars.isEmpty }
}

private final class PinTextOverlayView: NSView {
    var document = PinTextDocument(lines: [], chars: []) { didSet { needsDisplay = true } }
    var hoveredLineIndex: Int? { didSet { if oldValue != hoveredLineIndex { needsDisplay = true } } }
    var selectionRange: ClosedRange<Int>? { didSet { if oldValue != selectionRange { needsDisplay = true } } }
    var isSelecting = false { didSet { if oldValue != isSelecting { needsDisplay = true } } }
    var hoveredCopyPill = false { didSet { if oldValue != hoveredCopyPill { needsDisplay = true } } }
    private(set) var copyPillRect: CGRect = .zero

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func viewRect(for normalized: CGRect) -> CGRect {
        CGRect(
            x: normalized.minX * bounds.width,
            y: normalized.minY * bounds.height,
            width: normalized.width * bounds.width,
            height: normalized.height * bounds.height
        )
    }

    override func draw(_ dirtyRect: NSRect) {
        guard !document.isEmpty, bounds.width > 1, bounds.height > 1 else {
            copyPillRect = .zero
            return
        }

        // 1. 悬停文字行时给一层极轻的提示底色，让用户直观知道这里可直接划词
        if selectionRange == nil, let hoveredLine = hoveredLineIndex,
           hoveredLine >= 0, hoveredLine < document.lines.count {
            let lineRect = viewRect(for: document.lines[hoveredLine].normalizedBounds).insetBy(dx: -3, dy: -1.5)
            let path = NSBezierPath(roundedRect: lineRect, xRadius: 3.5, yRadius: 3.5)
            NSColor(srgbRed: 0.04, green: 0.52, blue: 1.0, alpha: 0.10).setFill()
            path.fill()
        }

        // 2. 选中区间按行合并为连续平滑高亮条，不出现字间竖缝
        guard let range = selectionRange else {
            copyPillRect = .zero
            return
        }
        let lo = max(0, min(range.lowerBound, document.chars.count - 1))
        let hi = max(lo, min(range.upperBound, document.chars.count - 1))

        var lineBands: [Int: CGRect] = [:]
        var orderedLineKeys: [Int] = []
        var unionRect = CGRect.null
        for idx in lo...hi {
            let ch = document.chars[idx]
            let r = viewRect(for: ch.normalizedBounds)
            if let existing = lineBands[ch.lineIndex] {
                lineBands[ch.lineIndex] = existing.union(r)
            } else {
                lineBands[ch.lineIndex] = r
                orderedLineKeys.append(ch.lineIndex)
            }
            unionRect = unionRect.isNull ? r : unionRect.union(r)
        }

        let fillColor = NSColor(srgbRed: 0.04, green: 0.52, blue: 1.0, alpha: 0.34)
        let strokeColor = NSColor(srgbRed: 0.04, green: 0.52, blue: 1.0, alpha: 0.62)
        for lineKey in orderedLineKeys {
            guard let band = lineBands[lineKey] else { continue }
            let padded = band.insetBy(dx: -1.5, dy: -1.0)
            let path = NSBezierPath(roundedRect: padded, xRadius: 3.5, yRadius: 3.5)
            fillColor.setFill()
            path.fill()
            strokeColor.setStroke()
            path.lineWidth = 0.8
            path.stroke()
        }

        // 3. 松手后在选区旁弹出「复制」蓝色胶囊，一键直拷
        if !isSelecting, !unionRect.isNull {
            let label = "复制文字" as NSString
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
                .foregroundColor: NSColor.white,
            ]
            let textSize = label.size(withAttributes: attrs)
            let pw = ceil(textSize.width) + 18
            let ph: CGFloat = 24
            let px = min(max(4, unionRect.midX - pw / 2), max(4, bounds.width - pw - 4))
            // AppKit 非翻转坐标：minY 是视觉底部，优先放选区下方，不够放则放上方
            let belowY = unionRect.minY - ph - 6
            let aboveY = unionRect.maxY + 6
            let py: CGFloat
            if belowY >= 4 {
                py = belowY
            } else if aboveY + ph <= bounds.height - 4 {
                py = aboveY
            } else {
                py = max(4, min(bounds.height - ph - 4, unionRect.minY))
            }
            let pillRect = CGRect(x: px, y: py, width: pw, height: ph)
            copyPillRect = pillRect

            NSGraphicsContext.saveGraphicsState()
            let shadow = NSShadow()
            shadow.shadowColor = NSColor.black.withAlphaComponent(0.32)
            shadow.shadowBlurRadius = 8
            shadow.shadowOffset = NSSize(width: 0, height: -2)
            shadow.set()

            let pillPath = NSBezierPath(roundedRect: pillRect, xRadius: ph / 2, yRadius: ph / 2)
            let bg = hoveredCopyPill
                ? NSColor(srgbRed: 0.18, green: 0.58, blue: 1.0, alpha: 0.98)
                : NSColor(srgbRed: 0.04, green: 0.52, blue: 1.0, alpha: 0.96)
            bg.setFill()
            pillPath.fill()
            NSGraphicsContext.restoreGraphicsState()

            NSColor.white.withAlphaComponent(0.28).setStroke()
            pillPath.lineWidth = 0.75
            pillPath.stroke()

            let textOrigin = CGPoint(x: pillRect.minX + (pw - textSize.width) / 2,
                                     y: pillRect.minY + (ph - textSize.height) / 2)
            label.draw(at: textOrigin, withAttributes: attrs)
        } else {
            copyPillRect = .zero
        }
    }
}

/// 贴图视图（显示图片 + 免按修饰键直接划词复制 + 滚轮缩放/右键菜单/双击关闭）。
final class PinImageView: NSView {
    var item: PinItem {
        didSet {
            if item.image !== oldValue.image {
                layer?.contents = item.image
                resetTextRecognition()
                if window != nil { ensureTextRecognition() }
            }
        }
    }
    var onClose: (() -> Void)?
    var onCopy: (() -> Void)?
    var onCopyImage: (() -> Void)?
    var onRecognizeText: ((CGImage) -> Task<Void, Never>?)?
    private(set) var recognitionTask: Task<Void, Never>?
    var onSave: (() -> Void)?
    var onRotate: ((Bool) -> Void)?
    var onFlip: ((Bool) -> Void)?
    var onScaleChange: ((CGFloat) -> Void)?
    var onInteractiveZoom: ((CGFloat, Bool, CGPoint) -> Void)?
    var onOpacityChange: ((Double) -> Void)?
    var onToggleClickThrough: (() -> Void)?
    var onToggleAlwaysOnTop: (() -> Void)?
    var onMoveToGroup: ((String?) -> Void)?
    var groupChoices: (() -> [String])?
    var shadowStyleChoice: (() -> PinShadowStyle?)?
    var onSelectShadowStyle: ((PinShadowStyle?) -> Void)?
    var doubleClickToClose = true

    private let textOverlay = PinTextOverlayView()
    private var textDoc = PinTextDocument(lines: [], chars: [])
    private var textOcrTask: Task<Void, Never>?
    private var analyzedImageID: UUID?
    private var hoverTrackingArea: NSTrackingArea?

    private var anchorIndex: Int?
    private var currentIndex: Int?
    private var pendingAnchorIndex: Int?
    private var dragOrigin: CGPoint = .zero
    private var isSelectingText = false
    private var hasDraggedPastThreshold = false

    init(item: PinItem) {
        self.item = item
        super.init(frame: CGRect(origin: .zero, size: item.frame.size))
        // 原图在窗口显示前就交给 Core Animation，拖动只需移动已有图层。
        let imageLayer = CALayer()
        imageLayer.contentsGravity = .resize
        imageLayer.minificationFilter = .trilinear
        imageLayer.actions = ["contents": NSNull()]
        imageLayer.contents = item.image
        layer = imageLayer
        wantsLayer = true

        textOverlay.frame = bounds
        textOverlay.autoresizingMask = [.width, .height]
        addSubview(textOverlay)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    deinit {
        textOcrTask?.cancel()
    }

    /// 供单元测试直接注入 OCR 文档，验证划词命中与选中提取逻辑。
    func installTextDocumentForTesting(_ document: PinTextDocument) {
        textDoc = document
        analyzedImageID = item.imageID
        textOverlay.document = document
        clearTextSelection()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let hoverTrackingArea { removeTrackingArea(hoverTrackingArea) }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .mouseMoved, .cursorUpdate, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil {
            ensureTextRecognition()
        } else {
            cancelTextRecognition()
        }
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        ensureTextRecognition()
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        textOverlay.hoveredLineIndex = nil
        textOverlay.hoveredCopyPill = false
        if !isSelectingText { NSCursor.arrow.set() }
    }

    override func cursorUpdate(with event: NSEvent) {
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    override func flagsChanged(with event: NSEvent) {
        super.flagsChanged(with: event)
        if let window {
            let local = convert(window.mouseLocationOutsideOfEventStream, from: nil)
            if bounds.contains(local) { updateHover(at: local) }
        }
    }

    private static let ocrQueue = DispatchQueue(label: "com.tapsnap.pin.ocr", qos: .utility)

    func cancelTextRecognition() {
        textOcrTask?.cancel()
        textOcrTask = nil
    }

    private func resetTextRecognition() {
        cancelTextRecognition()
        analyzedImageID = nil
        textDoc = PinTextDocument(lines: [], chars: [])
        textOverlay.document = textDoc
        clearTextSelection()
    }

    private func ensureTextRecognition() {
        guard item.sourceText == nil else { return }
        guard item.image.width >= 24, item.image.height >= 24 else { return }
        guard analyzedImageID != item.imageID, textOcrTask == nil else { return }
        let targetID = item.imageID
        let image = item.image
        let cancelled = OSAllocatedUnfairLock(initialState: false)
        textOcrTask = Task { @MainActor [weak self] in
            defer { self?.textOcrTask = nil }
            try? await Task.sleep(for: .milliseconds(60))
            guard !Task.isCancelled, let self, self.window != nil, self.item.imageID == targetID else { return }
            let doc: PinTextDocument = await withTaskCancellationHandler {
                await withCheckedContinuation { continuation in
                    Self.ocrQueue.async {
                        if cancelled.withLock({ $0 }) {
                            continuation.resume(returning: PinTextDocument(lines: [], chars: []))
                            return
                        }
                        continuation.resume(returning: Self.recognizeCharacterDocument(in: image))
                    }
                }
            } onCancel: {
                cancelled.withLock { $0 = true }
            }
            guard !Task.isCancelled, self.window != nil, self.item.imageID == targetID else { return }
            self.analyzedImageID = targetID
            self.textDoc = doc
            self.textOverlay.document = doc
            if let window = self.window {
                let local = self.convert(window.mouseLocationOutsideOfEventStream, from: nil)
                if self.bounds.contains(local) { self.updateHover(at: local) }
            }
        }
    }

    private nonisolated static func recognizeCharacterDocument(in image: CGImage) -> PinTextDocument {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]
        request.usesLanguageCorrection = true
        request.automaticallyDetectsLanguage = true

        let handler = VNImageRequestHandler(cgImage: image, options: [:])
        do {
            try handler.perform([request])
        } catch {
            return PinTextDocument(lines: [], chars: [])
        }
        guard let observations = request.results, !observations.isEmpty else {
            return PinTextDocument(lines: [], chars: [])
        }

        // 按视觉阅读顺序排序（自上而下，同行自左而右；Vision 原点在左下，故 midY 大者在上方）。
        let sorted = observations.sorted { a, b in
            let rowTol = max(a.boundingBox.height, b.boundingBox.height) * 0.55
            if abs(a.boundingBox.midY - b.boundingBox.midY) > rowTol {
                return a.boundingBox.midY > b.boundingBox.midY
            }
            return a.boundingBox.minX < b.boundingBox.minX
        }

        var lines: [PinTextLine] = []
        var chars: [PinTextCharacter] = []

        for obs in sorted {
            guard let candidate = obs.topCandidates(1).first else { continue }
            let text = candidate.string
            guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
            let lineIdx = lines.count
            let charStart = chars.count
            let totalCount = max(1, text.count)
            let lineBox = obs.boundingBox

            var pos = 0
            var idx = text.startIndex
            while idx < text.endIndex {
                let next = text.index(after: idx)
                let ch = String(text[idx..<next])
                let box: CGRect
                if let exact = try? candidate.boundingBox(for: idx..<next)?.boundingBox,
                   !exact.isEmpty, exact.width.isFinite, exact.height.isFinite {
                    box = exact
                } else {
                    let fracStart = CGFloat(pos) / CGFloat(totalCount)
                    let fracW = 1.0 / CGFloat(totalCount)
                    box = CGRect(
                        x: lineBox.minX + lineBox.width * fracStart,
                        y: lineBox.minY,
                        width: max(0.001, lineBox.width * fracW),
                        height: lineBox.height
                    )
                }
                chars.append(PinTextCharacter(lineIndex: lineIdx, character: ch, normalizedBounds: box))
                idx = next
                pos += 1
            }

            if chars.count > charStart {
                lines.append(PinTextLine(
                    lineIndex: lineIdx,
                    text: text,
                    normalizedBounds: lineBox,
                    charStart: charStart,
                    charEnd: chars.count - 1
                ))
            }
        }
        return PinTextDocument(lines: lines, chars: chars)
    }

    var hasActiveTextSelection: Bool { activeSelectedText != nil }

    var activeSelectedText: String? {
        guard let lo = anchorIndex, let hi = currentIndex, !textDoc.isEmpty else { return nil }
        let start = max(0, min(lo, hi))
        let end = min(textDoc.chars.count - 1, max(lo, hi))
        guard start <= end else { return nil }
        var output = ""
        for i in start...end {
            if i > start && textDoc.chars[i].lineIndex != textDoc.chars[i - 1].lineIndex {
                output.append("\n")
            }
            output.append(textDoc.chars[i].character)
        }
        let trimmed = output.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private func clearTextSelection() {
        anchorIndex = nil
        currentIndex = nil
        pendingAnchorIndex = nil
        isSelectingText = false
        hasDraggedPastThreshold = false
        textOverlay.selectionRange = nil
        textOverlay.isSelecting = false
        textOverlay.hoveredCopyPill = false
    }

    private func syncOverlaySelection() {
        if let a = anchorIndex, let c = currentIndex, !textDoc.isEmpty {
            let lo = max(0, min(a, c))
            let hi = min(textDoc.chars.count - 1, max(a, c))
            textOverlay.selectionRange = lo...hi
        } else {
            textOverlay.selectionRange = nil
        }
        textOverlay.isSelecting = isSelectingText
    }

    /// 宽容的整行命中（含词间空格与行边外扩），保证直接从任意文字附近起拖即可顺滑选字，不会误拖窗口。
    func hitLineIndex(at point: CGPoint) -> Int? {
        guard !textDoc.isEmpty, bounds.width > 1, bounds.height > 1 else { return nil }
        var bestLine: Int?
        var bestDist = CGFloat.greatestFiniteMagnitude
        for line in textDoc.lines {
            let rect = textOverlay.viewRect(for: line.normalizedBounds)
            let inflated = rect.insetBy(dx: -8, dy: -4)
            guard inflated.contains(point) else { continue }
            let dy = abs(point.y - rect.midY)
            if dy < bestDist {
                bestDist = dy
                bestLine = line.lineIndex
            }
        }
        return bestLine
    }

    func hitCharIndex(at point: CGPoint) -> Int? {
        guard let lineIdx = hitLineIndex(at: point) else { return nil }
        let line = textDoc.lines[lineIdx]
        var best = line.charStart
        var bestDx = CGFloat.greatestFiniteMagnitude
        for i in line.charStart...line.charEnd {
            let r = textOverlay.viewRect(for: textDoc.chars[i].normalizedBounds)
            let dx = point.x < r.minX ? (r.minX - point.x) : (point.x > r.maxX ? (point.x - r.maxX) : 0)
            let score = dx == 0 ? abs(point.x - r.midX) * 0.1 : dx + 1
            if score < bestDx {
                bestDx = score
                best = i
            }
        }
        return best
    }

    private func nearestCharIndex(to point: CGPoint) -> Int? {
        guard !textDoc.isEmpty, bounds.width > 1, bounds.height > 1 else { return nil }
        var bestLine = textDoc.lines[0]
        var bestLineScore = CGFloat.greatestFiniteMagnitude
        for line in textDoc.lines {
            let r = textOverlay.viewRect(for: line.normalizedBounds)
            let dy = point.y < r.minY ? (r.minY - point.y) : (point.y > r.maxY ? (point.y - r.maxY) : 0)
            let dx = point.x < r.minX ? (r.minX - point.x) : (point.x > r.maxX ? (point.x - r.maxX) : 0)
            let score = dy * dy * 16 + dx * dx * 0.25
            if score < bestLineScore {
                bestLineScore = score
                bestLine = line
            }
        }
        var best = bestLine.charStart
        var bestDx = CGFloat.greatestFiniteMagnitude
        for i in bestLine.charStart...bestLine.charEnd {
            let r = textOverlay.viewRect(for: textDoc.chars[i].normalizedBounds)
            let dx = abs(point.x - r.midX)
            if dx < bestDx {
                bestDx = dx
                best = i
            }
        }
        return best
    }

    private func updateHover(at point: CGPoint) {
        guard !isSelectingText else { return }
        let forceDrag = NSEvent.modifierFlags.contains(.option)
        let pillHot = !forceDrag && !textOverlay.copyPillRect.isEmpty && textOverlay.copyPillRect.contains(point)
        let lineHit = (forceDrag || pillHot) ? nil : hitLineIndex(at: point)
        textOverlay.hoveredCopyPill = pillHot
        textOverlay.hoveredLineIndex = lineHit
        if forceDrag {
            NSCursor.openHand.set()
        } else if pillHot {
            NSCursor.pointingHand.set()
        } else if lineHit != nil {
            NSCursor.iBeam.set()
        } else {
            NSCursor.arrow.set()
        }
    }

    override func scrollWheel(with event: NSEvent) {
        // 滚轮缩放贴图，按住 Option 滚动可调整透明度。
        let deltaY = event.scrollingDeltaY
        guard deltaY != 0 else { return }
        if event.modifierFlags.contains(.option) {
            let step = event.hasPreciseScrollingDeltas ? Double(deltaY) / 200 : Double(deltaY) * 0.06
            onOpacityChange?(min(max(item.opacity + step, 0.1), 1))
        } else if let onInteractiveZoom {
            onInteractiveZoom(deltaY, event.hasPreciseScrollingDeltas, NSEvent.mouseLocation)
        } else {
            let factor = CGFloat(exp(Double(min(max(deltaY, -80), 80)) / 200.0))
            let newScale = min(max(item.scale * factor, 0.1), 8)
            onScaleChange?(newScale)
        }
    }

    override func mouseDown(with event: NSEvent) {
        let local = convert(event.locationInWindow, from: nil)
        let forceDrag = event.modifierFlags.contains(.option)

        // 1. 点击悬浮「复制文字」胶囊：立即复制并清选区
        if !forceDrag, !textOverlay.copyPillRect.isEmpty, textOverlay.copyPillRect.contains(local) {
            if let selected = activeSelectedText {
                copySelectedText(selected)
            }
            clearTextSelection()
            updateHover(at: local)
            return
        }

        // 2. 落在文字行内且未按 Option：免按 Shift 直接划词 / 双击选整行
        if !forceDrag, let hitChar = hitCharIndex(at: local) {
            if event.clickCount >= 2 {
                let lineIdx = textDoc.chars[hitChar].lineIndex
                let line = textDoc.lines[lineIdx]
                anchorIndex = line.charStart
                currentIndex = line.charEnd
                pendingAnchorIndex = nil
                isSelectingText = false
                hasDraggedPastThreshold = true
                syncOverlaySelection()
                activateForKeyboardCopy()
                return
            }
            pendingAnchorIndex = hitChar
            dragOrigin = local
            isSelectingText = true
            hasDraggedPastThreshold = false
            anchorIndex = nil
            currentIndex = nil
            syncOverlaySelection()
            NSCursor.iBeam.set()
            return
        }

        // 3. 空白处或按住 Option：清除选字，支持双击关闭或拖动贴图
        clearTextSelection()
        window?.makeFirstResponder(self)
        if event.clickCount == 2, doubleClickToClose {
            onClose?()
            return
        }
        window?.performDrag(with: event)
    }

    override func mouseDragged(with event: NSEvent) {
        guard isSelectingText, let startChar = pendingAnchorIndex else {
            super.mouseDragged(with: event)
            return
        }
        let local = convert(event.locationInWindow, from: nil)
        if !hasDraggedPastThreshold {
            let dist = hypot(local.x - dragOrigin.x, local.y - dragOrigin.y)
            guard dist >= 2.5 else { return }
            hasDraggedPastThreshold = true
            anchorIndex = startChar
        }
        if let target = nearestCharIndex(to: local) {
            currentIndex = target
            syncOverlaySelection()
        }
        NSCursor.iBeam.set()
    }

    override func mouseUp(with event: NSEvent) {
        guard isSelectingText else {
            super.mouseUp(with: event)
            return
        }
        isSelectingText = false
        pendingAnchorIndex = nil
        if hasDraggedPastThreshold, activeSelectedText != nil {
            syncOverlaySelection()
            activateForKeyboardCopy()
        } else {
            clearTextSelection()
            window?.makeFirstResponder(self)
        }
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    private func activateForKeyboardCopy() {
        if !NSApp.isActive {
            NSApp.activate(ignoringOtherApps: true)
        }
        if let window, !window.isKeyWindow {
            window.makeKey()
        }
        window?.makeFirstResponder(self)
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override var acceptsFirstResponder: Bool { true }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command, event.keyCode == 8,
           let selected = activeSelectedText {
            copySelectedText(selected)
            return true
        }
        return super.performKeyEquivalent(with: event)
    }

    /// 点中贴图后按 Delete / 退格删掉它，Esc 先清选字再关窗；⌘C 有选字时复制选中文字，否则复制贴图。
    override func keyDown(with event: NSEvent) {
        if event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command, event.keyCode == 8 {
            if let selected = activeSelectedText {
                copySelectedText(selected)
            } else {
                onCopy?()
            }
            return
        }
        switch event.keyCode {
        case 53:
            if hasActiveTextSelection {
                clearTextSelection()
            } else {
                onClose?()
            }
        case 51, 117:
            onClose?()
        default:
            super.keyDown(with: event)
        }
    }

    private func copySelectedText(_ text: String) {
        let board = NSPasteboard.general
        board.clearContents()
        board.setString(text, forType: .string)
        ToastCenter.shared.success("已复制 \(text.count) 个字符")
    }

    override func rightMouseDown(with event: NSEvent) {
        NSMenu.popUpContextMenu(pinMenu(), with: event, for: self)
    }

    func pinMenu() -> NSMenu {
        let menu = NSMenu()
        var primaryEntries: [(String, Selector)] = []
        if activeSelectedText != nil {
            primaryEntries.append(("复制选中文字", #selector(copySelectedTextAction)))
        }
        primaryEntries.append(contentsOf: item.sourceText == nil
            ? [("复制", #selector(copyAction)), ("识别并复制文字", #selector(recognizeTextAction))]
            : [("复制文字", #selector(copyAction)), ("复制为图片", #selector(copyImageAction))])
        primaryEntries.append(contentsOf: [
            ("另存为…", #selector(saveAction)),
            ("向左旋转", #selector(rotateLeftAction)),
            ("向右旋转", #selector(rotateRightAction)),
            ("水平翻转", #selector(flipHorizontalAction)),
            ("垂直翻转", #selector(flipVerticalAction)),
            ("关闭", #selector(closeAction)),
        ])
        for (title, action) in primaryEntries {
            let entry = NSMenuItem(title: title, action: action, keyEquivalent: "")
            entry.target = self
            menu.addItem(entry)
        }
        menu.addItem(.separator())
        for (title, action, checked) in [
            ("保持置顶", #selector(toggleTopAction), item.isAlwaysOnTop),
            ("鼠标穿透（在贴图分组中恢复）", #selector(toggleClickThroughAction), item.isClickThrough),
        ] {
            let entry = NSMenuItem(title: title, action: action, keyEquivalent: "")
            entry.target = self
            entry.state = checked ? .on : .off
            menu.addItem(entry)
        }
        let groupMenu = NSMenu()
        for name in [""] + (groupChoices?() ?? []) {
            let entry = NSMenuItem(title: name.isEmpty ? "默认分组" : name, action: #selector(moveGroupAction(_:)), keyEquivalent: "")
            entry.representedObject = name
            entry.target = self
            entry.state = (item.group ?? "") == name ? .on : .off
            groupMenu.addItem(entry)
        }
        let groupEntry = NSMenuItem(title: "移到分组", action: nil, keyEquivalent: "")
        groupEntry.submenu = groupMenu
        menu.addItem(groupEntry)

        if let currentShadow = shadowStyleChoice {
            let shadowMenu = NSMenu()
            let activeStyle = currentShadow()
            for style in PinShadowStyle.allCases {
                let entry = NSMenuItem(title: style.displayName, action: #selector(selectShadowStyleAction(_:)), keyEquivalent: "")
                entry.representedObject = style.rawValue
                entry.target = self
                entry.state = activeStyle == style ? .on : .off
                shadowMenu.addItem(entry)
            }
            shadowMenu.addItem(.separator())
            let offEntry = NSMenuItem(title: "关闭阴影", action: #selector(selectShadowStyleAction(_:)), keyEquivalent: "")
            offEntry.representedObject = ""
            offEntry.target = self
            offEntry.state = activeStyle == nil ? .on : .off
            shadowMenu.addItem(offEntry)
            let shadowEntry = NSMenuItem(title: "阴影样式", action: nil, keyEquivalent: "")
            shadowEntry.submenu = shadowMenu
            menu.addItem(shadowEntry)
        }
        return menu
    }

    @objc private func selectShadowStyleAction(_ sender: NSMenuItem) {
        let raw = sender.representedObject as? String ?? ""
        onSelectShadowStyle?(PinShadowStyle(rawValue: raw))
    }

    @objc private func toggleTopAction() { onToggleAlwaysOnTop?() }
    @objc private func toggleClickThroughAction() { onToggleClickThrough?() }
    @objc private func moveGroupAction(_ sender: NSMenuItem) {
        let name = sender.representedObject as? String
        onMoveToGroup?(name?.isEmpty == false ? name : nil)
    }
    @objc private func copySelectedTextAction() {
        if let selected = activeSelectedText {
            copySelectedText(selected)
            clearTextSelection()
        }
    }
    @objc private func copyAction() { onCopy?() }
    @objc private func recognizeTextAction() {
        recognitionTask?.cancel()
        recognitionTask = onRecognizeText?(item.image)
    }
    @objc private func copyImageAction() { onCopyImage?() }
    @objc private func closeAction() { onClose?() }
    @objc private func saveAction() { onSave?() }
    @objc private func rotateLeftAction() { onRotate?(false) }
    @objc private func rotateRightAction() { onRotate?(true) }
    @objc private func flipHorizontalAction() { onFlip?(true) }
    @objc private func flipVerticalAction() { onFlip?(false) }
}
