import AppKit
import Combine
import TapSnapConfig
import TapSnapCore
import TapSnapImageIO
import TapSnapSystem
import TapSnapTheme

/// 侧边垂落图片画廊面板（支持 5 种拟真挂绳/胶片样式、垂直下落微晃动效、悬停操作与拖出即贴图）。
final class DropGalleryPanel: NSObject {
    private let history: ClipboardHistory
    private let config: ConfigStore
    private let theme: () -> Theme
    private let editImage: (CGImage) -> Void
    private let pinImageAt: (CGImage, CGPoint?) -> Void
    private let recognizeImage: (CGImage) -> Void
    private let addToDropZone: (CGImage) -> Void
    private let openHistory: () -> Void
    private let startCapture: () -> Void
    private let notify: (String) -> Void

    private var window: GalleryHostPanel?
    private var canvasView: DropGalleryCanvasView?
    private var historyObservation: AnyCancellable?
    private var settingsObservation: AnyCancellable?
    private var localKeyMonitor: Any?
    private var globalClickMonitor: Any?

    init(
        history: ClipboardHistory,
        config: ConfigStore,
        theme: @escaping () -> Theme,
        editImage: @escaping (CGImage) -> Void,
        pinImageAt: @escaping (CGImage, CGPoint?) -> Void,
        recognizeImage: @escaping (CGImage) -> Void,
        addToDropZone: @escaping (CGImage) -> Void = { _ in },
        openHistory: @escaping () -> Void,
        startCapture: @escaping () -> Void,
        notify: @escaping (String) -> Void
    ) {
        self.history = history
        self.config = config
        self.theme = theme
        self.editImage = editImage
        self.pinImageAt = pinImageAt
        self.recognizeImage = recognizeImage
        self.addToDropZone = addToDropZone
        self.openHistory = openHistory
        self.startCapture = startCapture
        self.notify = notify
        super.init()
    }

    var isVisible: Bool { window != nil }

    /// 开启演示模式时重建已打开的垂落画廊窗口，绕过 macOS 对 `.none` 的单向锁定。
    @MainActor
    func refreshCaptureProtection() {
        guard let old = window, ScreenCaptureProtection.needsRebuildForCapture(old) else { return }
        tearDownWindow()
        show()
    }

    func toggle() {
        if let canvasView, window != nil {
            if canvasView.isRetracting {
                canvasView.expand()
            } else {
                retractAndClose()
            }
        } else {
            show()
        }
    }

    func show() {
        if let canvasView, window != nil {
            canvasView.expand()
            window?.orderFrontRegardless()
            return
        }

        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(mouse) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let edge = config.settings.clipboard.galleryEdge
        let style = config.settings.clipboard.galleryStyle
        let maxItems = config.settings.clipboard.galleryMaxItems
        let currentTheme = theme()

        let panelWidth: CGFloat = 296
        let panelHeight = Self.panelHeight(forMaxItems: maxItems, style: style, visibleHeight: visible.height)
        let originX: CGFloat = edge == .right ? (visible.maxX - panelWidth) : visible.minX
        let originY: CGFloat = visible.maxY - panelHeight
        let frame = CGRect(x: originX, y: originY, width: panelWidth, height: panelHeight)

        let panel = GalleryHostPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = false
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        ScreenCaptureProtection.apply(to: panel)

        let view = DropGalleryCanvasView(
            frame: CGRect(origin: .zero, size: frame.size),
            style: style,
            edge: edge,
            maxItems: maxItems,
            isDark: currentTheme.isDark,
            entries: history.recentImageEntries
        )
        view.exportDragImage = history.exportDragImage
        view.onCopy = { [weak self] entry in
            self?.history.activate(entry)
            self?.notify("已复制到剪贴板")
            self?.retractAndClose()
        }
        view.onAddToDropZone = { [weak self] image in
            self?.addToDropZone(image)
        }
        view.onPin = { [weak self] image, screenPoint in
            self?.pinImageAt(image, screenPoint)
            if screenPoint == nil {
                self?.notify("已贴到桌面")
                self?.retractAndClose()
            } else {
                self?.window?.orderFrontRegardless()
            }
        }
        view.onToggleEntryPin = { [weak self] entry in
            guard let self else { return }
            let willPin = !entry.isPinned
            self.history.togglePin(entry.id)
            self.notify(willPin ? "已钉住此图（清空时保留）" : "已取消钉住")
        }
        view.onDelete = { [weak self] id in
            guard let self, let entry = self.history.entries.first(where: { $0.id == id && $0.isImage }) else { return }
            if entry.isPinned {
                let alert = NSAlert()
                alert.messageText = "删除这张已钉住的图片？"
                alert.informativeText = "图片将从画廊和剪贴板历史中移除，已贴到桌面的副本会保留。"
                alert.addButton(withTitle: "取消")
                alert.addButton(withTitle: "删除").hasDestructiveAction = true
                guard alert.runModal() == .alertSecondButtonReturn else { return }
            }
            self.history.remove(id)
        }
        view.onClearUnpinned = { [weak self] in
            guard let self else { return }
            let removed = self.history.clearUnpinnedImages()
            let kept = self.history.recentImageEntries.filter(\.isPinned).count
            if removed == 0 && kept > 0 {
                self.notify("全部 \(kept) 张图片均已钉住，未清空")
            } else if kept > 0 {
                self.notify("已清空 \(removed) 张未钉住图片，保留 \(kept) 张已钉住图片")
            } else if removed > 0 {
                self.notify("已清空 \(removed) 张图片")
            }
        }
        view.onEdit = { [weak self] image in
            self?.retractAndClose()
            self?.editImage(image)
        }
        view.onRecognize = { [weak self] image in
            self?.retractAndClose()
            self?.recognizeImage(image)
        }
        view.onRetractRequest = { [weak self] in
            self?.retractAndClose()
        }
        view.onRetractCompleted = { [weak self] in
            self?.tearDownWindow()
        }
        view.onSelectStyle = { [weak self] nextStyle in
            self?.config.update { $0.clipboard.galleryStyle = nextStyle }
        }
        view.onPreviewMaxItems = { [weak self] count in
            self?.resizeWindow(forMaxItems: count)
        }
        view.onCommitMaxItems = { [weak self] count in
            guard let self else { return }
            let clamped = min(12, max(3, count))
            self.config.update { $0.clipboard.galleryMaxItems = clamped }
            self.resizeWindow(forMaxItems: clamped)
            self.notify("画廊已设为最多展示 \(clamped) 张")
        }
        view.onToggleEdge = { [weak self] in
            guard let self else { return }
            let next: DropGalleryEdge = self.config.settings.clipboard.galleryEdge == .right ? .left : .right
            self.config.update { $0.clipboard.galleryEdge = next }
            self.repositionWindow(for: next)
        }
        view.onOpenHistory = { [weak self] in
            self?.retractAndClose()
            self?.openHistory()
        }
        view.onStartCapture = { [weak self] in
            self?.retractAndClose()
            self?.startCapture()
        }

        panel.contentView = view
        panel.orderFrontRegardless()
        panel.makeKey()

        window = panel
        canvasView = view
        view.expand()

        historyObservation = history.$entries
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.canvasView?.updateEntries(self.history.recentImageEntries)
            }

        settingsObservation = config.$settings
            .map(\.clipboard)
            .removeDuplicates()
            .receive(on: RunLoop.main)
            .sink { [weak self] clipboard in
                guard let self else { return }
                self.canvasView?.updateStyle(clipboard.galleryStyle, edge: clipboard.galleryEdge, maxItems: clipboard.galleryMaxItems)
                self.resizeWindow(forMaxItems: clipboard.galleryMaxItems, edge: clipboard.galleryEdge, style: clipboard.galleryStyle)
            }

        installMonitors(for: panel)
    }

    func retractAndClose() {
        canvasView?.retract()
    }

    static func panelHeight(forMaxItems maxItems: Int, style: DropGalleryStyle, visibleHeight: CGFloat) -> CGFloat {
        let clamped = min(12, max(3, maxItems))
        let isFilm = style == .cinemaFilm || style == .daylightFilm
        let idealSpacing: CGFloat = isFilm ? 114 : 112
        let desired = 28 + CGFloat(clamped) * idealSpacing + 18 + 90
        return min(max(300, visibleHeight - 12), max(300, desired))
    }

    private func resizeWindow(forMaxItems maxItems: Int, edge: DropGalleryEdge? = nil, style: DropGalleryStyle? = nil) {
        guard let panel = window else { return }
        let screen = panel.screen ?? NSScreen.main
        let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let targetEdge = edge ?? config.settings.clipboard.galleryEdge
        let targetStyle = style ?? config.settings.clipboard.galleryStyle
        let newHeight = Self.panelHeight(forMaxItems: maxItems, style: targetStyle, visibleHeight: visible.height)
        var frame = panel.frame
        frame.size.height = newHeight
        frame.origin.x = targetEdge == .right ? (visible.maxX - frame.width) : visible.minX
        frame.origin.y = visible.maxY - newHeight
        panel.setFrame(frame, display: true)
        canvasView?.frame = CGRect(origin: .zero, size: frame.size)
        canvasView?.needsDisplay = true
    }

    private func repositionWindow(for edge: DropGalleryEdge) {
        resizeWindow(forMaxItems: config.settings.clipboard.galleryMaxItems, edge: edge)
    }

    private func installMonitors(for panel: NSWindow) {
        removeMonitors()
        localKeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self, weak panel] event in
            guard event.keyCode == 53, let self, let panel else { return event }
            if let view = self.canvasView, view.hasImageDrag {
                view.cancelImageDrag()
                // 系统会话由 AppKit 接收 Esc 终止，不能截断该按键。
                return view.isNativeDrag ? event : nil
            }
            guard event.window === panel else { return event }
            self.retractAndClose()
            return nil
        }
        globalClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            guard let self, let view = self.canvasView else { return }
            if !view.galleryScreenFrame.contains(NSEvent.mouseLocation) {
                self.retractAndClose()
            }
        }
    }

    private func removeMonitors() {
        if let localKeyMonitor { NSEvent.removeMonitor(localKeyMonitor); self.localKeyMonitor = nil }
        if let globalClickMonitor { NSEvent.removeMonitor(globalClickMonitor); self.globalClickMonitor = nil }
    }

    private func tearDownWindow() {
        removeMonitors()
        historyObservation?.cancel()
        historyObservation = nil
        settingsObservation?.cancel()
        settingsObservation = nil
        canvasView?.cancelImageDrag()
        canvasView?.removeDesktopTargets()
        canvasView?.stopAnimationLoop()
        canvasView = nil
        window?.orderOut(nil)
        window = nil
    }

    deinit {
        tearDownWindow()
    }
}

private final class GalleryHostPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

struct GalleryDragPayload {
    let fileURL: URL?

    init(pressed: NSEvent.ModifierFlags, dragged: NSEvent.ModifierFlags, export: () -> URL?) {
        let forcePin = !pressed.union(dragged).intersection([.command, .option]).isEmpty
        fileURL = forcePin ? nil : export()
    }

