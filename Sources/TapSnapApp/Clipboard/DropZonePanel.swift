import AppKit
import Combine
import QuartzCore
import SwiftUI
import TapSnapConfig
import TapSnapCore
import TapSnapImageIO
import TapSnapSystem
import TapSnapTheme
import UniformTypeIdentifiers

/// TapSnap Drop Zone 临时暂存空间面板控制器。
///
/// 支持两种形态与对应的专属出场动效：
/// - 贴边暂存架（Edge Shelf）：动效 1「液态磁吸滑出」
/// - Dropover 悬浮舱（Floating Pod）：动效 2「灵动岛水滴膨胀」+ 扇形卡片叠放 / 展开查看
/// 同时提供屏幕边缘 `NSDraggingDestination` 感应条，拖文件靠近屏幕边缘自动滑出，无需额外权限。
final class DropZonePanel: NSObject, NSWindowDelegate {
    /// 外圈阴影留白（大于 SwiftUI shadow radius + offset 与弹簧过冲，避免阴影被窗口边界硬切出灰黑矩形边）。
    static let shadowPadding: CGFloat = 32

    private let store: DropZoneStore
    private let config: ConfigStore
    private let theme: () -> Theme
    private let pinImageAt: (CGImage, CGPoint?) -> Void
    private let copyImageSilently: (CGImage) -> Void
    private let notify: (String) -> Void

    private var panel: DropZoneHostPanel?
    private var sensorWindow: DropZoneEdgeSensorWindow?
    private var keyMonitor: Any?
    private var settingsCancellable: AnyCancellable?
    private var storeCancellable: AnyCancellable?
    private let viewModel = DropZoneViewModel()
    private var isAnimatingOut = false

    init(
        store: DropZoneStore,
        config: ConfigStore,
        theme: @escaping () -> Theme,
        pinImageAt: @escaping (CGImage, CGPoint?) -> Void,
        copyImageSilently: @escaping (CGImage) -> Void,
        notify: @escaping (String) -> Void
    ) {
        self.store = store
        self.config = config
        self.theme = theme
        self.pinImageAt = pinImageAt
        self.copyImageSilently = copyImageSilently
        self.notify = notify
        super.init()
    }

    var isVisible: Bool { panel != nil && !isAnimatingOut }

    /// 启动边缘拖拽唤醒感应条监听。
    func startEdgeSensor() {
        settingsCancellable = config.$settings
            .map(\.clipboard)
            .removeDuplicates()
            .sink { [weak self] _ in
                self?.syncEdgeSensorVisibility()
                if self?.panel != nil {
                    self?.syncPanelModeAndPosition()
                }
            }
        storeCancellable = store.$items
            .sink { [weak self] items in
                self?.sensorWindow?.updateCount(items.count)
            }
        syncEdgeSensorVisibility()
    }

    func stopEdgeSensor() {
        settingsCancellable?.cancel()
        settingsCancellable = nil
        storeCancellable?.cancel()
        storeCancellable = nil
        sensorWindow?.orderOut(nil)
        sensorWindow = nil
    }

    func toggle() {
        isVisible ? closeAnimated() : show()
    }

    func show(atCursorIfFloating: Bool = false) {
        if let panel, !isAnimatingOut {
            panel.orderFrontRegardless()
            panel.makeKey()
            return
        }

        let mode = config.settings.clipboard.dropZoneMode
        let edge = config.settings.clipboard.dropZoneEdge
        let currentTheme = theme()
        viewModel.mode = mode
        viewModel.edge = edge
        viewModel.isPodExpanded = false
        viewModel.previewItem = nil

        let size = Self.preferredSize(for: mode)
        let frame = Self.targetFrame(size: size, mode: mode, edge: edge, atCursorIfFloating: atCursorIfFloating)

        let host = DropZoneHostPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        host.isOpaque = false
        host.backgroundColor = .clear
        // 阴影完全由 SwiftUI 在充足留白内绘制，关闭系统窗口阴影以避免弹簧入场动画期间 WindowServer 残留矩形灰黑边。
        host.hasShadow = false
        host.level = .floating
        host.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        host.hidesOnDeactivate = false
        host.isReleasedWhenClosed = false
        host.isMovable = mode == .floatingPod
        // 禁用系统背景拖窗，改为由 DropZoneWindowDragSurface 显式驱动，避免与卡片素材拖出互相抢占或无响应。
        host.isMovableByWindowBackground = false
        host.appearance = NSAppearance(named: currentTheme.isDark ? .darkAqua : .aqua)
        host.delegate = self
        ScreenCaptureProtection.apply(to: host)

        let container = DropZoneDropContainerView(frame: CGRect(origin: .zero, size: frame.size))
        container.onDropFiles = { [weak self] urls in
            guard let self else { return }
            let count = self.store.addFileURLs(urls)
            if count > 0 { self.notify("已暂存 \(count) 个文件") }
        }
        container.onDropImage = { [weak self] image in
            guard let self else { return }
            if self.store.addImage(image) != nil { self.notify("已暂存图片") }
        }
        container.onDropText = { [weak self] text in
            guard let self else { return }
            if self.store.addText(text) != nil { self.notify("已暂存文本") }
        }
        container.onDragHoverChanged = { [weak self] hovering in
            self?.viewModel.isDropHovering = hovering
        }

        let swiftUIView = DropZoneRootView(
            store: store,
            model: viewModel,
            theme: currentTheme,
            onSwitchMode: { [weak self] nextMode in
                self?.config.update { $0.clipboard.dropZoneMode = nextMode }
            },
            onCollapse: { [weak self] in
                self?.closeAnimated()
            },
            onStitch: { [weak self] in
                self?.performStitch()
            },
            onZip: { [weak self] in
                self?.performZip()
            },
            onCopyAll: { [weak self] in
                self?.performCopyAll()
            },
            onClear: { [weak self] in
                guard let self else { return }
                self.store.clear()
                self.viewModel.isPodExpanded = false
                self.notify("已清空暂存空间")
            },
            onPinImage: { [weak self] image, point in
                self?.pinImageAt(image, point)
                self?.copyImageSilently(image)
                self?.notify("已贴图并复制到剪贴板")
            },
            onDragCompleted: { [weak self] count in
                self?.notify("已拖出 \(count) 项素材")
            }
        )

        let hosting = NSHostingView(rootView: swiftUIView)
        hosting.frame = container.bounds
        hosting.autoresizingMask = [.width, .height]
        hosting.wantsLayer = true
        hosting.layer?.backgroundColor = NSColor.clear.cgColor
        container.addSubview(hosting)

        host.contentView = container
        panel = host
        isAnimatingOut = false
        sensorWindow?.orderOut(nil)

        host.orderFrontRegardless()
        host.makeKey()
        playEntranceAnimation(on: container, mode: mode, edge: edge)
        installKeyMonitor(for: host)
    }

