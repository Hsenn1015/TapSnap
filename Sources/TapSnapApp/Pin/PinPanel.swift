import AppKit
import Foundation
import TapSnapConfig
import TapSnapCore
import TapSnapSystem
import TapSnapTheme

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
        isMovableByWindowBackground = true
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

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

/// 贴图视图（显示图片 + 处理滚轮缩放/右键菜单/双击关闭）。
final class PinImageView: NSView {
    var item: PinItem {
        didSet {
            if item.image !== oldValue.image { layer?.contents = item.image }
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
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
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
        if event.clickCount == 2, doubleClickToClose {
            onClose?()
            return
        }
        window?.performDrag(with: event)
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override var acceptsFirstResponder: Bool { true }

    /// 点中贴图后按 Delete / 退格删掉它，Esc 也能关；⌘C 复制当前贴图（文字贴图复制原文）。
    override func keyDown(with event: NSEvent) {
        if event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command, event.keyCode == 8 {
            onCopy?()
            return
        }
        switch event.keyCode {
        case 51, 117, 53:
            onClose?()
        default:
            super.keyDown(with: event)
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        NSMenu.popUpContextMenu(pinMenu(), with: event, for: self)
    }

    func pinMenu() -> NSMenu {
        let menu = NSMenu()
        var primaryEntries: [(String, Selector)] = item.sourceText == nil
            ? [("复制", #selector(copyAction)), ("识别并复制文字", #selector(recognizeTextAction))]
            : [("复制文字", #selector(copyAction)), ("复制为图片", #selector(copyImageAction))]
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