    func writer() -> NSPasteboardWriting {
        if let fileURL { return fileURL as NSURL }
        // 私有占位符只借用系统的跨屏跟手预览，不向外提供图像或文件。
        let marker = NSPasteboardItem()
        marker.setString("pin", forType: NSPasteboard.PasteboardType("com.tapsnap.gallery.pin"))
        return marker
    }

    func mask(for context: NSDraggingContext) -> NSDragOperation {
        if fileURL == nil { return context == .withinApplication ? .private : [] }
        return context == .withinApplication ? [.copy, .private] : .copy
    }
}

enum GalleryDragResult: Equatable {
    case cancel, copy, pin

    init(operation: NSDragOperation, at point: CGPoint, gallery: CGRect, cancelled: Bool) {
        if cancelled || gallery.contains(point) {
            self = .cancel
        } else {
            self = operation.isEmpty || operation == .private ? .pin : .copy
        }
    }
}

/// 只在拖动期间覆盖 Finder 桌面。等文件复制回调后才判断桌面，文件已经落盘。
final class GalleryDesktopDropView: NSView {
    private weak var source: NSView?

    static func makePanel(frame: CGRect, source: NSView) -> NSPanel {
        let panel = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel],
                            backing: .buffered, defer: false)
        panel.level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.desktopIconWindow)) + 1)
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.isOpaque = false
        // 保留一个 alpha 色阶，避免完全透明的区域被系统当作穿透区域。
        panel.backgroundColor = NSColor.black.withAlphaComponent(1 / 255)
        panel.hasShadow = false
        panel.animationBehavior = .none
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        let target = GalleryDesktopDropView(frame: CGRect(origin: .zero, size: frame.size))
        target.source = source
        target.registerForDraggedTypes([.fileURL])
        panel.contentView = target
        panel.setFrame(frame, display: false)
        return panel
    }

    func operation(for sender: Any?) -> NSDragOperation {
        guard let source, (sender as? NSView) === source else { return [] }
        return .private
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        operation(for: sender.draggingSource)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        operation(for: sender.draggingSource) == .private
    }
}

// MARK: - 拟真挂绳 & 垂落动效画布视图

private final class DropGalleryCanvasView: NSView, NSDraggingSource {
    struct ActionHit {
        enum Kind { case copy, pin, edit, ocr, delete }
        let kind: Kind
        let entry: ClipboardHistory.Entry
        let rect: CGRect
    }

    struct SlotGeometry {
        let index: Int
        let entry: ClipboardHistory.Entry
        let cardRect: CGRect
        let nailRect: CGRect
        let center: CGPoint
        let rotationDeg: CGFloat
        let scale: CGFloat
        let actionHits: [ActionHit]
    }

    var onCopy: ((ClipboardHistory.Entry) -> Void)?
    var exportDragImage: ((ClipboardHistory.Entry, URL) throws -> Void)?
    var onAddToDropZone: ((CGImage) -> Void)?
    var onPin: ((CGImage, CGPoint?) -> Void)?
    var onToggleEntryPin: ((ClipboardHistory.Entry) -> Void)?
    var onDelete: ((UUID) -> Void)?
    var onClearUnpinned: (() -> Void)?
    var onEdit: ((CGImage) -> Void)?
    var onRecognize: ((CGImage) -> Void)?
    var onRetractRequest: (() -> Void)?
    var onRetractCompleted: (() -> Void)?
    var onSelectStyle: ((DropGalleryStyle) -> Void)?
    var onPreviewMaxItems: ((Int) -> Void)?
    var onCommitMaxItems: ((Int) -> Void)?
    var onToggleEdge: (() -> Void)?
    var onOpenHistory: (() -> Void)?
    var onStartCapture: (() -> Void)?

    private var style: DropGalleryStyle
    private var edge: DropGalleryEdge
    private var maxItems: Int
    private let isDark: Bool
    private var entries: [ClipboardHistory.Entry]
    private var scrollOffset: Int = 0
    private var visibleCapacity: Int = 6
    private var lastCardSpacing: CGFloat = 112

    // 垂直下落临界阻尼弹簧 + 卡片轻柔微晃动效（绝不剧烈抖动）
    private var dropProgress: CGFloat = 0
    private var dropVelocity: CGFloat = 0
    private var targetDrop: CGFloat = 0
    private(set) var isRetracting = false

    private var cardWobbleAngles: [CGFloat] = Array(repeating: 0, count: 16)
    private var cardWobbleVels: [CGFloat] = Array(repeating: 0, count: 16)
    private var hoverProgress: [CGFloat] = Array(repeating: 0, count: 16)
    private var hoveredSlotIndex: Int?
    private var hoveredAction: ActionHit.Kind?
    private var hoveredNailSlotIndex: Int?
    private var hoveredHandle = false
    private var hoveredStylePill = false
    private var hoveredCountPill = false
    private var hoveredEdgePill = false
    private var hoveredClearPill = false
    private var hoveredEmptyButton = false
    private var pendingDeleteID: UUID?
    private var justDeleted = false
    private var footerZone: CGRect = .zero
    private var footerHovered = false
    private var footerProgress: CGFloat = 0

    private var confirmClearUnpinned = false
    private var confirmClearTimer: Timer?

    private var slots: [SlotGeometry] = []
    private let thumbnails = NSCache<NSUUID, CGImage>()
    private var handleRect: CGRect = .zero
    private var stylePillRect: CGRect = .zero
    private var countPillRect: CGRect = .zero
    private var edgePillRect: CGRect = .zero
    private var clearPillRect: CGRect = .zero
    private var emptyButtonRect: CGRect = .zero

    // 底部拉手拖拽调节展示数量状态
    private var isHandlePressed = false
    private var isDraggingHandle = false
    private var handleDragStartScreenY: CGFloat = 0
    private var handleDragStartItems: Int = 6

    // 拖出复制 / 贴图状态
    private var dragEntry: ClipboardHistory.Entry?
    private var dragStartPoint: CGPoint = .zero
    private var dragStartModifiers: NSEvent.ModifierFlags = []
    var hasImageDrag: Bool { dragEntry != nil }
    var isNativeDrag: Bool { dragPayload != nil }
    private var desktopTargets: [NSPanel] = []
    private var dragPayload: GalleryDragPayload?

    private var timer: Timer?
    private var lastTick: CFTimeInterval = CACurrentMediaTime()
    private var trackingArea: NSTrackingArea?

    // 略带自然歪斜的悬挂基准角（度）与轻微水平错落（pt）
    private static let organicTilts: [CGFloat] = [-2.5, 2.0, -1.7, 2.3, -1.6, 1.9]
    private static let organicOffsetsX: [CGFloat] = [-3.0, 3.5, -2.5, 2.8, -2.0, 2.4]
    private static let countPresets: [Int] = [4, 6, 8, 10, 12]

    override var isFlipped: Bool { true }

    init(frame: CGRect, style: DropGalleryStyle, edge: DropGalleryEdge, maxItems: Int, isDark: Bool, entries: [ClipboardHistory.Entry]) {
        self.style = style
        self.edge = edge
        self.maxItems = min(12, max(3, maxItems))
        self.isDark = isDark
        self.entries = entries
        super.init(frame: frame)
        thumbnails.countLimit = 16
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor
        recalculateCapacity()
        startAnimationLoop()
    }

    required init?(coder: NSCoder) { fatalError() }

    func updateEntries(_ newEntries: [ClipboardHistory.Entry]) {
        pendingDeleteID = nil
        entries = newEntries
        let maxOffset = max(0, entries.count - visibleCapacity)
        scrollOffset = min(scrollOffset, maxOffset)
        if let index = hoveredSlotIndex, slots.indices.contains(index),
           entries.dropFirst(scrollOffset + index).first?.id != slots[index].entry.id {
            hoverProgress[index] = 0
            hoveredSlotIndex = nil
            hoveredAction = nil
            hoveredNailSlotIndex = nil
            toolTip = nil
        }
        if confirmClearUnpinned {
            resetClearConfirm()
            startAnimationLoop()
        }
        triggerGentleSettle(impulse: 5.5)
        needsDisplay = true
    }

    func updateStyle(_ newStyle: DropGalleryStyle, edge newEdge: DropGalleryEdge, maxItems newMaxItems: Int) {
        let clamped = min(12, max(3, newMaxItems))
        let changed = style != newStyle || edge != newEdge || maxItems != clamped
        style = newStyle
        edge = newEdge
        maxItems = clamped
        recalculateCapacity()
        let maxOffset = max(0, entries.count - visibleCapacity)
        scrollOffset = min(scrollOffset, maxOffset)
        if changed {
            triggerGentleSettle(impulse: 7.5)
            needsDisplay = true
        }
    }

    private func resetClearConfirm() {
        confirmClearTimer?.invalidate()
        confirmClearTimer = nil
        confirmClearUnpinned = false
    }

    func expand() {
        isRetracting = false
        targetDrop = 1.0
        dropVelocity = max(dropVelocity, 2.8)
        triggerGentleSettle(impulse: 9.0)
        startAnimationLoop()
    }

    func retract() {
        resetClearConfirm()
        pendingDeleteID = nil
        footerHovered = false
        isRetracting = true
        targetDrop = 0.0
        dropVelocity = min(dropVelocity, -2.2)
        hoveredSlotIndex = nil
        hoveredAction = nil
        hoveredNailSlotIndex = nil
        startAnimationLoop()
    }

    func stopAnimationLoop() {
        timer?.invalidate()
        timer = nil
    }

    private func triggerGentleSettle(impulse: CGFloat) {
        for i in 0..<cardWobbleVels.count {
            let sign: CGFloat = i.isMultiple(of: 2) ? 1 : -1
            let factor: CGFloat = 0.72 + CGFloat(i % 6) * 0.09
            cardWobbleVels[i] += sign * impulse * factor
        }
    }

    private func recalculateCapacity() {
        // 高度不足时滚动查看剩余图片，末张卡片不能盖住绳结和工具栏。
        let fitting = max(1, Int((bounds.height - 28 - 18 - 90) / 54))
        visibleCapacity = min(maxItems, fitting)
        scrollOffset = min(scrollOffset, max(0, entries.count - visibleCapacity))
    }