    func closeAnimated() {
        guard let panel, !isAnimatingOut else { return }
        isAnimatingOut = true
        removeKeyMonitor()

        let mode = viewModel.mode
        let edge = viewModel.edge
        if let layer = panel.contentView?.layer {
            let duration: CFTimeInterval = 0.20
            CATransaction.begin()
            CATransaction.setCompletionBlock { [weak self] in
                self?.finishClose()
            }
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 1.0
            fade.toValue = 0.0
            fade.duration = duration
            fade.fillMode = .forwards
            fade.isRemovedOnCompletion = false

            if mode == .edgeShelf {
                let offsetX: CGFloat = edge == .right ? 64 : -64
                let slide = CABasicAnimation(keyPath: "transform.translation.x")
                slide.fromValue = 0
                slide.toValue = offsetX
                slide.duration = duration
                slide.timingFunction = CAMediaTimingFunction(name: .easeIn)
                slide.fillMode = .forwards
                slide.isRemovedOnCompletion = false
                layer.add(slide, forKey: "dz.exit.slide")
            } else {
                let shrink = CABasicAnimation(keyPath: "transform.scale")
                shrink.fromValue = 1.0
                shrink.toValue = 0.55
                shrink.duration = duration
                shrink.timingFunction = CAMediaTimingFunction(name: .easeIn)
                shrink.fillMode = .forwards
                shrink.isRemovedOnCompletion = false
                layer.add(shrink, forKey: "dz.exit.scale")
            }
            layer.add(fade, forKey: "dz.exit.fade")
            CATransaction.commit()
        } else {
            finishClose()
        }
    }

    @MainActor
    func refreshCaptureProtection() {
        guard let old = panel, ScreenCaptureProtection.needsRebuildForCapture(old) else { return }
        finishClose()
        show()
    }

    // MARK: - 出场动效（方案 1：液态磁吸滑出 / 方案 2：灵动岛水滴膨胀）

