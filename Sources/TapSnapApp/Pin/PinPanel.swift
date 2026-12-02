import AppKit
import Foundation
import TapSnapConfig
import TapSnapCore
import TapSnapSystem
import TapSnapTheme
import TapSnapToast
import VisionKit

/// 一个贴图面板。
///
/// 无边框、非激活窗口，支持置顶、鼠标穿透、滚轮缩放、右键菜单和可配置的双击关闭。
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
        // 拖动交由 PinImageView.mouseDown 在非文字区域调用 performDrag，避免抢占贴图上的 Live Text 划词选区。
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
        (contentView as? PinImageView)?.recognitionTask?.cancel()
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

    override func sendEvent(_ event: NSEvent) {
        super.sendEvent(event)
        // 用户在贴图上刚拖选完 Live Text 文字时确保面板拿到键盘焦点，便于立刻按 ⌘C 复制。
        if event.type == .leftMouseUp,
           let pinView = contentView as? PinImageView,
           pinView.hasActiveTextSelection {
            if !NSApp.isActive {
                NSApp.activate(ignoringOtherApps: true)
            }
            if !isKeyWindow {
                makeKey()
            }
        }
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

/// 贴图视图（显示图片 + 原生 Live Text 划词复制 + 滚轮缩放/右键菜单/双击关闭）。
final class PinImageView: NSView {
    private static let liveTextAnalyzer = ImageAnalyzer()

    var item: PinItem {
        didSet {
            if item.image !== oldValue.image {
                layer?.contents = item.image
                syncBackingImageAndResetLiveText()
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

    private let backingImageView = NSImageView()
    private let liveTextOverlay = ImageAnalysisOverlayView()
    private var liveTextTask: Task<Void, Never>?
    private var analyzedImageID: UUID?
    private var hoverTrackingArea: NSTrackingArea?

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

        if item.sourceText == nil, ImageAnalyzer.isSupported {
            backingImageView.frame = bounds
            backingImageView.autoresizingMask = [.width, .height]
            backingImageView.imageScaling = .scaleAxesIndependently
            backingImageView.imageFrameStyle = .none
            backingImageView.alphaValue = 0.001
            backingImageView.image = NSImage(cgImage: item.image, size: CGSize(width: item.image.width, height: item.image.height))
            addSubview(backingImageView)

            liveTextOverlay.frame = bounds
            liveTextOverlay.autoresizingMask = [.width, .height]
            liveTextOverlay.trackingImageView = backingImageView
            liveTextOverlay.preferredInteractionTypes = .textSelection
            liveTextOverlay.isSupplementaryInterfaceHidden = true
            addSubview(liveTextOverlay)
        }
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        let local = convert(point, from: superview)
        guard bounds.contains(local) else { return nil }
        if liveTextOverlay.analysis != nil,
           !NSEvent.modifierFlags.contains(.option),
           liveTextOverlay.hasInteractiveItem(at: liveTextOverlay.convert(local, from: self)) {
            return liveTextOverlay.hitTest(local) ?? self
        }
        return self
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    deinit {
        liveTextTask?.cancel()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let hoverTrackingArea { removeTrackingArea(hoverTrackingArea) }
        let area = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { ensureLiveTextAnalysis() }
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        ensureLiveTextAnalysis()
    }

    private func syncBackingImageAndResetLiveText() {
        liveTextTask?.cancel()
        liveTextTask = nil
        analyzedImageID = nil
        liveTextOverlay.resetSelection()
        liveTextOverlay.analysis = nil
        if item.sourceText == nil, ImageAnalyzer.isSupported {
            backingImageView.image = NSImage(cgImage: item.image, size: CGSize(width: item.image.width, height: item.image.height))
        }
    }

    private func ensureLiveTextAnalysis() {
        guard item.sourceText == nil, ImageAnalyzer.isSupported else { return }
        guard analyzedImageID != item.imageID, liveTextTask == nil else { return }
        let targetID = item.imageID
        let image = item.image
        liveTextTask = Task { @MainActor [weak self] in
            defer { self?.liveTextTask = nil }
            let configuration = ImageAnalyzer.Configuration(.text)
            if let analysis = try? await Self.liveTextAnalyzer.analyze(image, orientation: .up, configuration: configuration),
               !Task.isCancelled, let self, self.item.imageID == targetID {
                self.analyzedImageID = targetID
                if analysis.hasResults(for: .text) {
                    self.liveTextOverlay.analysis = analysis
                }
            }
        }
    }

    var hasActiveTextSelection: Bool { activeSelectedText != nil }

    private var activeSelectedText: String? {
        guard liveTextOverlay.hasActiveTextSelection else { return nil }
        let trimmed = liveTextOverlay.selectedText.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : liveTextOverlay.selectedText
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
        window?.makeFirstResponder(self)
        if liveTextOverlay.hasActiveTextSelection {
            liveTextOverlay.resetSelection()
        }
        if event.clickCount == 2, doubleClickToClose {
            onClose?()
            return
        }
        window?.performDrag(with: event)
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
            if liveTextOverlay.hasActiveTextSelection {
                liveTextOverlay.resetSelection()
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
        ToastCenter.shared.success("已复制选中文字")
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
        if let selected = activeSelectedText { copySelectedText(selected) }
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