    private func startAnimationLoop() {
        guard timer == nil else { return }
        lastTick = CACurrentMediaTime()
        let t = Timer(timeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
            self?.stepPhysics()
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    private func stepPhysics() {
        let now = CACurrentMediaTime()
        let dt = CGFloat(min(1.0 / 24.0, max(1.0 / 180.0, now - lastTick)))
        lastTick = now

        var active = false

        // 1. 纯垂直下落临界阻尼弹簧（丝滑无抖动）
        let kDrop: CGFloat = isRetracting ? 220 : 175
        let dDrop: CGFloat = isRetracting ? 26.5 : 23.5
        let fDrop = (targetDrop - dropProgress) * kDrop - dropVelocity * dDrop
        dropVelocity += fDrop * dt
        dropProgress += dropVelocity * dt
        if dropProgress < 0 { dropProgress = 0; dropVelocity = 0 }
        if dropProgress > 1.025 { dropProgress = 1.025; dropVelocity *= 0.4 }

        if abs(targetDrop - dropProgress) > 0.0015 || abs(dropVelocity) > 0.004 {
            active = true
        } else {
            dropProgress = targetDrop
            dropVelocity = 0
            if isRetracting && targetDrop == 0 {
                stopAnimationLoop()
                onRetractCompleted?()
                return
            }
        }

        // 2. 每张照片轻微、克制的微晃动阻尼弹簧（角度上限 ±2.6°）
        let kWobble: CGFloat = 34.0
        let dWobble: CGFloat = 5.6
        for i in 0..<cardWobbleAngles.count {
            let f = -cardWobbleAngles[i] * kWobble - cardWobbleVels[i] * dWobble
            cardWobbleVels[i] += f * dt
            cardWobbleAngles[i] += cardWobbleVels[i] * dt
            cardWobbleAngles[i] = max(-2.8, min(2.8, cardWobbleAngles[i]))
            if abs(cardWobbleAngles[i]) > 0.015 || abs(cardWobbleVels[i]) > 0.04 {
                active = true
            } else {
                cardWobbleAngles[i] = 0
                cardWobbleVels[i] = 0
            }
        }

        // 3. 悬停平滑探出插值
        for i in 0..<hoverProgress.count {
            let goal: CGFloat = (hoveredSlotIndex == i && !isNativeDrag) ? 1.0 : 0.0
            let diff = goal - hoverProgress[i]
            if abs(diff) > 0.004 {
                hoverProgress[i] += diff * min(1, dt * 15.0)
                active = true
            } else {
                hoverProgress[i] = goal
            }
        }

        let target: CGFloat = footerHovered || confirmClearUnpinned ? 1 : 0
        if abs(target - footerProgress) > 0.005 {
            footerProgress += (target - footerProgress) * min(1, dt * 22)
            active = true
        } else {
            footerProgress = target
        }
        needsDisplay = true
        if !active {
            // 动画完全静止后暂停计时器，待交互再唤醒，保持零 CPU 占用。
            stopAnimationLoop()
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.activeAlways, .mouseMoved, .mouseEnteredAndExited, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        updateHover(at: p)
    }

    override func mouseEntered(with event: NSEvent) {
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseExited(with event: NSEvent) {
        footerHovered = false
        pendingDeleteID = nil
        hoveredSlotIndex = nil
        hoveredAction = nil
        hoveredNailSlotIndex = nil
        hoveredHandle = false
        hoveredStylePill = false
        hoveredCountPill = false
        hoveredEdgePill = false
        hoveredClearPill = false
        hoveredEmptyButton = false
        toolTip = nil
        startAnimationLoop()
        needsDisplay = true
    }

    private func updateHover(at point: CGPoint) {
        if footerHovered != footerZone.contains(point) {
            footerHovered = footerZone.contains(point)
            startAnimationLoop()
        }
        let prevSlot = hoveredSlotIndex
        let prevAction = hoveredAction
        let prevNail = hoveredNailSlotIndex
        let prevHandle = hoveredHandle
        let prevStyle = hoveredStylePill
        let prevCount = hoveredCountPill
        let prevEdge = hoveredEdgePill
        let prevClear = hoveredClearPill
        let prevEmpty = hoveredEmptyButton

        hoveredSlotIndex = nil
        hoveredAction = nil
        hoveredNailSlotIndex = nil
        hoveredHandle = handleRect.contains(point)
        hoveredStylePill = stylePillRect.contains(point)
        hoveredCountPill = countPillRect.contains(point)
        hoveredEdgePill = edgePillRect.contains(point)
        hoveredClearPill = clearPillRect.contains(point)
        hoveredEmptyButton = emptyButtonRect.contains(point)

        for slot in slots {
            // 悬停命中区域略放大以包含动作胶囊与右上角钉子
            let expanded = slot.cardRect.insetBy(dx: -18, dy: -8)
            if expanded.contains(point) || slot.actionHits.contains(where: { $0.rect.contains(point) }) {
                hoveredSlotIndex = slot.index
                if slot.nailRect.contains(point) {
                    hoveredNailSlotIndex = slot.index
                } else {
                    for hit in slot.actionHits where hit.rect.contains(point) {
                        hoveredAction = hit.kind
                        break
                    }
                }
                break
            }
        }

        if prevSlot != hoveredSlotIndex {
            if let newly = hoveredSlotIndex, newly < cardWobbleVels.count {
                cardWobbleVels[newly] += (newly.isMultiple(of: 2) ? 3.2 : -3.2)
            }
            startAnimationLoop()
        }
        if prevSlot != hoveredSlotIndex || prevAction != hoveredAction || prevNail != hoveredNailSlotIndex
            || prevHandle != hoveredHandle || prevStyle != hoveredStylePill || prevCount != hoveredCountPill
            || prevEdge != hoveredEdgePill || prevClear != hoveredClearPill || prevEmpty != hoveredEmptyButton {
            if hoveredStylePill { toolTip = confirmClearUnpinned ? "取消" : "切换样式 · 当前为\(style.displayName)" }
            else if hoveredCountPill { toolTip = "切换展示张数，也可以上下拖动绳结" }
            else if hoveredEdgePill { toolTip = edge == .right ? "移到屏幕左侧" : "移到屏幕右侧" }
            else if hoveredClearPill { toolTip = "清空未钉住的图片，保留已钉住的图片" }
            else if hoveredHandle { toolTip = "上下拖动调整张数，点按收起" }
            else if hoveredAction == .delete { toolTip = "从画廊和剪贴板历史中删除这张图片" }
            else if hoveredSlotIndex != nil && hoveredAction == nil && hoveredNailSlotIndex == nil {
                toolTip = "拖到桌面贴图，拖到应用投放。按住 ⌘ 或 ⌥ 拖动可直接贴图"
            } else { toolTip = nil }
            needsDisplay = true
        }
    }

    override var mouseDownCanMoveWindow: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) {
        if isRetracting || (justDeleted && event.clickCount > 1) { return }
        justDeleted = false
        pendingDeleteID = nil
        let p = convert(event.locationInWindow, from: nil)
        updateHover(at: p)

        if stylePillRect.contains(p) {
            if confirmClearUnpinned {
                resetClearConfirm()
                needsDisplay = true
                return
            }
            let all = DropGalleryStyle.allCases
            if let idx = all.firstIndex(of: style) {
                let next = all[(idx + 1) % all.count]
                onSelectStyle?(next)
            }
            return
        }
        if countPillRect.contains(p) {
            let next = Self.countPresets.first(where: { $0 > maxItems }) ?? Self.countPresets[0]
            maxItems = next
            recalculateCapacity()
            onCommitMaxItems?(next)
            triggerGentleSettle(impulse: 6.0)
            startAnimationLoop()
            needsDisplay = true
            return
        }
        if edgePillRect.contains(p) {
            onToggleEdge?()
            return
        }
        if clearPillRect.contains(p) && !entries.isEmpty {
            if confirmClearUnpinned {
                guard event.clickCount == 1 else { return }
                resetClearConfirm()
                onClearUnpinned?()
            } else {
                confirmClearUnpinned = true
                confirmClearTimer?.invalidate()
                confirmClearTimer = Timer.scheduledTimer(withTimeInterval: 3.0, repeats: false) { [weak self] _ in
                    self?.resetClearConfirm()
                    self?.startAnimationLoop()
                }
            }
            needsDisplay = true
            return
        }
        if handleRect.contains(p) {
            isHandlePressed = true
            isDraggingHandle = false
            handleDragStartScreenY = NSEvent.mouseLocation.y
            handleDragStartItems = maxItems
            return
        }
        if entries.isEmpty && emptyButtonRect.contains(p) {
            onStartCapture?()
            return
        }

        for slot in slots {
            if slot.nailRect.contains(p) {
                onToggleEntryPin?(slot.entry)
                return
            }
            for hit in slot.actionHits where hit.rect.contains(p) {
                if hit.kind == .delete {
                    guard event.clickCount == 1, hoveredSlotIndex == slot.index, hoverProgress[slot.index] >= 0.75 else { return }
                    dragStartPoint = p
                }
                performAction(hit.kind, entry: hit.entry)
                return
            }
            if slot.cardRect.contains(p) {
                if event.clickCount >= 2 {
                    onCopy?(slot.entry)
                    return
                }
                dragEntry = slot.entry
                dragStartPoint = p
                dragStartModifiers = event.modifierFlags
                return
            }
        }
    }

    override func mouseDragged(with event: NSEvent) {
        if pendingDeleteID != nil {
            let point = convert(event.locationInWindow, from: nil)
            if !deleteHit(at: point) || hypot(point.x - dragStartPoint.x, point.y - dragStartPoint.y) > 5 {
                pendingDeleteID = nil
            }
            return
        }
        if isHandlePressed {
            let dy = handleDragStartScreenY - NSEvent.mouseLocation.y // 向下拖为正
            if abs(dy) >= 6 {
                isDraggingHandle = true
            }
            if isDraggingHandle {
                let step = max(46, lastCardSpacing * 0.72)
                let delta = Int((dy / step).rounded())
                let candidate = min(12, max(3, handleDragStartItems + delta))
                if candidate != maxItems {
                    maxItems = candidate
                    recalculateCapacity()
                    let maxOffset = max(0, entries.count - visibleCapacity)
                    scrollOffset = min(scrollOffset, maxOffset)
                    onPreviewMaxItems?(candidate)
                    triggerGentleSettle(impulse: delta > 0 ? 4.5 : -4.5)
                    startAnimationLoop()
                }
                needsDisplay = true
            }
            return
        }
        guard !isNativeDrag, let entry = dragEntry, let image = entry.imageValue else { return }
        let p = convert(event.locationInWindow, from: nil)
        guard hypot(p.x - dragStartPoint.x, p.y - dragStartPoint.y) > 5 else { return }
        beginNativeImageDrag(image: image, entry: entry, event: event, at: p)
    }

    private func exportDragFile(entry: ClipboardHistory.Entry) -> URL? {
        guard let exportDragImage else { return nil }
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent("TapSnap-DragExports", isDirectory: true)
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        let stamp = ImageCodec.timestampString(now: entry.date)
        // 连续拖出同一张图时，每次导出独立，前一次的延时清理不能删掉新文件。
        let shortID = String(UUID().uuidString.prefix(8))
        let fileURL = tempDir.appendingPathComponent("TapSnap_\(stamp)_\(shortID).png")
        do {
            try exportDragImage(entry, fileURL)
            return fileURL
        } catch {
            return nil
        }
    }

    private func beginNativeImageDrag(image: CGImage, entry: ClipboardHistory.Entry, event: NSEvent, at point: CGPoint) {
        let payload = GalleryDragPayload(pressed: dragStartModifiers, dragged: event.modifierFlags) {
            exportDragFile(entry: entry)
        }
        dragPayload = payload
        let item = NSDraggingItem(pasteboardWriter: payload.writer())
        let scale = min(128 / CGFloat(image.width), 96 / CGFloat(image.height))
        let size = CGSize(width: max(1, CGFloat(image.width) * scale), height: max(1, CGFloat(image.height) * scale))
        let previewImage = NSImage(cgImage: thumbnail(for: entry, image: image), size: size)
        let previewFrame = CGRect(x: point.x - size.width / 2, y: point.y - size.height / 2, width: size.width, height: size.height)
        item.setDraggingFrame(previewFrame, contents: previewImage)

        if payload.fileURL != nil {
            desktopTargets = NSScreen.screens.map { screen in
                let panel = GalleryDesktopDropView.makePanel(frame: screen.frame, source: self)
                panel.orderFrontRegardless()
                return panel
            }
        }
        let session = beginDraggingSession(with: [item], event: event, source: self)
        session.animatesToStartingPositionsOnCancelOrFail = false
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        dragPayload?.mask(for: context) ?? []
    }

    func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        removeDesktopTargets()
        if let tempURL = dragPayload?.fileURL {
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 20) {
                try? FileManager.default.removeItem(at: tempURL)
            }
        }
        dragPayload = nil
        let image = dragEntry?.imageValue
        cancelImageDrag()
        guard window != nil, !isRetracting, let image else { return }
        // AppKit 可能在跟踪循环中直接消费 Esc。此时与拒收一样返回空操作，但左键尚未松开。
        let event = NSApp.currentEvent
        let escaped = event?.type == .keyDown && event?.keyCode == 53
        let cancelled = operation.isEmpty && (escaped || NSEvent.pressedMouseButtons & 1 != 0)
        if GalleryDragResult(operation: operation, at: screenPoint, gallery: galleryScreenFrame, cancelled: cancelled) == .pin {
            onPin?(image, screenPoint)
        }
    }

    // 窗口为最大张数留了空间，实际图片较少时，下方空白仍是可贴图的桌面。
    var galleryScreenFrame: CGRect {
        guard let window else { return .zero }
        var content = CGRect(x: footerZone.minX, y: 0, width: footerZone.width, height: footerZone.maxY)
        for slot in slots { content = content.union(slot.cardRect) }
        return window.convertToScreen(convert(content, to: nil))
    }

    func removeDesktopTargets() {
        desktopTargets.forEach { $0.orderOut(nil) }
        desktopTargets.removeAll()
    }

    func cancelImageDrag() {
        dragEntry = nil
        needsDisplay = true
    }

    private func deleteHit(at point: CGPoint) -> Bool {
        slots.contains { slot in
            slot.entry.id == pendingDeleteID && slot.actionHits.contains { $0.kind == .delete && $0.rect.contains(point) }
        }
    }

    override func mouseUp(with event: NSEvent) {
        if let id = pendingDeleteID {
            let shouldDelete = deleteHit(at: convert(event.locationInWindow, from: nil))
            pendingDeleteID = nil
            if shouldDelete {
                justDeleted = true
                onDelete?(id)
            }
            return
        }
        if isHandlePressed {
            let dragged = isDraggingHandle
            isHandlePressed = false
            isDraggingHandle = false
            needsDisplay = true
            if dragged {
                onCommitMaxItems?(maxItems)
            } else {
                onRetractRequest?()
            }
            return
        }
        if !isNativeDrag { cancelImageDrag() }
    }

    override func scrollWheel(with event: NSEvent) {
        guard entries.count > visibleCapacity else { return }
        let delta = event.scrollingDeltaY
        guard abs(delta) > 1 else { return }
        let maxOffset = max(0, entries.count - visibleCapacity)
        let next = delta < 0 ? min(maxOffset, scrollOffset + 1) : max(0, scrollOffset - 1)
        if next != scrollOffset {
            scrollOffset = next
            triggerGentleSettle(impulse: delta < 0 ? 4.8 : -4.8)
            startAnimationLoop()
            needsDisplay = true
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        let menu = NSMenu()

        if let slot = slots.first(where: { $0.cardRect.contains(p) || $0.nailRect.contains(p) }) {
            let pinItem = NSMenuItem(
                title: slot.entry.isPinned ? "取消钉住此图" : "钉住此图（清空时保留）",
                action: #selector(toggleEntryPinFromMenu(_:)),
                keyEquivalent: ""
            )
            pinItem.target = self
            pinItem.representedObject = slot.entry.id
            menu.addItem(pinItem)
            let dzItem = NSMenuItem(
                title: "移入暂存空间",
                action: #selector(addEntryToDropZoneFromMenu(_:)),
                keyEquivalent: ""
            )
            dzItem.target = self
            dzItem.representedObject = slot.entry.id
            menu.addItem(dzItem)
            let deleteItem = NSMenuItem(title: "删除这张图片", action: #selector(deleteFromMenu(_:)), keyEquivalent: "")
            deleteItem.target = self
            deleteItem.representedObject = slot.entry.id
            menu.addItem(deleteItem)
            menu.addItem(.separator())
        }

        let styleHeader = NSMenuItem(title: "垂落画廊样式", action: nil, keyEquivalent: "")
        styleHeader.isEnabled = false
        menu.addItem(styleHeader)

        for itemStyle in DropGalleryStyle.allCases {
            let item = NSMenuItem(title: itemStyle.displayName, action: #selector(selectStyleFromMenu(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = itemStyle.rawValue
            item.state = itemStyle == style ? .on : .off
            menu.addItem(item)
        }

        menu.addItem(.separator())

        let countRoot = NSMenuItem(title: "展示数量（当前 \(maxItems) 张）", action: nil, keyEquivalent: "")
        let countSub = NSMenu()
        for count in [3, 4, 6, 8, 10, 12] {
            let item = NSMenuItem(title: "\(count) 张", action: #selector(selectMaxItemsFromMenu(_:)), keyEquivalent: "")
            item.target = self
            item.tag = count
            item.state = count == maxItems ? .on : .off
            countSub.addItem(item)
        }
        countRoot.submenu = countSub
        menu.addItem(countRoot)

        let edgeItem = NSMenuItem(
            title: edge == .right ? "切换到屏幕左侧" : "切换到屏幕右侧",
            action: #selector(toggleEdgeFromMenu),
            keyEquivalent: ""
        )
        edgeItem.target = self
        menu.addItem(edgeItem)

        if !entries.isEmpty {
            let clearItem = NSMenuItem(title: "清空所有未钉住的图片", action: #selector(clearUnpinnedFromMenu), keyEquivalent: "")
            clearItem.target = self
            menu.addItem(clearItem)
        }

        menu.addItem(.separator())

        let historyItem = NSMenuItem(title: "打开完整剪贴板历史…", action: #selector(openHistoryFromMenu), keyEquivalent: "")
        historyItem.target = self
        menu.addItem(historyItem)

        let closeItem = NSMenuItem(title: "收起画廊", action: #selector(retractFromMenu), keyEquivalent: "")
        closeItem.target = self
        menu.addItem(closeItem)

        NSMenu.popUpContextMenu(menu, with: event, for: self)
    }

    @objc private func deleteFromMenu(_ sender: NSMenuItem) {
        if let id = sender.representedObject as? UUID { onDelete?(id) }
    }

    @objc private func toggleEntryPinFromMenu(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? UUID,
              let entry = entries.first(where: { $0.id == id }) else { return }
        onToggleEntryPin?(entry)
    }

    @objc private func addEntryToDropZoneFromMenu(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? UUID,
              let entry = entries.first(where: { $0.id == id }),
              let image = entry.imageValue else { return }
        onAddToDropZone?(image)
    }

    @objc private func selectStyleFromMenu(_ sender: NSMenuItem) {
        guard let raw = sender.representedObject as? String, let chosen = DropGalleryStyle(rawValue: raw) else { return }
        onSelectStyle?(chosen)
    }

    @objc private func selectMaxItemsFromMenu(_ sender: NSMenuItem) {
        let count = min(12, max(3, sender.tag))
        maxItems = count
        recalculateCapacity()
        onCommitMaxItems?(count)
    }

    @objc private func clearUnpinnedFromMenu() {
        resetClearConfirm()
        onClearUnpinned?()
    }

    @objc private func toggleEdgeFromMenu() { onToggleEdge?() }
    @objc private func openHistoryFromMenu() { onOpenHistory?() }
    @objc private func retractFromMenu() { onRetractRequest?() }

    private func performAction(_ kind: ActionHit.Kind, entry: ClipboardHistory.Entry) {
        switch kind {
        case .delete:
            pendingDeleteID = entry.id
        case .copy:
            onCopy?(entry)
        case .pin:
            if let img = entry.imageValue { onPin?(img, nil) }
        case .edit:
            if let img = entry.imageValue { onEdit?(img) }
        case .ocr:
            if let img = entry.imageValue { onRecognize?(img) }
        }
    }

    // MARK: - CoreGraphics 拟真绘制

    private var anchorX: CGFloat {
        edge == .right ? (bounds.width - 102) : 102
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        guard dropProgress > 0.005 else { return }

        recalculateCapacity()
        let visibleSlice = Array(entries.dropFirst(scrollOffset).prefix(visibleCapacity))
        let count = isDraggingHandle ? max(visibleCapacity, visibleSlice.count) : max(1, visibleSlice.count)
        let isFilm = style == .cinemaFilm || style == .daylightFilm
        let idealSpacing: CGFloat = isFilm ? 114 : 112
        let topPad: CGFloat = 28
        let bottomReserve: CGFloat = 90
        let availableCardsH = max(140, bounds.height - topPad - bottomReserve - 18)
        let layoutSlots = isDraggingHandle ? visibleCapacity : max(1, visibleSlice.count)
        let spacing = min(idealSpacing, max(54, availableCardsH / CGFloat(layoutSlots)))
        lastCardSpacing = spacing
        let ratio = min(1.0, spacing / idealSpacing)
        let baseCardW: CGFloat = max(112, (isFilm ? 132 : 148) * (0.76 + 0.24 * ratio))
        let baseCardH: CGFloat = max(44, (isFilm ? 86 : 92) * ratio)
        let fullLength = min(bounds.height - bottomReserve, topPad + CGFloat(count) * spacing + 18)
        let currentLength = fullLength * dropProgress
        let cx = anchorX

        // 1. 顶部锚点槽口
        drawTopAnchor(in: ctx, cx: cx)

        // 2. 背景绳索 / 宽挂带 / 胶片本体
        switch style {
        case .cinemaFilm:
            drawCinemaFilmStrip(in: ctx, cx: cx, length: currentLength, isLight: false)
        case .daylightFilm:
            drawCinemaFilmStrip(in: ctx, cx: cx, length: currentLength, isLight: true)
        case .twistedHemp:
            drawTwistedHempRope(in: ctx, cx: cx, length: currentLength)
        case .leicaParacord:
            drawLeicaParacord(in: ctx, cx: cx, length: currentLength)
        case .twinCord:
            drawTwinCords(in: ctx, cx: cx, length: currentLength)
        case .wovenStrap:
            drawWovenCameraStrap(in: ctx, cx: cx, length: currentLength)
        }

        // 3. 悬挂的截图卡片（或空态挂卡）
        slots.removeAll(keepingCapacity: true)
        emptyButtonRect = .zero

        if visibleSlice.isEmpty {
            drawEmptyCard(in: ctx, cx: cx, currentLength: currentLength)
        } else {
            for (idx, entry) in visibleSlice.enumerated() {
                let targetY = topPad + CGFloat(idx) * spacing + spacing * 0.46
                let cardY = targetY * dropProgress - (1 - dropProgress) * 32
                let alpha = min(1, max(0, (dropProgress - CGFloat(idx) * 0.03) * 1.4))
                let hover = idx < hoverProgress.count ? hoverProgress[idx] : 0
                let baseTilt: CGFloat
                let baseOffsetX: CGFloat
                switch style {
                case .cinemaFilm, .daylightFilm:
                    baseTilt = 0
                    baseOffsetX = 0
                case .twinCord:
                    baseTilt = Self.organicTilts[idx % Self.organicTilts.count] * 0.45
                    baseOffsetX = 0
                case .twistedHemp, .leicaParacord, .wovenStrap:
                    baseTilt = Self.organicTilts[idx % Self.organicTilts.count]
                    baseOffsetX = Self.organicOffsetsX[idx % Self.organicOffsetsX.count]
                }

                let rawWobble = idx < cardWobbleAngles.count ? cardWobbleAngles[idx] : 0
                let wobble = rawWobble * (isFilm ? 0.22 : 1.0)
                let rotation = (baseTilt + wobble) * (1 - hover)
                let peekDir: CGFloat = edge == .right ? -1 : 1
                let centerX = cx + baseOffsetX * (1 - hover) + peekDir * (16 * hover)
                let scale: CGFloat = 1.0 + 0.09 * hover

                let cardW = baseCardW
                let cardH = baseCardH
                let cardRect = CGRect(
                    x: centerX - (cardW * scale) / 2,
                    y: cardY - (cardH * scale) / 2,
                    width: cardW * scale,
                    height: cardH * scale
                )
                let nailRect = CGRect(x: cardRect.maxX - 24, y: cardRect.minY + 2, width: 22, height: 22)

                var actionHits: [ActionHit] = []
                if hover > 0.25 {
                    actionHits = computeActionHits(for: entry, cardRect: cardRect)
                }

                let geom = SlotGeometry(
                    index: idx,
                    entry: entry,
                    cardRect: cardRect,
                    nailRect: nailRect,
                    center: CGPoint(x: centerX, y: cardY),
                    rotationDeg: rotation,
                    scale: scale,
                    actionHits: actionHits
                )
                slots.append(geom)

                drawPhotoSlot(in: ctx, geom: geom, slotNumber: scrollOffset + idx + 1, alpha: alpha, hover: hover)
            }
        }

        // 4. 底部绳结 / 金属尾扣 / 拉环 + 快捷切换胶囊
        drawBottomHandleAndControls(in: ctx, cx: cx, bottomY: currentLength)
    }

    private func drawTopAnchor(in ctx: CGContext, cx: CGFloat) {
        ctx.saveGState()
        let anchorRect = CGRect(x: cx - 22, y: 0, width: 44, height: 6)
        let path = CGPath(roundedRect: anchorRect, cornerWidth: 3, cornerHeight: 3, transform: nil)
        ctx.addPath(path)
        ctx.setFillColor(NSColor(white: isDark ? 0.18 : 0.28, alpha: 0.92).cgColor)
        ctx.fillPath()
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.24).cgColor)
        ctx.setLineWidth(0.75)
        ctx.addPath(path)
        ctx.strokePath()
        ctx.restoreGState()
    }

    // MARK: 样式 1 — 扭绞天然麻绳（3D 股纹理 + 绳结流苏）

    private func drawTwistedHempRope(in ctx: CGContext, cx: CGFloat, length: CGFloat) {
        guard length > 4 else { return }
        ctx.saveGState()
        let ropeW: CGFloat = 9.2
        let half = ropeW / 2

        // 投影
        ctx.setShadow(offset: CGSize(width: 2, height: 3), blur: 5, color: NSColor.black.withAlphaComponent(0.38).cgColor)
        ctx.setFillColor(NSColor(red: 0.56, green: 0.44, blue: 0.29, alpha: 1).cgColor)
        ctx.fill(CGRect(x: cx - half, y: 0, width: ropeW, height: length))
        ctx.setShadow(offset: .zero, blur: 0, color: nil)

        // 圆柱底色渐变
        let clipRect = CGRect(x: cx - half, y: 0, width: ropeW, height: length)
        ctx.saveGState()
        ctx.clip(to: clipRect)
        let colors = [
            NSColor(red: 0.34, green: 0.25, blue: 0.15, alpha: 1).cgColor,
            NSColor(red: 0.72, green: 0.59, blue: 0.42, alpha: 1).cgColor,
            NSColor(red: 0.87, green: 0.76, blue: 0.60, alpha: 1).cgColor,
            NSColor(red: 0.63, green: 0.49, blue: 0.33, alpha: 1).cgColor,
            NSColor(red: 0.28, green: 0.20, blue: 0.12, alpha: 1).cgColor
        ] as CFArray
        let locs: [CGFloat] = [0, 0.25, 0.45, 0.75, 1]
        if let grad = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: locs) {
            ctx.drawLinearGradient(grad, start: CGPoint(x: cx - half, y: 0), end: CGPoint(x: cx + half, y: 0), options: [])
        }

        // 斜向三股扭绞纹理与沟槽阴影
        let pitch: CGFloat = 9.0
        var y: CGFloat = -pitch
        while y < length + pitch {
            // 沟槽暗线
            ctx.setStrokeColor(NSColor(red: 0.22, green: 0.15, blue: 0.08, alpha: 0.72).cgColor)
            ctx.setLineWidth(1.6)
            ctx.move(to: CGPoint(x: cx - half - 1, y: y))
            ctx.addCurve(
                to: CGPoint(x: cx + half + 1, y: y + pitch * 0.72),
                control1: CGPoint(x: cx - 1, y: y + pitch * 0.2),
                control2: CGPoint(x: cx + 1, y: y + pitch * 0.52)
            )
            ctx.strokePath()

            // 纤维高光丝
            ctx.setStrokeColor(NSColor(red: 0.96, green: 0.90, blue: 0.79, alpha: 0.48).cgColor)
            ctx.setLineWidth(1.15)
            ctx.move(to: CGPoint(x: cx - half + 1.2, y: y + 2.8))
            ctx.addCurve(
                to: CGPoint(x: cx + half - 1.2, y: y + pitch * 0.72 + 2.4),
                control1: CGPoint(x: cx - 0.8, y: y + pitch * 0.2 + 2.6),
                control2: CGPoint(x: cx + 0.8, y: y + pitch * 0.52 + 2.5)
            )
            ctx.strokePath()
            y += pitch
        }
        ctx.restoreGState()
        ctx.restoreGState()
    }

    // MARK: 样式 2 — 徕卡编织伞绳（炭黑红点人字纹）

    private func drawLeicaParacord(in ctx: CGContext, cx: CGFloat, length: CGFloat) {
        guard length > 4 else { return }
        ctx.saveGState()
        let ropeW: CGFloat = 8.4
        let half = ropeW / 2

        ctx.setShadow(offset: CGSize(width: 2, height: 3), blur: 5, color: NSColor.black.withAlphaComponent(0.42).cgColor)
        ctx.setFillColor(NSColor(red: 0.13, green: 0.15, blue: 0.18, alpha: 1).cgColor)
        ctx.fill(CGRect(x: cx - half, y: 0, width: ropeW, height: length))
        ctx.setShadow(offset: .zero, blur: 0, color: nil)

        ctx.saveGState()
        ctx.clip(to: CGRect(x: cx - half, y: 0, width: ropeW, height: length))
        let baseColors = [
            NSColor(red: 0.08, green: 0.09, blue: 0.11, alpha: 1).cgColor,
            NSColor(red: 0.22, green: 0.24, blue: 0.29, alpha: 1).cgColor,
            NSColor(red: 0.30, green: 0.33, blue: 0.38, alpha: 1).cgColor,
            NSColor(red: 0.11, green: 0.13, blue: 0.16, alpha: 1).cgColor
        ] as CFArray
        if let grad = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: baseColors, locations: [0, 0.32, 0.5, 1]) {
            ctx.drawLinearGradient(grad, start: CGPoint(x: cx - half, y: 0), end: CGPoint(x: cx + half, y: 0), options: [])
        }

        // 人字形交叉编织 + 徕卡小红点
        let step: CGFloat = 5.4
        var row = 0
        var y: CGFloat = 0
        while y < length + step {
            ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.16).cgColor)
            ctx.setLineWidth(1.1)
            ctx.move(to: CGPoint(x: cx - half, y: y))
            ctx.addLine(to: CGPoint(x: cx, y: y + 3.0))
            ctx.addLine(to: CGPoint(x: cx + half, y: y))
            ctx.strokePath()

            ctx.setStrokeColor(NSColor.black.withAlphaComponent(0.45).cgColor)
            ctx.setLineWidth(0.9)
            ctx.move(to: CGPoint(x: cx - half, y: y + 2.6))
            ctx.addLine(to: CGPoint(x: cx, y: y + 5.2))
            ctx.addLine(to: CGPoint(x: cx + half, y: y + 2.6))
            ctx.strokePath()

            if row % 4 == 1 {
                ctx.setStrokeColor(NSColor(red: 0.88, green: 0.22, blue: 0.18, alpha: 0.88).cgColor)
                ctx.setLineWidth(1.35)
                ctx.move(to: CGPoint(x: cx - 2.3, y: y + 1.2))
                ctx.addLine(to: CGPoint(x: cx + 1.6, y: y + 3.4))
                ctx.strokePath()
            }
            y += step
            row += 1
        }
        ctx.restoreGState()
        ctx.restoreGState()
    }

    // MARK: 样式 3 — 双轨垂绳画廊（左右双平行细绳）

    private func drawTwinCords(in ctx: CGContext, cx: CGFloat, length: CGFloat) {
        guard length > 4 else { return }
        let span: CGFloat = 62
        for dx in [-span, span] {
            let x = cx + dx
            ctx.saveGState()
            ctx.setShadow(offset: CGSize(width: 1, height: 2), blur: 3, color: NSColor.black.withAlphaComponent(0.32).cgColor)
            ctx.setStrokeColor(NSColor(white: isDark ? 0.62 : 0.34, alpha: 0.88).cgColor)
            ctx.setLineWidth(2.1)
            ctx.move(to: CGPoint(x: x, y: 0))
            ctx.addLine(to: CGPoint(x: x, y: length))
            ctx.strokePath()

            ctx.setShadow(offset: .zero, blur: 0, color: nil)
            ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.38).cgColor)
            ctx.setLineWidth(0.7)
            ctx.move(to: CGPoint(x: x - 0.5, y: 0))
            ctx.addLine(to: CGPoint(x: x - 0.5, y: length))
            ctx.strokePath()
            ctx.restoreGState()
        }
    }