    private func playEntranceAnimation(on view: NSView, mode: DropZoneMode, edge: DropGalleryEdge) {
        view.wantsLayer = true
        guard let layer = view.layer else { return }
        layer.removeAllAnimations()
        let bounds = view.bounds

        // 锚点对齐：侧边架沿边缘牵引，悬浮舱从中心膨胀
        if mode == .edgeShelf {
            layer.anchorPoint = CGPoint(x: edge == .right ? 1.0 : 0.0, y: 0.5)
            layer.position = CGPoint(x: edge == .right ? bounds.maxX : bounds.minX, y: bounds.midY)

            let offsetX: CGFloat = edge == .right ? 84 : -84
            let slide = CASpringAnimation(keyPath: "transform.translation.x")
            slide.fromValue = offsetX
            slide.toValue = 0
            slide.mass = 1.0
            slide.stiffness = 260
            slide.damping = 21
            slide.initialVelocity = 2.0
            slide.duration = slide.settlingDuration

            let stretchX = CASpringAnimation(keyPath: "transform.scale.x")
            stretchX.fromValue = 0.80
            stretchX.toValue = 1.0
            stretchX.mass = 1.0
            stretchX.stiffness = 250
            stretchX.damping = 20
            stretchX.duration = stretchX.settlingDuration

            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0.0
            fade.toValue = 1.0
            fade.duration = 0.18

            layer.add(slide, forKey: "dz.enter.glide")
            layer.add(stretchX, forKey: "dz.enter.stretch")
            layer.add(fade, forKey: "dz.enter.fade")
        } else {
            layer.anchorPoint = CGPoint(x: 0.5, y: 0.5)
            layer.position = CGPoint(x: bounds.midX, y: bounds.midY)

            let bloom = CASpringAnimation(keyPath: "transform.scale")
            bloom.fromValue = 0.40
            bloom.toValue = 1.0
            bloom.mass = 1.0
            bloom.stiffness = 240
            bloom.damping = 18
            bloom.initialVelocity = 3.0
            bloom.duration = bloom.settlingDuration

            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0.0
            fade.toValue = 1.0
            fade.duration = 0.16

            layer.add(bloom, forKey: "dz.enter.bloom")
            layer.add(fade, forKey: "dz.enter.fade")
        }

        // 表面轻掠光（严格裁切在圆角卡片内部，不溢出到透明阴影留白区）
        let cardRect = bounds.insetBy(dx: Self.shadowPadding, dy: Self.shadowPadding)
        let sheenClip = CALayer()
        sheenClip.frame = cardRect
        sheenClip.cornerRadius = mode == .floatingPod ? 24 : 20
        sheenClip.cornerCurve = .continuous
        sheenClip.masksToBounds = true

        let sheen = CAGradientLayer()
        sheen.frame = CGRect(x: -cardRect.width, y: 0, width: cardRect.width * 0.75, height: cardRect.height)
        sheen.colors = [
            NSColor.clear.cgColor,
            NSColor.white.withAlphaComponent(theme().isDark ? 0.14 : 0.34).cgColor,
            NSColor.clear.cgColor
        ]
        sheen.startPoint = CGPoint(x: 0, y: 0.2)
        sheen.endPoint = CGPoint(x: 1, y: 0.8)
        sheenClip.addSublayer(sheen)
        layer.addSublayer(sheenClip)

        CATransaction.begin()
        CATransaction.setCompletionBlock { sheenClip.removeFromSuperlayer() }
        let sweep = CABasicAnimation(keyPath: "position.x")
        sweep.fromValue = -cardRect.width * 0.5
        sweep.toValue = cardRect.width * 1.5
        sweep.duration = 0.56
        sweep.timingFunction = CAMediaTimingFunction(controlPoints: 0.22, 1.0, 0.36, 1.0)
        sheen.add(sweep, forKey: "dz.sheen")
        CATransaction.commit()
    }

    // MARK: - 动作执行

    private func performStitch() {
        guard let result = store.stitchImages() else {
            notify("合并长图需要暂存区里至少有 2 张图片")
            return
        }
        copyImageSilently(result.image)
        notify("已合并长图并复制到剪贴板")
    }

    private func performZip() {
        guard store.archiveAsZip() != nil else {
            notify("打包 ZIP 失败或暂存区为空")
            return
        }
        notify("已打包为 ZIP，可直接拖走")
    }

    private func performCopyAll() {
        if store.copyAllToPasteboard() {
            notify("已复制全部 \(store.items.count) 项到剪贴板")
        }
    }

    // MARK: - 窗口管理与边缘感应条

    private func finishClose() {
        removeKeyMonitor()
        panel?.delegate = nil
        panel?.orderOut(nil)
        panel = nil
        isAnimatingOut = false
        syncEdgeSensorVisibility()
    }

    private func syncPanelModeAndPosition() {
        guard let panel, !isAnimatingOut else { return }
        let nextMode = config.settings.clipboard.dropZoneMode
        let nextEdge = config.settings.clipboard.dropZoneEdge
        let changed = viewModel.mode != nextMode || viewModel.edge != nextEdge
        viewModel.mode = nextMode
        viewModel.edge = nextEdge
        guard changed else { return }
        viewModel.isPodExpanded = false
        panel.isMovable = nextMode == .floatingPod
        panel.isMovableByWindowBackground = false
        let size = Self.preferredSize(for: nextMode)
        let frame = Self.targetFrame(size: size, mode: nextMode, edge: nextEdge, atCursorIfFloating: false)
        panel.setFrame(frame, display: true, animate: false)
        if let view = panel.contentView {
            playEntranceAnimation(on: view, mode: nextMode, edge: nextEdge)
        }
    }

    private func syncEdgeSensorVisibility() {
        let enabled = config.settings.clipboard.dropZoneAutoEdgeReveal
        guard enabled, !isVisible else {
            sensorWindow?.orderOut(nil)
            return
        }
        let edge = config.settings.clipboard.dropZoneEdge
        let screen = NSScreen.main ?? NSScreen.screens.first
        guard let visible = screen?.visibleFrame else { return }

        let width: CGFloat = 12
        let height: CGFloat = 148
        let x: CGFloat = edge == .right ? (visible.maxX - width) : visible.minX
        let y: CGFloat = visible.midY - height / 2
        let frame = CGRect(x: x, y: y, width: width, height: height)

        if let existing = sensorWindow {
            existing.updateEdge(edge, frame: frame, isDark: theme().isDark, count: store.items.count)
            existing.orderFrontRegardless()
        } else {
            let sensor = DropZoneEdgeSensorWindow(frame: frame, edge: edge, isDark: theme().isDark, count: store.items.count)
            sensor.onTriggerReveal = { [weak self] in
                self?.show()
            }
            sensorWindow = sensor
            sensor.orderFrontRegardless()
        }
    }

    private static func preferredSize(for mode: DropZoneMode) -> CGSize {
        let pad = shadowPadding * 2
        switch mode {
        case .edgeShelf:
            return CGSize(width: 272 + pad, height: 452 + pad)
        case .floatingPod:
            return CGSize(width: 278 + pad, height: 380 + pad)
        }
    }

    private static func targetFrame(size: CGSize, mode: DropZoneMode, edge: DropGalleryEdge, atCursorIfFloating: Bool) -> CGRect {
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(mouse) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        if mode == .floatingPod && atCursorIfFloating {
            let x = max(visible.minX + 16 - shadowPadding, min(mouse.x - size.width / 2, visible.maxX - size.width - 16 + shadowPadding))
            let y = max(visible.minY + 16 - shadowPadding, min(mouse.y - size.height / 2, visible.maxY - size.height - 16 + shadowPadding))
            return CGRect(origin: CGPoint(x: x, y: y), size: size)
        }
        let visibleMargin: CGFloat = mode == .edgeShelf ? 10 : 28
        let x: CGFloat = edge == .right
            ? (visible.maxX - size.width - visibleMargin + shadowPadding)
            : (visible.minX + visibleMargin - shadowPadding)
        let y: CGFloat = visible.midY - size.height / 2
        return CGRect(origin: CGPoint(x: x, y: y), size: size)
    }

    private func installKeyMonitor(for panel: NSWindow) {
        removeKeyMonitor()
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self, weak panel] event in
            guard let self, let panel, event.window === panel else { return event }
            if event.keyCode == 53 { // Esc
                if self.viewModel.previewItem != nil {
                    self.viewModel.previewItem = nil
                } else {
                    self.closeAnimated()
                }
                return nil
            }
            if event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command, event.keyCode == 13 { // ⌘W
                self.closeAnimated()
                return nil
            }
            return event
        }
    }

    private func removeKeyMonitor() {
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
    }

    deinit {
        removeKeyMonitor()
        stopEdgeSensor()
    }
}

// MARK: - 无边框可聚焦面板与边缘唤醒感应窗

private final class DropZoneHostPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

private final class DropZoneEdgeSensorWindow: NSPanel {
    var onTriggerReveal: (() -> Void)?
    private let sensorView: EdgeSensorView

    init(frame: CGRect, edge: DropGalleryEdge, isDark: Bool, count: Int) {
        sensorView = EdgeSensorView(frame: CGRect(origin: .zero, size: frame.size), edge: edge, isDark: isDark, count: count)
        super.init(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        ScreenCaptureProtection.apply(to: self)
        sensorView.onReveal = { [weak self] in self?.onTriggerReveal?() }
        contentView = sensorView
    }

    func updateEdge(_ edge: DropGalleryEdge, frame: CGRect, isDark: Bool, count: Int) {
        setFrame(frame, display: true)
        sensorView.frame = CGRect(origin: .zero, size: frame.size)
        sensorView.edge = edge
        sensorView.isDark = isDark
        sensorView.itemCount = count
        sensorView.needsDisplay = true
    }

    func updateCount(_ count: Int) {
        sensorView.itemCount = count
        sensorView.needsDisplay = true
    }
}

private final class EdgeSensorView: NSView {
    var edge: DropGalleryEdge
    var isDark: Bool
    var itemCount: Int
    var onReveal: (() -> Void)?
    private var isHovered = false
    private var trackingArea: NSTrackingArea?

    init(frame: CGRect, edge: DropGalleryEdge, isDark: Bool, count: Int) {
        self.edge = edge
        self.isDark = isDark
        self.itemCount = count
        super.init(frame: frame)
        registerForDraggedTypes([.fileURL, .png, .tiff, .string])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        trackingArea = area
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func mouseEntered(with event: NSEvent) { isHovered = true; needsDisplay = true }
    override func mouseExited(with event: NSEvent) { isHovered = false; needsDisplay = true }
    override func mouseDown(with event: NSEvent) { onReveal?() }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        onReveal?()
        return .copy
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        let barW: CGFloat = (isHovered || itemCount > 0) ? 5.5 : 3.5
        let barH: CGFloat = itemCount > 0 ? 64 : 44
        let x: CGFloat = edge == .right ? (bounds.width - barW - 1.5) : 1.5
        let rect = CGRect(x: x, y: (bounds.height - barH) / 2, width: barW, height: barH)
        let path = CGPath(roundedRect: rect, cornerWidth: barW / 2, cornerHeight: barW / 2, transform: nil)
        let color: NSColor = itemCount > 0
            ? NSColor.controlAccentColor.withAlphaComponent(isHovered ? 0.95 : 0.72)
            : (isDark ? NSColor.white.withAlphaComponent(isHovered ? 0.55 : 0.20) : NSColor.black.withAlphaComponent(isHovered ? 0.35 : 0.14))
        ctx.setFillColor(color.cgColor)
        ctx.addPath(path)
        ctx.fillPath()
    }
}

// MARK: - 容器级系统拖入接收视图

private final class DropZoneDropContainerView: NSView {
    var onDropFiles: (([URL]) -> Void)?
    var onDropImage: ((CGImage) -> Void)?
    var onDropText: ((String) -> Void)?
    var onDragHoverChanged: ((Bool) -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        registerForDraggedTypes([.fileURL, .png, .tiff, .string])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        onDragHoverChanged?(true)
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        onDragHoverChanged?(false)
    }

    override func draggingEnded(_ sender: NSDraggingInfo) {
        onDragHoverChanged?(false)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        onDragHoverChanged?(false)
        let pb = sender.draggingPasteboard
        if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL], !urls.isEmpty {
            onDropFiles?(urls)
            return true
        }
        if let data = pb.data(forType: .png), let img = try? ImageCodec.decode(data) {
            onDropImage?(img)
            return true
        }
        if let data = pb.data(forType: .tiff), let img = NSBitmapImageRep(data: data)?.cgImage {
            onDropImage?(img)
            return true
        }
        if let text = pb.string(forType: .string), !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            onDropText?(text)
            return true
        }
        return false
    }
}