    // MARK: 样式 4 — 相机编织宽挂带（Peak Design / Leica 织带）

    private func drawWovenCameraStrap(in ctx: CGContext, cx: CGFloat, length: CGFloat) {
        guard length > 4 else { return }
        ctx.saveGState()
        let strapW: CGFloat = 42
        let rect = CGRect(x: cx - strapW / 2, y: 0, width: strapW, height: length)

        ctx.setShadow(offset: CGSize(width: 0, height: 4), blur: 10, color: NSColor.black.withAlphaComponent(0.38).cgColor)
        ctx.setFillColor(NSColor(red: 0.14, green: 0.15, blue: 0.18, alpha: 0.96).cgColor)
        ctx.fill(rect)
        ctx.setShadow(offset: .zero, blur: 0, color: nil)

        ctx.saveGState()
        ctx.clip(to: rect)
        // 斜纹织布纹理
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.06).cgColor)
        ctx.setLineWidth(1.0)
        var y: CGFloat = -strapW
        while y < length + strapW {
            ctx.move(to: CGPoint(x: rect.minX, y: y))
            ctx.addLine(to: CGPoint(x: rect.maxX, y: y + 18))
            y += 5.5
        }
        ctx.strokePath()

        // 两侧织边暗沟 + 徕卡红线缝线
        for inset in [CGFloat(5.5), strapW - 5.5] {
            ctx.setStrokeColor(NSColor(red: 0.88, green: 0.22, blue: 0.24, alpha: 0.62).cgColor)
            ctx.setLineWidth(1.1)
            ctx.setLineDash(phase: 0, lengths: [3.5, 3.0])
            ctx.move(to: CGPoint(x: rect.minX + inset, y: 0))
            ctx.addLine(to: CGPoint(x: rect.minX + inset, y: length))
            ctx.strokePath()
        }
        ctx.setLineDash(phase: 0, lengths: [])
        ctx.restoreGState()

        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.14).cgColor)
        ctx.setLineWidth(0.8)
        ctx.stroke(rect)
        ctx.restoreGState()
    }

    // MARK: 样式 5 & 6 — 暗房电影胶片 / 日光白胶片（半透磨砂胶片 + 两侧齿孔）

    private func drawCinemaFilmStrip(in ctx: CGContext, cx: CGFloat, length: CGFloat, isLight: Bool) {
        guard length > 4 else { return }
        ctx.saveGState()
        let filmW: CGFloat = 166
        let rect = CGRect(x: cx - filmW / 2, y: 0, width: filmW, height: length)
        let path = CGPath(roundedRect: rect, cornerWidth: 10, cornerHeight: 10, transform: nil)

        ctx.setShadow(
            offset: CGSize(width: 0, height: 6),
            blur: 16,
            color: NSColor.black.withAlphaComponent(isLight ? 0.22 : 0.45).cgColor
        )
        ctx.addPath(path)
        let stripFill = isLight
            ? NSColor(red: 0.98, green: 0.985, blue: 0.992, alpha: 0.92)
            : NSColor(red: 0.08, green: 0.09, blue: 0.11, alpha: 0.88)
        ctx.setFillColor(stripFill.cgColor)
        ctx.fillPath()
        ctx.setShadow(offset: .zero, blur: 0, color: nil)

        ctx.addPath(path)
        let borderColor = isLight
            ? NSColor(red: 0.06, green: 0.09, blue: 0.16, alpha: 0.14)
            : NSColor.white.withAlphaComponent(0.14)
        ctx.setStrokeColor(borderColor.cgColor)
        ctx.setLineWidth(1)
        ctx.strokePath()

        // 左右两侧微距电影胶片齿孔
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        let holeW: CGFloat = 7
        let holeH: CGFloat = 10
        let holeColor = isLight
            ? NSColor(red: 0.09, green: 0.10, blue: 0.13, alpha: 0.20)
            : NSColor.white.withAlphaComponent(0.16)
        var y: CGFloat = 10
        while y < length - 8 {
            for hx in [rect.minX + 5.5, rect.maxX - 5.5 - holeW] {
                let hole = CGPath(roundedRect: CGRect(x: hx, y: y, width: holeW, height: holeH), cornerWidth: 2, cornerHeight: 2, transform: nil)
                ctx.addPath(hole)
                ctx.setFillColor(holeColor.cgColor)
                ctx.fillPath()
            }
            y += 18
        }
        ctx.restoreGState()
        ctx.restoreGState()
    }

    // MARK: 悬挂卡片绘制

    // 动画和拖动预览复用同一份缩略图，贴图、复制和导出仍使用原图。
    private func thumbnail(for entry: ClipboardHistory.Entry, image: CGImage) -> CGImage {
        let key = entry.id as NSUUID
        if let cached = thumbnails.object(forKey: key) { return cached }
        let scale = 360 / CGFloat(max(image.width, image.height))
        guard scale < 1, let small = AnnotateDrawing.downsample(image,
            width: max(1, Int((CGFloat(image.width) * scale).rounded())),
            height: max(1, Int((CGFloat(image.height) * scale).rounded()))) else { return image }
        thumbnails.setObject(small, forKey: key)
        return small
    }

    private func drawPhotoSlot(in ctx: CGContext, geom: SlotGeometry, slotNumber: Int, alpha: CGFloat, hover: CGFloat) {
        guard let original = geom.entry.imageValue else { return }
        let image = thumbnail(for: geom.entry, image: original)
        ctx.saveGState()
        ctx.setAlpha(alpha)

        let cardW = geom.cardRect.width
        let cardH = geom.cardRect.height
        let localRect = CGRect(x: -cardW / 2, y: -cardH / 2, width: cardW, height: cardH)

        ctx.translateBy(x: geom.center.x, y: geom.center.y)
        ctx.rotate(by: geom.rotationDeg * .pi / 180)

        let isFilm = style == .cinemaFilm || style == .daylightFilm
        let corner: CGFloat = isFilm ? 4 : 9
        let framePath = CGPath(roundedRect: localRect, cornerWidth: corner, cornerHeight: corner, transform: nil)

        // 投影
        ctx.saveGState()
        ctx.setShadow(
            offset: CGSize(width: 0, height: 6 + hover * 4),
            blur: 14 + hover * 8,
            color: NSColor.black.withAlphaComponent((style == .daylightFilm ? 0.16 : 0.36) + hover * 0.14).cgColor
        )
        let frameFill: NSColor
        switch style {
        case .twistedHemp:
            frameFill = NSColor(red: 0.96, green: 0.94, blue: 0.90, alpha: 1) // 温润相纸白边
        case .leicaParacord:
            frameFill = NSColor(red: 0.14, green: 0.15, blue: 0.18, alpha: 0.96)
        case .twinCord, .wovenStrap:
            frameFill = NSColor(white: isDark ? 0.14 : 0.97, alpha: 0.96)
        case .cinemaFilm:
            frameFill = NSColor(white: 0.06, alpha: 0.95)
        case .daylightFilm:
            frameFill = NSColor(white: 1.0, alpha: 0.98)
        }
        ctx.addPath(framePath)
        ctx.setFillColor(frameFill.cgColor)
        ctx.fillPath()
        ctx.restoreGState()

        // 内部图片区域
        let pad: CGFloat = style == .twistedHemp ? 4.0 : (isFilm ? 2.0 : 2.5)
        let imgRect = localRect.insetBy(dx: pad, dy: pad)
        let imgPath = CGPath(roundedRect: imgRect, cornerWidth: max(2, corner - 2), cornerHeight: max(2, corner - 2), transform: nil)

        ctx.saveGState()
        ctx.addPath(imgPath)
        ctx.clip()

        // 轻棋盘格底（防透明截图看不清）
        ctx.setFillColor(NSColor(white: isDark ? 0.18 : 0.93, alpha: 1).cgColor)
        ctx.fill(imgRect)

        // 按 aspectFill 铺满缩略图并居中裁剪，保证画廊视觉干净利落
        let srcW = CGFloat(image.width)
        let srcH = CGFloat(image.height)
        let aspect = max(imgRect.width / max(1, srcW), imgRect.height / max(1, srcH))
        let drawW = srcW * aspect
        let drawH = srcH * aspect
        let drawRect = CGRect(
            x: imgRect.midX - drawW / 2,
            y: imgRect.midY - drawH / 2,
            width: drawW,
            height: drawH
        )
        // isFlipped = true 时 CGContext.draw 会倒置，翻转局部 Y 轴绘制正图
        ctx.saveGState()
        ctx.translateBy(x: 0, y: drawRect.minY + drawRect.maxY)
        ctx.scaleBy(x: 1, y: -1)
        ctx.interpolationQuality = .high
        ctx.draw(image, in: drawRect)
        ctx.restoreGState()

        // 电影胶片的底片编号水印（暗房琥珀 / 日光浅灰）
        if style == .cinemaFilm || style == .daylightFilm {
            let isLight = style == .daylightFilm
            let code = String(format: "%02dA · SNAP", slotNumber)
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedSystemFont(ofSize: 8.5, weight: .semibold),
                .foregroundColor: isLight
                    ? NSColor(red: 0.25, green: 0.28, blue: 0.34, alpha: 0.92)
                    : NSColor(red: 0.98, green: 0.72, blue: 0.28, alpha: 0.88)
            ]
            let badgeRect = CGRect(x: imgRect.minX + 5, y: imgRect.minY + 3, width: 80, height: 12)
            let barBg = isLight
                ? NSColor.white.withAlphaComponent(0.78)
                : NSColor.black.withAlphaComponent(0.45)
            ctx.setFillColor(barBg.cgColor)
            ctx.fill(CGRect(x: imgRect.minX, y: imgRect.minY, width: imgRect.width, height: 16))
            (code as NSString).draw(in: badgeRect, withAttributes: attrs)
        }
        ctx.restoreGState()

        // 外框高光边（已钉住的图片带暖琥珀金边框标识）
        let strokeColor: NSColor
        if hover > 0.3 {
            strokeColor = NSColor(red: 0.56, green: 0.64, blue: 1.0, alpha: 0.85)
        } else if geom.entry.isPinned {
            strokeColor = NSColor(red: 0.96, green: 0.65, blue: 0.14, alpha: 0.88)
        } else if style == .daylightFilm {
            strokeColor = NSColor(red: 0.06, green: 0.09, blue: 0.16, alpha: 0.14)
        } else {
            strokeColor = NSColor.white.withAlphaComponent(style == .twistedHemp ? 0.55 : 0.22)
        }
        ctx.addPath(framePath)
        ctx.setStrokeColor(strokeColor.cgColor)
        ctx.setLineWidth(hover > 0.3 ? 1.4 : (geom.entry.isPinned ? 1.5 : 0.9))
        ctx.strokePath()

        // 顶部夹子 / 侧边金属扣件
        drawCardFastener(in: ctx, localRect: localRect)

        // 右上角钉子徽章（已钉住常驻金色图钉；未钉住悬停时淡入可点击图钉）
        if geom.entry.isPinned || hover > 0.2 {
            let nailAlpha: CGFloat = geom.entry.isPinned ? 1.0 : min(1, (hover - 0.2) / 0.5)
            let nailHot = hoveredNailSlotIndex == geom.index
            drawPinNailBadge(
                in: ctx,
                center: CGPoint(x: localRect.maxX - 13, y: localRect.minY + 13),
                pinned: geom.entry.isPinned,
                hot: nailHot,
                alpha: nailAlpha
            )
        }

        ctx.restoreGState()

        // 悬停时的悬浮玻璃动作胶囊（水平正向，不随卡片倾斜）
        if hover > 0.25 {
            drawHoverActionBar(in: ctx, geom: geom, alpha: min(1, (hover - 0.25) / 0.55))
        }
    }

    private func drawPinNailBadge(in ctx: CGContext, center: CGPoint, pinned: Bool, hot: Bool, alpha: CGFloat) {
        ctx.saveGState()
        ctx.setAlpha(alpha)
        let r: CGFloat = hot ? 10.5 : 9.5
        let circle = CGRect(x: center.x - r, y: center.y - r, width: r * 2, height: r * 2)

        ctx.setShadow(offset: CGSize(width: 0, height: 2), blur: 5, color: NSColor.black.withAlphaComponent(0.38).cgColor)
        if pinned {
            ctx.setFillColor(NSColor(red: 0.96, green: 0.62, blue: 0.08, alpha: 0.98).cgColor)
        } else {
            ctx.setFillColor(NSColor(white: hot ? 0.20 : 0.08, alpha: hot ? 0.90 : 0.72).cgColor)
        }
        ctx.fillEllipse(in: circle)
        ctx.setShadow(offset: .zero, blur: 0, color: nil)

        ctx.setStrokeColor(NSColor.white.withAlphaComponent(pinned ? 0.88 : (hot ? 0.65 : 0.32)).cgColor)
        ctx.setLineWidth(1.0)
        ctx.strokeEllipse(in: circle.insetBy(dx: 0.5, dy: 0.5))

        // 手绘精致斜向图钉图标
        ctx.translateBy(x: center.x, y: center.y)
        ctx.rotate(by: 0.42)
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(pinned || hot ? 1.0 : 0.82).cgColor)
        ctx.setFillColor(NSColor.white.withAlphaComponent(pinned ? 0.96 : 0.20).cgColor)
        ctx.setLineWidth(1.25)
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)

        // 钉帽 + 钉身
        let head = CGMutablePath()
        head.move(to: CGPoint(x: -3.2, y: -4.2))
        head.addLine(to: CGPoint(x: 3.2, y: -4.2))
        head.addLine(to: CGPoint(x: 2.3, y: -0.6))
        head.addLine(to: CGPoint(x: 4.0, y: 1.4))
        head.addLine(to: CGPoint(x: -4.0, y: 1.4))
        head.addLine(to: CGPoint(x: -2.3, y: -0.6))
        head.closeSubpath()
        ctx.addPath(head)
        if pinned {
            ctx.fillPath()
        } else {
            ctx.strokePath()
        }

        // 钉尖
        ctx.move(to: CGPoint(x: 0, y: 1.4))
        ctx.addLine(to: CGPoint(x: 0, y: 5.2))
        ctx.strokePath()
        ctx.restoreGState()
    }

    private func drawCardFastener(in ctx: CGContext, localRect: CGRect) {
        switch style {
        case .twistedHemp:
            // 迷你哑光深灰弹簧夹
            let clipRect = CGRect(x: -9, y: localRect.minY - 7, width: 18, height: 11)
            let path = CGPath(roundedRect: clipRect, cornerWidth: 2.5, cornerHeight: 2.5, transform: nil)
            ctx.addPath(path)
            ctx.setFillColor(NSColor(white: 0.16, alpha: 0.96).cgColor)
            ctx.fillPath()
            ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.26).cgColor)
            ctx.setLineWidth(0.7)
            ctx.addPath(path)
            ctx.strokePath()
        case .leicaParacord:
            // 徕卡黑红线金属夹
            let clipRect = CGRect(x: -10, y: localRect.minY - 7, width: 20, height: 11)
            let path = CGPath(roundedRect: clipRect, cornerWidth: 2.5, cornerHeight: 2.5, transform: nil)
            ctx.addPath(path)
            ctx.setFillColor(NSColor(red: 0.10, green: 0.11, blue: 0.13, alpha: 0.98).cgColor)
            ctx.fillPath()
            ctx.setFillColor(NSColor(red: 0.88, green: 0.22, blue: 0.19, alpha: 0.95).cgColor)
            ctx.fill(CGRect(x: -6, y: localRect.minY - 2.2, width: 12, height: 1.5))
        case .twinCord:
            // 左右双银色小边扣
            for sx in [localRect.minX + 8, localRect.maxX - 15] {
                let clasp = CGRect(x: sx, y: localRect.minY - 4, width: 7, height: 8)
                let path = CGPath(roundedRect: clasp, cornerWidth: 2, cornerHeight: 2, transform: nil)
                ctx.addPath(path)
                ctx.setFillColor(NSColor(white: 0.82, alpha: 0.92).cgColor)
                ctx.fillPath()
                ctx.setStrokeColor(NSColor.black.withAlphaComponent(0.35).cgColor)
                ctx.setLineWidth(0.6)
                ctx.addPath(path)
                ctx.strokePath()
            }
        case .wovenStrap:
            // 哑光铝制背扣耳朵
            let lug = CGRect(x: -14, y: localRect.minY - 5, width: 28, height: 7)
            let path = CGPath(roundedRect: lug, cornerWidth: 2, cornerHeight: 2, transform: nil)
            ctx.addPath(path)
            ctx.setFillColor(NSColor(white: 0.22, alpha: 0.96).cgColor)
            ctx.fillPath()
            ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.22).cgColor)
            ctx.setLineWidth(0.7)
            ctx.addPath(path)
            ctx.strokePath()
        case .cinemaFilm, .daylightFilm:
            break
        }
    }

    private func computeActionHits(for entry: ClipboardHistory.Entry, cardRect: CGRect) -> [ActionHit] {
        let items: [(ActionHit.Kind, CGFloat)] = [(.copy, 31), (.pin, 31), (.edit, 31), (.ocr, 31), (.delete, 31)]
        let gap: CGFloat = 3
        let totalW = items.reduce(0) { $0 + $1.1 } + gap * CGFloat(items.count - 1)
        let idealStart = cardRect.midX - totalW / 2
        var x = max(10, min(bounds.width - totalW - 10, idealStart))
        let y = cardRect.maxY - 25
        var result: [ActionHit] = []
        for (kind, w) in items {
            result.append(ActionHit(kind: kind, entry: entry, rect: CGRect(x: x, y: y, width: w, height: 22)))
            x += w + gap
        }
        return result
    }

    private func drawHoverActionBar(in ctx: CGContext, geom: SlotGeometry, alpha: CGFloat) {
        guard let first = geom.actionHits.first, let last = geom.actionHits.last else { return }
        ctx.saveGState()
        ctx.setAlpha(alpha)

        let pillRect = CGRect(
            x: first.rect.minX - 4,
            y: first.rect.minY - 3,
            width: last.rect.maxX - first.rect.minX + 8,
            height: 28
        )
        let pillPath = CGPath(roundedRect: pillRect, cornerWidth: 9, cornerHeight: 9, transform: nil)
        ctx.setShadow(offset: CGSize(width: 0, height: 4), blur: 10, color: NSColor.black.withAlphaComponent(0.42).cgColor)
        ctx.addPath(pillPath)
        ctx.setFillColor(NSColor(white: 0.09, alpha: 0.88).cgColor)
        ctx.fillPath()
        ctx.setShadow(offset: .zero, blur: 0, color: nil)

        ctx.addPath(pillPath)
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.20).cgColor)
        ctx.setLineWidth(0.8)
        ctx.strokePath()

        for hit in geom.actionHits {
            let isHot = (hoveredSlotIndex == geom.index && hoveredAction == hit.kind)
            if isHot {
                let bg = CGPath(roundedRect: hit.rect, cornerWidth: 6, cornerHeight: 6, transform: nil)
                ctx.addPath(bg)
                if hit.kind == .delete {
                    ctx.setFillColor(NSColor(srgbRed: 0.78, green: 0.17, blue: 0.21, alpha: 1).cgColor)
                } else {
                    ctx.setFillColor(NSColor(red: 0.42, green: 0.50, blue: 1.0, alpha: 0.88).cgColor)
                }
                ctx.fillPath()
            }
            let title: String
            switch hit.kind {
            case .delete: title = "删除"
            case .copy: title = "复制"
            case .pin: title = "贴图"
            case .edit: title = "编辑"
            case .ocr: title = "取字"
            }
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 10.2, weight: .semibold),
                .foregroundColor: hit.kind == .delete && !isHot
                    ? NSColor(srgbRed: 1, green: 0.65, blue: 0.62, alpha: 1)
                    : NSColor.white.withAlphaComponent(isHot ? 1.0 : 0.90)
            ]
            let size = (title as NSString).size(withAttributes: attrs)
            let pt = CGPoint(x: hit.rect.midX - size.width / 2, y: hit.rect.midY - size.height / 2)
            (title as NSString).draw(at: pt, withAttributes: attrs)
        }

        ctx.restoreGState()
    }

    private func drawEmptyCard(in ctx: CGContext, cx: CGFloat, currentLength: CGFloat) {
        let y = min(currentLength - 122, 36)
        guard y > 20 else { return }
        let rect = CGRect(x: cx - 78, y: y, width: 156, height: 106)
        let path = CGPath(roundedRect: rect, cornerWidth: 11, cornerHeight: 11, transform: nil)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: 6), blur: 14, color: NSColor.black.withAlphaComponent(0.32).cgColor)
        ctx.addPath(path)
        ctx.setFillColor(NSColor(white: isDark ? 0.13 : 0.96, alpha: 0.95).cgColor)
        ctx.fillPath()
        ctx.setShadow(offset: .zero, blur: 0, color: nil)
        ctx.addPath(path)
        ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.18).cgColor)
        ctx.setLineWidth(1)
        ctx.strokePath()

        let titleAttrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 12, weight: .semibold),
            .foregroundColor: isDark ? NSColor.white : NSColor.black
        ]
        let subAttrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 10.5),
            .foregroundColor: NSColor.secondaryLabelColor
        ]
        let t = "暂无最近截图" as NSString
        let ts = t.size(withAttributes: titleAttrs)
        t.draw(at: CGPoint(x: rect.midX - ts.width / 2, y: rect.minY + 18), withAttributes: titleAttrs)

        let s = "截图后自动挂在绳上" as NSString
        let ss = s.size(withAttributes: subAttrs)
        s.draw(at: CGPoint(x: rect.midX - ss.width / 2, y: rect.minY + 38), withAttributes: subAttrs)

        let btnRect = CGRect(x: rect.midX - 42, y: rect.maxY - 36, width: 84, height: 24)
        emptyButtonRect = btnRect
        let btnPath = CGPath(roundedRect: btnRect, cornerWidth: 7, cornerHeight: 7, transform: nil)
        ctx.addPath(btnPath)
        ctx.setFillColor(NSColor(red: 0.37, green: 0.45, blue: 0.96, alpha: hoveredEmptyButton ? 1.0 : 0.88).cgColor)
        ctx.fillPath()

        let bAttrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 11, weight: .semibold),
            .foregroundColor: NSColor.white
        ]
        let bt = "立即截图" as NSString
        let bs = bt.size(withAttributes: bAttrs)
        bt.draw(at: CGPoint(x: btnRect.midX - bs.width / 2, y: btnRect.midY - bs.height / 2), withAttributes: bAttrs)
        ctx.restoreGState()
    }

    // MARK: 底部绳结 / 拉环与画廊工具栏

    private func drawBottomHandleAndControls(in ctx: CGContext, cx: CGFloat, bottomY: CGFloat) {
        ctx.saveGState()
        switch style {
        case .twistedHemp:
            // 拟真绳结 + 散开流苏
            let knotRect = CGRect(x: cx - 10, y: bottomY - 4, width: 20, height: 15)
            handleRect = knotRect.insetBy(dx: -8, dy: -4)
            ctx.setShadow(offset: CGSize(width: 0, height: 3), blur: 6, color: NSColor.black.withAlphaComponent(0.38).cgColor)
            let knotPath = CGPath(roundedRect: knotRect, cornerWidth: 7, cornerHeight: 7, transform: nil)
            ctx.addPath(knotPath)
            ctx.setFillColor(NSColor(red: 0.72, green: 0.58, blue: 0.40, alpha: 1).cgColor)
            ctx.fillPath()
            ctx.setShadow(offset: .zero, blur: 0, color: nil)
            ctx.setStrokeColor(NSColor(red: 0.34, green: 0.24, blue: 0.14, alpha: 0.8).cgColor)
            ctx.setLineWidth(1.4)
            ctx.move(to: CGPoint(x: cx - 7, y: bottomY + 1))
            ctx.addLine(to: CGPoint(x: cx + 7, y: bottomY + 6))
            ctx.strokePath()
            // 散开麻绳流苏
            for i in -3...3 {
                let spread = CGFloat(i) * 2.5
                ctx.setStrokeColor(NSColor(red: 0.78, green: 0.65, blue: 0.47, alpha: 0.85).cgColor)
                ctx.setLineWidth(1.2)
                ctx.move(to: CGPoint(x: cx + CGFloat(i) * 0.9, y: bottomY + 10))
                ctx.addLine(to: CGPoint(x: cx + spread, y: bottomY + 23 + CGFloat(abs(i) % 2) * 3))
                ctx.strokePath()
            }

        case .leicaParacord:
            // 深钛金压扣 + 徕卡红环
            let ferrule = CGRect(x: cx - 8, y: bottomY - 2, width: 16, height: 22)
            handleRect = ferrule.insetBy(dx: -8, dy: -4)
            let path = CGPath(roundedRect: ferrule, cornerWidth: 5, cornerHeight: 5, transform: nil)
            ctx.setShadow(offset: CGSize(width: 0, height: 3), blur: 6, color: NSColor.black.withAlphaComponent(0.45).cgColor)
            ctx.addPath(path)
            ctx.setFillColor(NSColor(red: 0.17, green: 0.19, blue: 0.22, alpha: 1).cgColor)
            ctx.fillPath()
            ctx.setShadow(offset: .zero, blur: 0, color: nil)
            ctx.setFillColor(NSColor(red: 0.88, green: 0.22, blue: 0.18, alpha: 1).cgColor)
            ctx.fill(CGRect(x: cx - 8, y: bottomY + 5, width: 16, height: 2.4))

        case .twinCord:
            // 金属横杆拉柄
            let bar = CGRect(x: cx - 68, y: bottomY - 2, width: 136, height: 8)
            handleRect = bar.insetBy(dx: -4, dy: -6)
            let path = CGPath(roundedRect: bar, cornerWidth: 4, cornerHeight: 4, transform: nil)
            ctx.setShadow(offset: CGSize(width: 0, height: 3), blur: 6, color: NSColor.black.withAlphaComponent(0.35).cgColor)
            ctx.addPath(path)
            ctx.setFillColor(NSColor(white: isDark ? 0.34 : 0.78, alpha: 0.96).cgColor)
            ctx.fillPath()

        case .wovenStrap:
            // Peak Design 标志性红圈圆盘快拆扣
            let disc = CGRect(x: cx - 14, y: bottomY - 4, width: 28, height: 28)
            handleRect = disc.insetBy(dx: -6, dy: -4)
            ctx.setShadow(offset: CGSize(width: 0, height: 4), blur: 8, color: NSColor.black.withAlphaComponent(0.45).cgColor)
            ctx.setFillColor(NSColor(white: 0.14, alpha: 1).cgColor)
            ctx.fillEllipse(in: disc)
            ctx.setShadow(offset: .zero, blur: 0, color: nil)
            ctx.setStrokeColor(NSColor(red: 0.90, green: 0.22, blue: 0.24, alpha: 0.95).cgColor)
            ctx.setLineWidth(2.4)
            ctx.strokeEllipse(in: disc.insetBy(dx: 2.5, dy: 2.5))

        case .cinemaFilm, .daylightFilm:
            // 35MM 胶片拉片（暗房黑金 / 日光霜白）
            let isLight = style == .daylightFilm
            let pill = CGRect(x: cx - 32, y: bottomY - 4, width: 64, height: 20)
            handleRect = pill.insetBy(dx: -4, dy: -4)
            let path = CGPath(roundedRect: pill, cornerWidth: 10, cornerHeight: 10, transform: nil)
            ctx.addPath(path)
            ctx.setFillColor((isLight
                ? NSColor(red: 0.99, green: 0.99, blue: 1.0, alpha: 0.96)
                : NSColor(white: 0.12, alpha: 0.94)).cgColor)
            ctx.fillPath()
            ctx.setStrokeColor((isLight
                ? NSColor(red: 0.06, green: 0.09, blue: 0.16, alpha: 0.16)
                : NSColor(red: 0.98, green: 0.72, blue: 0.28, alpha: 0.65)).cgColor)
            ctx.setLineWidth(1)
            ctx.addPath(path)
            ctx.strokePath()
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedSystemFont(ofSize: 9.5, weight: .bold),
                .foregroundColor: isLight
                    ? NSColor(red: 0.24, green: 0.27, blue: 0.34, alpha: 0.95)
                    : NSColor(red: 0.98, green: 0.72, blue: 0.28, alpha: 0.95)
            ]
            let txt = "35MM" as NSString
            let sz = txt.size(withAttributes: attrs)
            txt.draw(at: CGPoint(x: pill.midX - sz.width / 2, y: pill.midY - sz.height / 2), withAttributes: attrs)
        }

        stylePillRect = .zero
        countPillRect = .zero
        edgePillRect = .zero
        clearPillRect = .zero
        // 命中区连通绳结和工具栏，中间的留白也保持展开。
        let trayY = min(bounds.height - 54, bottomY + 33)
        let zone = CGRect(x: cx - 94, y: handleRect.minY, width: 188, height: trayY + 50 - handleRect.minY)
        if zone != footerZone, footerHovered, let window, !zone.contains(convert(window.mouseLocationOutsideOfEventStream, from: nil)) {
            footerHovered = false
            startAnimationLoop()
        }
        footerZone = zone
        // 透明窗口中完全透明的像素会穿透，保留一个色阶让绳结下方也能响应悬停。
        ctx.saveGState()
        ctx.setBlendMode(.destinationOver)
        ctx.setFillColor(NSColor.black.withAlphaComponent(1 / 255).cgColor)
        ctx.fill(footerZone)
        ctx.restoreGState()
        let alpha = min(1, max(0, (dropProgress - 0.5) * 2)) * (isDraggingHandle ? 1 : footerProgress)
        guard alpha > 0.02 else { ctx.restoreGState(); return }
        ctx.setAlpha(alpha)
        let width: CGFloat = isDraggingHandle ? 126 : 176
        let tray = CGRect(x: cx - width / 2, y: trayY, width: width, height: 44)
        let ink = NSColor(white: isDark ? 0.94 : 0.20, alpha: 1)
        let accent = isDark ? NSColor(srgbRed: 0.72, green: 0.78, blue: 1, alpha: 1)
                            : NSColor(srgbRed: 0.24, green: 0.33, blue: 0.78, alpha: 1)
        let path = CGPath(roundedRect: tray, cornerWidth: 15, cornerHeight: 15, transform: nil)
        ctx.setShadow(offset: CGSize(width: 0, height: 3), blur: 9, color: NSColor.black.withAlphaComponent(0.20).cgColor)
        ctx.setFillColor(NSColor(white: isDark ? 0.14 : 0.99, alpha: 0.97).cgColor)
        ctx.addPath(path)
        ctx.fillPath()
        ctx.setShadow(offset: .zero, blur: 0, color: nil)
        ctx.addPath(path)
        ctx.setStrokeColor(ink.withAlphaComponent(0.15).cgColor)
        ctx.setLineWidth(0.8)
        ctx.strokePath()

        func button(_ x: CGFloat, _ w: CGFloat, hot: Bool, tint: NSColor? = nil) -> CGRect {
            let rect = CGRect(x: tray.minX + x, y: tray.minY + 6, width: w, height: 32)
            if let color = tint ?? (hot ? ink : nil) {
                ctx.setFillColor(color.withAlphaComponent(hot ? 0.17 : 0.10).cgColor)
                ctx.addPath(CGPath(roundedRect: rect, cornerWidth: 9, cornerHeight: 9, transform: nil))
                ctx.fillPath()
            }
            return rect
        }
        func label(_ text: String, in rect: CGRect, color: NSColor) {
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 12, weight: .semibold), .foregroundColor: color
            ]
            let size = text.size(withAttributes: attrs)
            text.draw(at: CGPoint(x: rect.midX - size.width / 2, y: rect.midY - size.height / 2), withAttributes: attrs)
        }
        func icon(_ name: String, in rect: CGRect, color: NSColor) {
            let config = NSImage.SymbolConfiguration(pointSize: 15, weight: .medium)
                .applying(.init(paletteColors: [color]))
            guard let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?
                .withSymbolConfiguration(config) else { return }
            let target = CGRect(x: rect.midX - image.size.width / 2, y: rect.midY - image.size.height / 2,
                                width: image.size.width, height: image.size.height)
            image.draw(in: target, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        }

        if isDraggingHandle {
            label("最多展示 \(maxItems) 张", in: tray, color: accent)
        } else if confirmClearUnpinned {
            stylePillRect = button(6, 48, hot: hoveredStylePill)
            clearPillRect = button(58, 112, hot: hoveredClearPill, tint: .systemRed)
            label("取消", in: stylePillRect, color: ink)
            let danger = isDark ? NSColor(srgbRed: 1, green: 0.62, blue: 0.60, alpha: 1)
                                : NSColor(srgbRed: 0.73, green: 0.15, blue: 0.18, alpha: 1)
            label("清空未钉住的图片", in: clearPillRect, color: danger)
        } else {
            stylePillRect = button(6, 34, hot: hoveredStylePill)
            countPillRect = button(42, 52, hot: hoveredCountPill, tint: accent)
            edgePillRect = button(96, 34, hot: hoveredEdgePill)
            icon("paintpalette", in: stylePillRect, color: ink)
            label("\(maxItems) 张", in: countPillRect, color: accent)
            icon(edge == .right ? "arrow.left.to.line" : "arrow.right.to.line", in: edgePillRect, color: ink)
            ctx.setFillColor(ink.withAlphaComponent(0.16).cgColor)
            ctx.fill(CGRect(x: tray.minX + 133, y: tray.midY - 9, width: 1, height: 18))
            let clear = button(136, 34, hot: hoveredClearPill, tint: hoveredClearPill ? .systemRed : nil)
            if !entries.isEmpty { clearPillRect = clear }
            icon("trash", in: clear, color: entries.isEmpty ? ink.withAlphaComponent(0.28) : hoveredClearPill ? .systemRed : ink)
        }
        if !confirmClearUnpinned && (!footerHovered || alpha < 0.5) {
            stylePillRect = .zero
            countPillRect = .zero
            edgePillRect = .zero
            clearPillRect = .zero
        }
        ctx.restoreGState()
    }
}