// MARK: - SwiftUI 视图模型与界面

private final class DropZoneViewModel: ObservableObject {
    @Published var mode: DropZoneMode = .edgeShelf
    @Published var edge: DropGalleryEdge = .right
    @Published var isPodExpanded = false
    @Published var isDropHovering = false
    @Published var previewItem: DropZoneStore.Item?
}

private struct DropZoneRootView: View {
    @ObservedObject var store: DropZoneStore
    @ObservedObject var model: DropZoneViewModel
    let theme: Theme
    let onSwitchMode: (DropZoneMode) -> Void
    let onCollapse: () -> Void
    let onStitch: () -> Void
    let onZip: () -> Void
    let onCopyAll: () -> Void
    let onClear: () -> Void
    let onPinImage: (CGImage, CGPoint) -> Void
    let onDragCompleted: (Int) -> Void

    private var accentColor: Color {
        theme.isDark ? Color(red: 0.35, green: 0.60, blue: 1.0) : Color(red: 0.0, green: 0.44, blue: 0.89)
    }

    var body: some View {
        let cornerRadius: CGFloat = model.mode == .floatingPod ? 24 : 20
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        ZStack {
            VStack(spacing: 0) {
                headerBar
                Divider().opacity(0.45)

                if store.items.isEmpty {
                    emptyDropBody
                } else if model.mode == .floatingPod && !model.isPodExpanded {
                    podStackBody
                } else {
                    itemListBody
                }

                if !store.items.isEmpty {
                    Divider().opacity(0.45)
                    compactFooter
                }
            }
            .background(
                ZStack {
                    DropZoneVisualEffectBackground(isDark: theme.isDark, cornerRadius: cornerRadius)
                    theme.token(.popover).opacity(theme.isDark ? 0.56 : 0.68)
                    if model.mode == .floatingPod {
                        DropZoneWindowDragSurface()
                    }
                }
            )
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    model.isDropHovering ? accentColor : theme.token(.border).opacity(0.85),
                    lineWidth: model.isDropHovering ? 2 : 1
                )
            }
            .shadow(color: Color.black.opacity(theme.isDark ? 0.36 : 0.14), radius: 14, x: 0, y: 6)
            .padding(DropZonePanel.shadowPadding)

            if let preview = model.previewItem {
                quickLookOverlay(for: preview)
            }
        }
        .foregroundStyle(theme.token(.foreground))
    }

    private var headerBar: some View {
        HStack(spacing: 6) {
            Text(model.mode == .floatingPod ? "Dropover 悬浮舱" : "Drop Zone 暂存架")
                .font(.system(size: 13, weight: .semibold))
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)

            Text("\(store.items.count)")
                .font(.system(size: 11, weight: .semibold).monospacedDigit())
                .foregroundStyle(accentColor)
                .padding(.horizontal, 7)
                .padding(.vertical, 1.5)
                .background(accentColor.opacity(0.14), in: .capsule)

            Spacer(minLength: 4)

            if model.mode == .floatingPod && !store.items.isEmpty {
                Button {
                    withAnimation(.spring(response: 0.30, dampingFraction: 0.82)) {
                        model.isPodExpanded.toggle()
                    }
                } label: {
                    Image(systemName: model.isPodExpanded ? "square.stack.3d.up" : "list.bullet")
                        .font(.system(size: 11.5, weight: .medium))
                        .frame(width: 24, height: 24)
                        .background(theme.token(.secondary), in: .circle)
                }
                .buttonStyle(.plain)
                .help(model.isPodExpanded ? "收起为扇形叠放" : "展开查看逐项列表")
            }

            Button {
                let next: DropZoneMode = model.mode == .edgeShelf ? .floatingPod : .edgeShelf
                onSwitchMode(next)
            } label: {
                Image(systemName: model.mode == .edgeShelf ? "rectangle.center.inset.filled" : "sidebar.right")
                    .font(.system(size: 11.5, weight: .medium))
                    .frame(width: 24, height: 24)
                    .background(theme.token(.secondary), in: .circle)
            }
            .buttonStyle(.plain)
            .help(model.mode == .edgeShelf ? "切换为 Dropover 悬浮舱" : "切换为贴边暂存架")

            Button(action: onCollapse) {
                Image(systemName: model.edge == .right ? "chevron.right" : "chevron.left")
                    .font(.system(size: 11.5, weight: .semibold))
                    .frame(width: 24, height: 24)
                    .background(theme.token(.secondary), in: .circle)
            }
            .buttonStyle(.plain)
            .help("贴边收起 (Esc)")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 11)
        .background {
            if model.mode == .floatingPod {
                DropZoneWindowDragSurface()
            }
        }
    }

    private var emptyDropBody: some View {
        VStack(spacing: 10) {
            Image(systemName: "arrow.down.doc")
                .font(.system(size: 24, weight: .light))
                .foregroundStyle(model.isDropHovering ? accentColor : theme.token(.mutedForeground))
            Text(model.isDropHovering ? "松手即可放入暂存" : "拖文件、图片或文字到这里")
                .font(.system(size: 12.5, weight: .semibold))
            Text("本地文件仅存路径引用，不占磁盘空间")
                .font(.system(size: 11))
                .foregroundStyle(theme.token(.mutedForeground))
                .multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(16)
        .background(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(
                    model.isDropHovering ? accentColor : theme.token(.border),
                    style: StrokeStyle(lineWidth: 1.2, dash: [5, 4])
                )
                .background(
                    (model.isDropHovering ? accentColor.opacity(0.08) : theme.token(.secondary).opacity(0.35)),
                    in: RoundedRectangle(cornerRadius: 14, style: .continuous)
                )
        )
        .padding(12)
    }

    private var podStackBody: some View {
        let topThree = Array(store.items.prefix(3))
        return VStack(spacing: 14) {
            ZStack {
                ForEach(Array(topThree.enumerated().reversed()), id: \.element.id) { idx, item in
                    let angle: Double = idx == 0 ? 0 : (idx == 1 ? 8 : -9)
                    let dx: CGFloat = idx == 0 ? 0 : (idx == 1 ? 10 : -10)
                    let dy: CGFloat = idx == 0 ? 0 : CGFloat(idx) * 3
                    Image(nsImage: store.thumbnail(for: item, maxPixel: 240))
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(width: 136, height: 92)
                        .background(theme.token(.card))
                        .clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                        .overlay {
                            RoundedRectangle(cornerRadius: 13, style: .continuous)
                                .strokeBorder(Color.white.opacity(theme.isDark ? 0.22 : 0.85), lineWidth: 2)
                        }
                        .shadow(color: Color.black.opacity(0.22), radius: 10, x: 0, y: 5)
                        .rotationEffect(.degrees(angle))
                        .offset(x: dx, y: dy)
                }
            }
            .frame(width: 176, height: 118)
            .contentShape(Rectangle())
            .overlay {
                DropZoneNativeDragArea(
                    itemsProvider: { store.items },
                    store: store,
                    onClick: {
                        withAnimation(.spring(response: 0.30, dampingFraction: 0.82)) {
                            model.isPodExpanded = true
                        }
                    },
                    onDragCompleted: onDragCompleted,
                    onFallbackPin: onPinImage
                )
            }

            Button {
                withAnimation(.spring(response: 0.30, dampingFraction: 0.82)) {
                    model.isPodExpanded = true
                }
            } label: {
                HStack(spacing: 5) {
                    Text("展开查看全部 \(store.items.count) 项")
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                }
                .font(.system(size: 11.5, weight: .medium))
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .background(theme.token(.secondary), in: .capsule)
            }
            .buttonStyle(.plain)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(14)
    }

    private var itemListBody: some View {
        ScrollView {
            LazyVStack(spacing: 8) {
                if model.mode == .floatingPod {
                    HStack {
                        Text("点击预览 · 按住单项可直接拖出")
                            .font(.system(size: 10.5))
                            .foregroundStyle(theme.token(.mutedForeground))
                        Spacer()
                        Button("收起叠放") {
                            withAnimation(.spring(response: 0.28, dampingFraction: 0.82)) {
                                model.isPodExpanded = false
                            }
                        }
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(accentColor)
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 2)
                }

                ForEach(store.items) { item in
                    DropZoneItemRow(
                        item: item,
                        thumbnail: store.thumbnail(for: item, maxPixel: 160),
                        store: store,
                        theme: theme,
                        onPreview: { model.previewItem = item },
                        onRemove: { store.remove(item.id) },
                        onDragCompleted: onDragCompleted,
                        onFallbackPin: onPinImage
                    )
                }
            }
            .padding(11)
        }
    }

    private var compactFooter: some View {
        HStack(spacing: 8) {
            ZStack {
                HStack(spacing: 5) {
                    Image(systemName: "arrow.up.right")
                        .font(.system(size: 11, weight: .bold))
                    Text("整叠拖出 (\(store.items.count))")
                        .font(.system(size: 12, weight: .semibold))
                }
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .frame(height: 32)
                .background(accentColor, in: .capsule)

                DropZoneNativeDragArea(
                    itemsProvider: { store.items },
                    store: store,
                    onClick: onCopyAll,
                    onDragCompleted: onDragCompleted,
                    onFallbackPin: onPinImage
                )
            }
            .frame(height: 32)

            Menu {
                Button("合并为长图", action: onStitch)
                Button("打包成 ZIP", action: onZip)
                Divider()
                Button("复制全部文件", action: onCopyAll)
            } label: {
                Image(systemName: "sparkles")
                    .font(.system(size: 12, weight: .medium))
                    .frame(width: 32, height: 32)
                    .background(theme.token(.card), in: .circle)
                    .overlay { Circle().strokeBorder(theme.token(.border), lineWidth: 1) }
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .frame(width: 32, height: 32)
            .help("快捷处理（合并长图 / 打包 ZIP / 复制全部）")

            Button(action: onClear) {
                Image(systemName: "trash")
                    .font(.system(size: 12, weight: .medium))
                    .frame(width: 32, height: 32)
                    .background(theme.token(.card), in: .circle)
                    .overlay { Circle().strokeBorder(theme.token(.border), lineWidth: 1) }
            }
            .buttonStyle(.plain)
            .help("清空暂存空间")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }

    private func quickLookOverlay(for item: DropZoneStore.Item) -> some View {
        ZStack {
            Color.black.opacity(0.35)
                .clipShape(RoundedRectangle(cornerRadius: model.mode == .floatingPod ? 24 : 20, style: .continuous))
                .padding(DropZonePanel.shadowPadding)
                .onTapGesture { model.previewItem = nil }

            VStack(spacing: 10) {
                HStack {
                    Text(item.title)
                        .font(.system(size: 12.5, weight: .semibold))
                        .lineLimit(1)
                    Spacer()
                    Button("关闭") { model.previewItem = nil }
                        .font(.system(size: 11.5))
                        .buttonStyle(.plain)
                }

                switch item.payload {
                case .text(let text):
                    ScrollView {
                        Text(text)
                            .font(.system(size: 12))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                    }
                    .frame(maxHeight: 200)
                    .padding(10)
                    .background(theme.token(.secondary), in: RoundedRectangle(cornerRadius: 10))
                case .image, .file:
                    Image(nsImage: store.thumbnail(for: item, maxPixel: 520))
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(maxHeight: 210)
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                }

                HStack {
                    Text(item.subtitle)
                        .font(.system(size: 11))
                        .foregroundStyle(theme.token(.mutedForeground))
                        .lineLimit(1)
                    Spacer()
                    if case .file(let url) = item.payload {
                        Button("在访达中显示") {
                            NSWorkspace.shared.activateFileViewerSelecting([url])
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .buttonStyle(.bordered)
                    } else if let img = store.cgImage(for: item) {
                        Button("贴到桌面") {
                            model.previewItem = nil
                            onPinImage(img, NSEvent.mouseLocation)
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .buttonStyle(.borderedProminent)
                    }
                }
            }
            .padding(14)
            .background(theme.token(.popover), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(theme.token(.border), lineWidth: 1)
            }
            .padding(DropZonePanel.shadowPadding + 12)
        }
    }
}

private struct DropZoneItemRow: View {
    let item: DropZoneStore.Item
    let thumbnail: NSImage
    let store: DropZoneStore
    let theme: Theme
    let onPreview: () -> Void
    let onRemove: () -> Void
    let onDragCompleted: (Int) -> Void
    let onFallbackPin: (CGImage, CGPoint) -> Void

    @State private var isHovered = false

    var body: some View {
        ZStack(alignment: .topTrailing) {
            HStack(spacing: 10) {
                Image(nsImage: thumbnail)
                    .resizable()
                    .aspectRatio(contentMode: item.isImage ? .fill : .fit)
                    .frame(width: 48, height: 36)
                    .background(theme.token(.secondary).opacity(0.6))
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title)
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                    Text(item.subtitle)
                        .font(.system(size: 10.5))
                        .foregroundStyle(theme.token(.mutedForeground))
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(8)
            .background(theme.token(.card), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(theme.token(.border).opacity(isHovered ? 0.95 : 0.6), lineWidth: 1)
            }
            .overlay {
                DropZoneNativeDragArea(
                    itemsProvider: { [item] },
                    store: store,
                    onClick: onPreview,
                    onDragCompleted: onDragCompleted,
                    onFallbackPin: onFallbackPin
                )
            }

            if isHovered {
                Button(action: onRemove) {
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundStyle(.white)
                        .frame(width: 18, height: 18)
                        .background(Color.black.opacity(0.75), in: .circle)
                }
                .buttonStyle(.plain)
                .offset(x: 4, y: -4)
            }
        }
        .onHover { isHovered = $0 }
    }
}

// MARK: - 原生系统级 NSDraggingSource 桥接（支持单拖 + 整叠多文件一次拖给微信/Finder/浏览器）

private struct DropZoneNativeDragArea: NSViewRepresentable {
    let itemsProvider: () -> [DropZoneStore.Item]
    let store: DropZoneStore
    let onClick: () -> Void
    let onDragCompleted: (Int) -> Void
    let onFallbackPin: (CGImage, CGPoint) -> Void

    func makeNSView(context: Context) -> DragSourceOverlayView {
        let view = DragSourceOverlayView()
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ nsView: DragSourceOverlayView, context: Context) {
        nsView.itemsProvider = itemsProvider
        nsView.store = store
        nsView.onClick = onClick
        nsView.onDragCompleted = onDragCompleted
        nsView.onFallbackPin = onFallbackPin
    }
}

private final class DragSourceOverlayView: NSView, NSDraggingSource {
    var itemsProvider: (() -> [DropZoneStore.Item])?
    weak var store: DropZoneStore?
    var onClick: (() -> Void)?
    var onDragCompleted: ((Int) -> Void)?
    var onFallbackPin: ((CGImage, CGPoint) -> Void)?

    private var downPoint: CGPoint = .zero
    private var didDrag = false
    private var draggingItems: [DropZoneStore.Item] = []

    /// 显式禁止触发系统背景拖窗，并允许非激活状态首次点击直接启动文件拖出。
    override var mouseDownCanMoveWindow: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func resetCursorRects() {
        super.resetCursorRects()
        addCursorRect(bounds, cursor: .openHand)
    }

    override func mouseDown(with event: NSEvent) {
        downPoint = convert(event.locationInWindow, from: nil)
        didDrag = false
    }

    override func mouseDragged(with event: NSEvent) {
        guard !didDrag else { return }
        let p = convert(event.locationInWindow, from: nil)
        guard hypot(p.x - downPoint.x, p.y - downPoint.y) > 4 else { return }
        guard let store, let targets = itemsProvider?(), !targets.isEmpty else { return }
        let urls = store.prepareDragURLs(for: targets)
        guard !urls.isEmpty else { return }

        didDrag = true
        draggingItems = targets

        var dragItems: [NSDraggingItem] = []
        for (idx, url) in urls.enumerated() {
            let dragItem = NSDraggingItem(pasteboardWriter: url as NSURL)
            let preview: NSImage
            if idx < targets.count {
                preview = store.thumbnail(for: targets[idx], maxPixel: 140)
            } else {
                preview = NSWorkspace.shared.icon(forFile: url.path)
            }
            let size = NSSize(width: 72, height: 54)
            let offset = CGFloat(min(idx, 2)) * 5
            dragItem.setDraggingFrame(NSRect(x: p.x - size.width / 2 + offset, y: p.y - size.height / 2 - offset, width: size.width, height: size.height), contents: preview)
            dragItems.append(dragItem)
        }
        beginDraggingSession(with: dragItems, event: event, source: self)
    }

    override func mouseUp(with event: NSEvent) {
        if !didDrag {
            onClick?()
        }
        didDrag = false
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        .copy
    }

    func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        let items = draggingItems
        draggingItems = []
        didDrag = false
        if !operation.isEmpty {
            onDragCompleted?(items.count)
        } else if items.count == 1, let only = items.first,
                  !(window?.frame.insetBy(dx: DropZonePanel.shadowPadding, dy: DropZonePanel.shadowPadding).contains(screenPoint) ?? false),
                  let image = store?.cgImage(for: only) {
            onFallbackPin?(image, screenPoint)
        }
    }
}

/// AppKit 直接驱动的悬浮舱拖窗背景面：
/// 在 `.nonactivatingPanel` 无边框浮窗上首次按下即可 1:1 丝滑拖动，且不与上层按钮或卡片拖出冲突。
private struct DropZoneWindowDragSurface: NSViewRepresentable {
    func makeNSView(context: Context) -> DragMoveView {
        DragMoveView()
    }

    func updateNSView(_ nsView: DragMoveView, context: Context) {}

    final class DragMoveView: NSView {
        private var isDraggingWindow = false
        private var didMove = false
        private var dragStartMouse: CGPoint = .zero
        private var windowStartOrigin: CGPoint = .zero

        override var mouseDownCanMoveWindow: Bool { false }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

        override func mouseDown(with event: NSEvent) {
            guard let window, window.isMovable else { return }
            isDraggingWindow = true
            didMove = false
            dragStartMouse = NSEvent.mouseLocation
            windowStartOrigin = window.frame.origin
        }

        override func mouseDragged(with event: NSEvent) {
            guard isDraggingWindow, let window else { return }
            let now = NSEvent.mouseLocation
            let dx = now.x - dragStartMouse.x
            let dy = now.y - dragStartMouse.y
            if !didMove, hypot(dx, dy) > 1 {
                didMove = true
                NSCursor.closedHand.set()
            }
            window.setFrameOrigin(CGPoint(x: windowStartOrigin.x + dx, y: windowStartOrigin.y + dy))
        }

        override func mouseUp(with event: NSEvent) {
            guard isDraggingWindow else { return }
            isDraggingWindow = false
            if didMove {
                NSCursor.arrow.set()
            }
            didMove = false
        }
    }
}

/// 带真实圆角 `maskImage` 遮罩的 AppKit 毛玻璃背景，彻底消除无边框浮窗上 `CABackdropLayer` 溢出的方正灰暗角。
private struct DropZoneVisualEffectBackground: NSViewRepresentable {
    let isDark: Bool
    let cornerRadius: CGFloat

    func makeNSView(context: Context) -> RoundedVisualEffectView {
        let view = RoundedVisualEffectView()
        view.blendingMode = .behindWindow
        view.state = .active
        view.wantsLayer = true
        view.layer?.cornerCurve = .continuous
        view.layer?.masksToBounds = true
        apply(to: view)
        return view
    }

    func updateNSView(_ nsView: RoundedVisualEffectView, context: Context) {
        apply(to: nsView)
    }

    private func apply(to view: RoundedVisualEffectView) {
        view.material = isDark ? .hudWindow : .popover
        view.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        view.updateCornerRadius(cornerRadius)
    }

    final class RoundedVisualEffectView: NSVisualEffectView {
        private var currentRadius: CGFloat = -1

        func updateCornerRadius(_ radius: CGFloat) {
            guard abs(currentRadius - radius) > 0.25 else { return }
            currentRadius = radius
            layer?.cornerRadius = radius
            layer?.cornerCurve = .continuous
            maskImage = Self.roundedMaskImage(cornerRadius: radius)
        }

        private static func roundedMaskImage(cornerRadius: CGFloat) -> NSImage {
            let r = max(1, ceil(cornerRadius))
            let side = r * 2 + 2
            let image = NSImage(size: NSSize(width: side, height: side), flipped: false) { rect in
                NSColor.black.setFill()
                NSBezierPath(roundedRect: rect, xRadius: r, yRadius: r).fill()
                return true
            }
            image.capInsets = NSEdgeInsets(top: r, left: r, bottom: r, right: r)
            image.resizingMode = .stretch
            return image
        }
    }
}
