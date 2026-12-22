import AppKit
import QuartzCore
import TapSnapActionsBar
import TapSnapCore
import TapSnapConfig
import TapSnapPalette
import TapSnapPrivacy
import TapSnapTheme
import TapSnapUI
import SwiftUI

/// 编辑画布。
///
/// 滚动画布统一显示底图和标注，交互按文档坐标处理。
struct EditCanvasView: View {
    static let canvasPadding: CGFloat = 6
    private static let zoomControlsWidth: CGFloat = 94

    @ObservedObject var controller: EditController
    @ObservedObject private var config: ConfigStore
    @ObservedObject private var privacy: PrivacyEditing
    @State private var openStyle: ActionKind?
    @State private var zoomPercent = 100

    init(controller: EditController) {
        self.controller = controller
        self.config = controller.environment.config
        self.privacy = controller.privacy
    }

    var body: some View {
        let theme: Theme = config.settings.appearance.useDarkTheme ? .dark : .light
        GeometryReader { proxy in
            VStack(spacing: 0) {
                if controller.isCropping {
                    HStack {
                        Picker("裁剪比例", selection: $controller.cropAspect) {
                            ForEach(EditController.CropAspect.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                        }.pickerStyle(.menu).fixedSize()
                        Button("去除底部留白") { controller.trimBottomMargin() }
                    }.padding(.vertical, 3)
                }
                if privacy.phase != .idle {
                    PrivacyStatusView(controller: controller, privacy: privacy, theme: theme, locate: { rect in
                        controller.canvasViewport?.canvas.scrollToFinding(rect)
                    })
                }
                EditorCanvas(controller: controller, onCanvasPress: { openStyle = nil }, onZoom: { zoomPercent = $0 })
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding(Self.canvasPadding)
                    .background(RGBAColor(rgb: theme.isDark ? 0x191b20 : 0xdde1e7).color)
                HStack(spacing: 0) {
                    toolbar(theme, width: max(1, proxy.size.width - Self.zoomControlsWidth - 8))
                        .frame(maxWidth: .infinity)
                    zoomControls(theme)
                }
                .padding(.trailing, 8)
                .overlay(alignment: .top) {
                    Rectangle().fill(theme.token(.foreground).opacity(0.12))
                        .frame(height: 1)
                        .allowsHitTesting(false)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .background(Self.chromeColor(for: theme).color)
        .onChange(of: theme.isDark) { _, _ in controller.updateWindowAppearance() }
        .onChange(of: controller.selectedTool) { _, tool in
            if openStyle != tool { openStyle = nil }
        }
        .sheet(item: $controller.imageOutput) { request in
            EditorImageOutputView(controller: controller, request: request)
        }
    }

    private func toolbar(_ theme: Theme, width: CGFloat) -> some View {
        ActionsBarView(
            theme: theme,
            model: ActionsBarModel(overflow: [.exportImage, .combineImages] + ActionsBarModel.defaultOverflow),
            style: config.settings.capture.selectionToolbarStyle,
            presentation: .embedded,
            selectedTool: controller.activeItemKind.flatMap(EditItemFactory.action(for:)) ?? controller.selectedTool,
            canUndo: controller.canUndo,
            canRedo: controller.canRedo,
            openStyle: $openStyle,
            annotationOptions: { action in
                if action == .privacy {
                    return AnyView(PrivacyToolPanel(controller: controller, privacy: privacy))
                }
                return AnyView(EditStylePanel(controller: controller, theme: theme, action: action).id(action))
            },
            availableWidth: width,
            confirmationTitle: controller.confirmationTitle,
            isOutputBlocked: privacy.blocksOutput,
            toolTip: { ActionsBarModel().toolTip(for: $0, config: config) }
        ) { controller.perform($0) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("标注工具栏")
        .accessibilityIdentifier("editor-toolbar")
    }

    static func chromeColor(for theme: Theme) -> RGBAColor {
        RGBAColor(rgb: theme.isDark ? 0x24262b : 0xeceef2)
    }

    private func zoomControls(_ theme: Theme) -> some View {
        let fitTitle: String
        switch controller.longShotDirection {
        case .down: fitTitle = "适合宽度"
        case .right: fitTitle = "适合高度"
        case nil: fitTitle = "适合窗口"
        }
        let percent = zoomPercent == 0 ? "<1%" : "\(zoomPercent)%"
        let step = EditorCanvasViewport.zoomStep
        return HStack(spacing: 0) {
            Button { controller.canvasViewport?.zoom(by: 1 / step) } label: {
                Image(systemName: "minus").frame(width: 24, height: 28)
            }
            .accessibilityLabel("缩小画布")
            .help(OperationShortcut.zoomOut.displayTitle(in: config.settings))
            Button { controller.canvasViewport?.fitImage() } label: {
                Text(percent)
                    .font(.system(size: 11, weight: .medium).monospacedDigit())
                    .frame(width: 42, height: 28)
            }
            .accessibilityLabel(fitTitle)
            .accessibilityValue(percent)
            .help(OperationShortcut.fitImage.displayTitle(in: config.settings, title: fitTitle))
            Button { controller.canvasViewport?.zoom(by: step) } label: {
                Image(systemName: "plus").frame(width: 24, height: 28)
            }
            .accessibilityLabel("放大画布")
            .help(OperationShortcut.zoomIn.displayTitle(in: config.settings))
        }
        .buttonStyle(.borderless)
        .foregroundStyle(theme.token(.foreground))
        .frame(width: Self.zoomControlsWidth)
    }
}

/// 原位无边框直编画布：直接在原图 1:1 位置标注，不额外加标题栏与灰底外框。
struct EditInPlaceCanvasView: View {
    @ObservedObject var controller: EditController
    @ObservedObject private var config: ConfigStore

    init(controller: EditController) {
        self.controller = controller
        self.config = controller.environment.config
    }

    var body: some View {
        let theme: Theme = config.settings.appearance.useDarkTheme ? .dark : .light
        EditorCanvas(controller: controller, onCanvasPress: {
            if controller.openFloatingStyle != nil { controller.openFloatingStyle = nil }
        }, onZoom: { _ in })
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityHint("拖动空白处移动截图。标注时按住空格键也可拖动截图。")
            .overlay {
                Rectangle()
                    .strokeBorder(theme.token(.ring).opacity(0.88), lineWidth: 1.5)
                    .allowsHitTesting(false)
            }
            .onChange(of: theme.isDark) { _, _ in controller.updateWindowAppearance() }
            .sheet(item: $controller.imageOutput) { request in
                EditorImageOutputView(controller: controller, request: request)
            }
    }
}

/// 原位直编的独立悬浮工具条：紧贴选区下方（空间不足自动翻到上方），沿用选区栏同款浮岛风格。
struct EditInPlaceToolbarView: View {
    private static let toolbarModel = ActionsBarModel(overflow: [.exportImage, .combineImages] + ActionsBarModel.defaultOverflow)
    private static let gripWidth: CGFloat = 26

    @ObservedObject var controller: EditController
    @ObservedObject private var config: ConfigStore
    @ObservedObject private var privacy: PrivacyEditing
    let onMeasuredSize: (CGSize) -> Void

    @State private var isMinimalExpanded = false

    init(controller: EditController, onMeasuredSize: @escaping (CGSize) -> Void) {
        self.controller = controller
        self.config = controller.environment.config
        self.privacy = controller.privacy
        self.onMeasuredSize = onMeasuredSize
    }

    static func initialContentSize(for controller: EditController, maxWidth: CGFloat) -> CGSize {
        let style = controller.environment.config.settings.capture.selectionToolbarStyle
        let layout = Self.toolbarModel.layout(availableWidth: maxWidth - gripWidth, style: style)
        var height = layout.height
        if controller.privacy.phase != .idle {
            height += PrivacyStatusView.height + 6
        }
        if controller.isCropping {
            height += 32 + 6
        }
        return CGSize(width: max(layout.width + gripWidth, controller.privacy.phase == .idle ? 0 : 320), height: height)
    }

    var body: some View {
        let theme: Theme = config.settings.appearance.useDarkTheme ? .dark : .light
        let style = config.settings.capture.selectionToolbarStyle
        let availableWidth = controller.inPlaceToolbarWidth
        let layout = Self.toolbarModel.layout(
            availableWidth: availableWidth - Self.gripWidth,
            style: style,
            isExpanded: isMinimalExpanded
        )
        VStack(spacing: 6) {
            if controller.isCropping {
                HStack(spacing: 8) {
                    Picker("裁剪比例", selection: $controller.cropAspect) {
                        ForEach(EditController.CropAspect.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.menu)
                    .fixedSize()
                    Button("去除底部留白") { controller.trimBottomMargin() }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(theme.token(.popover).opacity(0.92))
                )
                .overlay {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(theme.token(.border).opacity(0.85), lineWidth: 1)
                }
            }

            if privacy.phase != .idle {
                PrivacyStatusView(controller: controller, privacy: privacy, theme: theme, locate: { rect in
                    controller.canvasViewport?.canvas.scrollToFinding(rect)
                })
                .frame(minWidth: min(availableWidth, max(320, layout.width + Self.gripWidth)))
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(theme.token(.popover).opacity(0.94))
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(theme.token(.border).opacity(0.85), lineWidth: 1)
                }
            }

            ActionsBarView(
                theme: theme,
                model: Self.toolbarModel,
                style: style,
                presentation: .floating,
                selectedTool: controller.activeItemKind.flatMap(EditItemFactory.action(for:)) ?? controller.selectedTool,
                canUndo: controller.canUndo,
                canRedo: controller.canRedo,
                openStyle: $controller.openFloatingStyle,
                annotationOptions: { action in
                    if action == .privacy {
                        return AnyView(PrivacyToolPanel(controller: controller, privacy: privacy))
                    }
                    return AnyView(EditStylePanel(controller: controller, theme: theme, action: action).id(action))
                },
                availableWidth: availableWidth,
                resolvedLayout: layout,
                confirmationTitle: controller.confirmationTitle,
                isOutputBlocked: privacy.blocksOutput,
                isExpanded: isMinimalExpanded,
                onToggleExpand: { isMinimalExpanded.toggle() },
                toolTip: { ActionsBarModel().toolTip(for: $0, config: config) }
            ) { controller.perform($0) }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("标注工具栏")
            .accessibilityIdentifier("editor-toolbar")
            .padding(.leading, Self.gripWidth)
            .overlay(alignment: .leading) {
                EditorToolbarGrip(controller: controller)
                    .frame(width: Self.gripWidth - 4, height: min(36, layout.height))
                    .background(theme.token(.popover), in: Capsule())
                    .overlay { Capsule().strokeBorder(theme.token(.border), lineWidth: 1).allowsHitTesting(false) }
                    .accessibilityLabel("移动标注工具栏")
                    .help("拖动以移动标注工具栏")
            }
        }
        .fixedSize()
        .background {
            GeometryReader { proxy in
                Color.clear.preference(key: InPlaceToolbarSizeKey.self, value: proxy.size)
            }
        }
        .onPreferenceChange(InPlaceToolbarSizeKey.self) { size in
            guard size.width > 10, size.height > 10 else { return }
            DispatchQueue.main.async { onMeasuredSize(size) }
        }
        .padding(EditController.floatingToolbarShadowPadding)
        .onChange(of: controller.selectedTool) { _, tool in
            if controller.openFloatingStyle != tool { controller.openFloatingStyle = nil }
        }
    }
}

private struct EditorToolbarGrip: NSViewRepresentable {
    let controller: EditController

    func makeNSView(context: Context) -> GripView { GripView() }
    func updateNSView(_ view: GripView, context: Context) { view.controller = controller }

    final class GripView: NSView {
        weak var controller: EditController?
        private var anchor: CGPoint?

        override var mouseDownCanMoveWindow: Bool { false }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }

        override func draw(_ dirtyRect: NSRect) {
            NSColor.secondaryLabelColor.setFill()
            for x in [-2.5, 2.5] {
                for y in [-5.0, 0, 5] {
                    NSBezierPath(ovalIn: CGRect(x: bounds.midX + x - 1.25, y: bounds.midY + y - 1.25,
                                                width: 2.5, height: 2.5)).fill()
                }
            }
        }

        override func mouseDown(with event: NSEvent) {
            controller?.openFloatingStyle = nil
            anchor = event.locationInWindow
        }

        override func mouseDragged(with event: NSEvent) {
            guard let anchor, let window else { return }
            let pointer = window.convertPoint(toScreen: event.locationInWindow)
            NSCursor.closedHand.set()
            controller?.moveFloatingToolbar(to: CGPoint(x: pointer.x - anchor.x, y: pointer.y - anchor.y))
        }

        override func mouseUp(with event: NSEvent) {
            anchor = nil
            NSCursor.openHand.set()
        }
    }
}

private struct InPlaceToolbarSizeKey: PreferenceKey {
    static let defaultValue: CGSize = .zero
    static func reduce(value: inout CGSize, nextValue: () -> CGSize) {
        let next = nextValue()
        if next.width > 0, next.height > 0 { value = next }
    }
}

private struct EditorCanvas: NSViewRepresentable {
    @ObservedObject var controller: EditController
    let onCanvasPress: () -> Void
    let onZoom: (Int) -> Void

    func makeNSView(context: Context) -> EditorCanvasViewport {
        let view = EditorCanvasViewport(controller: controller, onCanvasPress: onCanvasPress)
        view.onZoom = { percent in
            // 布局也会改变适合窗口的比例，等这一轮 SwiftUI 更新完成后再更新按钮。
            DispatchQueue.main.async { onZoom(percent) }
        }
        controller.canvasViewport = view
        return view
    }

    func updateNSView(_ view: EditorCanvasViewport, context: Context) {
        view.canvas.refreshEditor()
    }
}

final class EditorCanvasViewport: NSScrollView {
    static let zoomStep: CGFloat = 1.25

    let canvas = LongShotPreviewView()
    var onZoom: ((Int) -> Void)?
    private let imageSize: CGSize
    private let imageScale: CGFloat
    private let direction: LongShotDirection?
    private var layoutSize: CGSize = .zero
    private var imageLayout: CanvasLayout?
    private var manualScale: CGFloat?
    private var lastPercent: Int?

    init(controller: EditController, onCanvasPress: @escaping () -> Void) {
        imageSize = controller.document.canvasSize
        imageScale = controller.document.scale
        direction = controller.longShotDirection
        super.init(frame: .zero)
        borderType = .noBorder
        scrollerStyle = .overlay
        autohidesScrollers = true
        drawsBackground = false
        canvas.editorImageRect = .zero
        canvas.image = controller.document.baseImage
        canvas.installEditor(controller, onCanvasPress: onCanvasPress)
        documentView = canvas
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func layout() {
        super.layout()
        guard contentView.bounds.size != layoutSize else { return }
        let oldAnchor = anchor(in: layoutSize, atStart: direction != nil && manualScale == nil)
        let point = imageLayout?.documentPoint(for: offset(oldAnchor, by: contentView.bounds.origin))
        applyLayout(keeping: point, at: anchor(in: contentView.bounds.size, atStart: direction != nil && manualScale == nil))
    }

    func zoom(by factor: CGFloat, at location: CGPoint? = nil) {
        layoutSubtreeIfNeeded()
        guard let imageLayout else { return }
        let fit = CanvasLayout(canvas: imageSize, in: layoutSize, direction: direction).scale
        let scale = min(max(8, fit), max(min(0.1, fit), imageLayout.scale * factor))
        guard scale != imageLayout.scale else { return }
        let target = location ?? anchor(in: layoutSize)
        let point = imageLayout.documentPoint(for: offset(target, by: contentView.bounds.origin))
        manualScale = scale
        applyLayout(keeping: point, at: target)
    }

    func fitImage() {
        let top = anchor(in: layoutSize, atStart: true)
        let point = direction != nil ? imageLayout?.documentPoint(for: offset(top, by: contentView.bounds.origin)) : nil
        manualScale = nil
        applyLayout(keeping: point, at: top)
    }

    override func scrollWheel(with event: NSEvent) {
        guard event.modifierFlags.contains(.command) else { super.scrollWheel(with: event); return }
        guard event.scrollingDeltaY != 0, event.momentumPhase.isEmpty else { return }
        let step = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY / 20 : event.scrollingDeltaY
        zoom(by: pow(Self.zoomStep, min(3, max(-3, step))), at: viewportPoint(for: event))
    }

    override func magnify(with event: NSEvent) {
        zoom(by: 1 + event.magnification, at: viewportPoint(for: event))
    }

    private func viewportPoint(for event: NSEvent) -> CGPoint {
        let point = contentView.convert(event.locationInWindow, from: nil)
        return CGPoint(x: point.x - contentView.bounds.minX, y: point.y - contentView.bounds.minY)
    }

    private func applyLayout(keeping point: CGPoint?, at target: CGPoint) {
        let size = contentView.bounds.size
        guard size.width > 0, size.height > 0 else { return }
        layoutSize = size
        let next = CanvasLayout(canvas: imageSize, in: size, zoom: manualScale, direction: direction)
        imageLayout = next
        canvas.displayScale = next.scale / imageScale
        canvas.editorImageRect = CGRect(origin: next.origin, size: next.fitted)
        let extent = CGSize(width: max(size.width, next.fitted.width), height: max(size.height, next.fitted.height))
        canvas.setFrameSize(extent)
        let scrollsHorizontally = extent.width > size.width + 0.01
        let scrollsVertically = extent.height > size.height + 0.01
        if hasHorizontalScroller != scrollsHorizontally { hasHorizontalScroller = scrollsHorizontally }
        if hasVerticalScroller != scrollsVertically { hasVerticalScroller = scrollsVertically }
        let proposed = point.map { CGPoint(x: next.origin.x + $0.x * next.scale - target.x,
                                          y: next.origin.y + $0.y * next.scale - target.y) } ?? .zero
        contentView.scroll(to: CGPoint(x: min(max(0, proposed.x), extent.width - size.width),
                                       y: min(max(0, proposed.y), extent.height - size.height)))
        reflectScrolledClipView(contentView)
        canvas.needsDisplay = true
        canvas.refreshEditor()
        let percent = Int((next.scale * 100).rounded())
        if percent != lastPercent {
            lastPercent = percent
            onZoom?(percent)
        }
    }

    private func anchor(in size: CGSize, atStart: Bool = false) -> CGPoint {
        CGPoint(x: atStart && direction == .right ? 0 : size.width / 2,
                y: atStart && direction == .down ? 0 : size.height / 2)
    }

    private func offset(_ point: CGPoint, by origin: CGPoint) -> CGPoint {
        CGPoint(x: point.x + origin.x, y: point.y + origin.y)
    }
}

/// 画布上「图片实际占多大、从哪开始」的换算。
struct CanvasLayout {
    let scale: CGFloat
    let origin: CGPoint
    let fitted: CGSize

    init(canvas: CGSize, in size: CGSize, zoom: CGFloat? = nil, direction: LongShotDirection? = nil) {
        guard canvas.width > 0, canvas.height > 0, size.width > 0, size.height > 0 else {
            scale = 1
            origin = .zero
            fitted = .zero
            return
        }
        let widthFit = size.width / canvas.width
        let heightFit = size.height / canvas.height
        let fit: CGFloat
        switch direction {
        case .down: fit = widthFit
        case .right: fit = heightFit
        case nil: fit = min(widthFit, heightFit)
        }
        let factor = zoom ?? fit
        scale = factor
        fitted = CGSize(width: canvas.width * factor, height: canvas.height * factor)
        origin = CGPoint(x: direction == .right ? 0 : max(0, (size.width - fitted.width) / 2),
                         y: direction == .down ? 0 : max(0, (size.height - fitted.height) / 2))
    }

    /// 视图坐标 -> 文档坐标。
    func documentPoint(for point: CGPoint) -> CGPoint {
        guard scale > 0 else { return point }
        return CGPoint(x: (point.x - origin.x) / scale, y: (point.y - origin.y) / scale)
    }
}

/// 画标注、处理鼠标。
///
/// 坐标约定和 `EditDocument.render()` 完全一致：原点左上、y 向下、单位点。
final class EditItemLayerView: NSView {
    weak var controller: EditController?
    var onCanvasPress: (() -> Void)?
    var displayScale: CGFloat = 1
    var scrollsDuringDrag = false

    private enum Handle: CaseIterable {
        case topLeft, top, topRight, right, bottomRight, bottom, bottomLeft, left
    }

    private enum Mode {
        case idle
        case movingCanvas(anchor: CGPoint)
        case creating(kind: EditItemKind, start: CGPoint)
        case moving(item: any EditItem, start: CGPoint, original: CGRect)
        case resizing(item: any EditItem, handle: Handle, original: CGRect, originalTextWidth: CGFloat?)
        case cropping(start: CGPoint)
        case erasing
        case polygon
        case peekingMask
    }

    private enum BadgeAction {
        case peekMask(UUID)
        case releaseMask(UUID)
        case approveSuggestion(UUID)
        case ignoreSuggestion(UUID)
    }

    private struct BadgeHitTarget {
        let pillRect: CGRect
        let maskID: UUID?
        let primaryRect: CGRect
        let primaryAction: BadgeAction
        let secondaryRect: CGRect
        let secondaryAction: BadgeAction
    }

    private var mode: Mode = .idle
    private var hoverPoint: CGPoint?
    private var hoveredMaskID: UUID?
    private var peekingMaskID: UUID?
    private var peekPressStart: Date?
    private var peekWasActiveOnDown = false
    private var badgeRevealUntil: Date?
    private var badgeRevealTimer: Timer?
    private var activeBadgeTargets: [BadgeHitTarget] = []
    private var scanBeamView: PrivacyScanBeamView?
    private var isShowingScanBeam = false
    private var sketchPoints: [CGPoint] = []
    private var polygonPoints: [CGPoint] = []
    var hasPendingPolygon: Bool { !polygonPoints.isEmpty }
    private var creatingEnd: CGPoint = .zero
    private var pointerTrackingArea: NSTrackingArea?
    private(set) var inlineTextEditor: InlineTextEditorView?
    private var inlineTextItemID: UUID?
    private var textClickMonitor: Any?
    private struct CursorState: Equatable {
        let tool: ActionKind?
        let cropping: Bool
        let style: EditItemStyle
        let scale: CGFloat
        let serialIndex: Int
        let serialFormat: SerialItem.Format
    }
    private var cursorState: CursorState?
    private(set) var annotationCursor: NSCursor = .arrow

    private static let handleSize: CGFloat = 7

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { false }
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    /// 一挂到窗口上就抢焦点，这样不用先点一下画布也能 ⌘Z / Delete。
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        window?.makeFirstResponder(self)
        window?.acceptsMouseMovedEvents = true
        updateInteractionState()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let pointerTrackingArea { removeTrackingArea(pointerTrackingArea) }
        let area = NSTrackingArea(rect: .zero,
                                  options: [.mouseEnteredAndExited, .mouseMoved, .activeInKeyWindow, .inVisibleRect],
                                  owner: self, userInfo: nil)
        addTrackingArea(area)
        pointerTrackingArea = area
    }

    override func resetCursorRects() {
        addCursorRect(visibleRect, cursor: controller?.isSpacePressed == true ? .openHand : annotationCursor)
    }

    /// 工具、颜色、缩放或撤销重做变化时，刷新当前序号光标，不修改文档。
    func updateInteractionState() {
        guard let controller else { return }
        synchronizeTextEditor()
        synchronizeScanBeam(scanning: controller.privacy.phase == .scanning)
        let state = CursorState(tool: controller.selectedTool, cropping: controller.isCropping,
                                style: controller.style, scale: displayScale,
                                serialIndex: controller.nextSerialIndex, serialFormat: controller.toolOptions.serialFormat)
        guard cursorState != state else { return }
        if cursorState?.tool != state.tool || cursorState?.cropping != state.cropping {
            cancelDraft()
        }
        cursorState = state
        if state.tool == .serialNumber, !state.cropping, state.scale > 0 {
            let side = 22 * state.scale
            let image = NSImage(size: CGSize(width: side, height: side), flipped: true) { _ in
                guard let context = NSGraphicsContext.current?.cgContext else { return false }
                context.saveGState()
                context.scaleBy(x: state.scale, y: state.scale)
                EditItemFactory.makeSerial(at: CGPoint(x: 11, y: 11), index: state.serialIndex,
                                           style: state.style, format: state.serialFormat).draw(in: context, scale: 1)
                context.restoreGState()
                return true
            }
            annotationCursor = NSCursor(image: image, hotSpot: CGPoint(x: side / 2, y: side / 2))
        } else if state.tool == .text, !state.cropping {
            annotationCursor = .iBeam
        } else {
            annotationCursor = state.tool?.isAnnotationTool == true || state.cropping ? .crosshair : .arrow
        }
        window?.invalidateCursorRects(for: self)
        needsDisplay = true
    }

    private func synchronizeTextEditor() {
        guard let controller else { return }
        guard let item = controller.textEditingItem else {
            removeTextEditor()
            return
        }
        let isNewEditor = inlineTextItemID != item.id
        if isNewEditor {
            removeTextEditor()
            let editor = InlineTextEditorView()
            editor.onTextChanged = { [weak self] text in
                guard let self else { return }
                self.controller?.updateEditingText(text)
                self.synchronizeTextEditor()
                self.needsDisplay = true
            }
            editor.onFinish = { [weak self] commit in self?.finishInlineText(commit: commit) }
            inlineTextEditor = editor
            inlineTextItemID = item.id
            addSubview(editor)
            controller.onFinishTextEditing = { [weak self, weak controller] commit in
                if let self, self.inlineTextEditor != nil { self.finishInlineText(commit: commit) }
                else { controller?.finishTextEditing(commit: commit) }
            }
            textClickMonitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { [weak self] event in
                guard let self, let editor = self.inlineTextEditor, event.window === self.window else { return event }
                let point = self.convert(event.locationInWindow, from: nil)
                // The style button/popover may temporarily take focus while editing the same text.
                if self.bounds.contains(point), !editor.frame.contains(point) { self.finishInlineText(commit: true) }
                return event
            }
        }
        inlineTextEditor?.configure(item: item, displayScale: displayScale, initial: isNewEditor)
        if isNewEditor, let editor = inlineTextEditor, let window {
            // 框选层退场时画布的 isKeyWindow 可能已为 true，但应用仍把按键发给悬浮工具栏。
            if window.isVisible, NSApp.keyWindow !== window { window.makeKey() }
            window.makeFirstResponder(editor)
        }
    }

    private func finishInlineText(commit: Bool) {
        guard let controller else { return }
        guard let editor = inlineTextEditor else { controller.finishTextEditing(commit: commit); return }
        editor.finalizeComposition(commit: commit)
        controller.finishTextEditing(commit: commit)
        removeTextEditor()
        window?.makeFirstResponder(self)
        needsDisplay = true
    }

    private func removeTextEditor() {
        if let textClickMonitor { NSEvent.removeMonitor(textClickMonitor) }
        textClickMonitor = nil
        if inlineTextEditor != nil { controller?.onFinishTextEditing = nil }
        inlineTextEditor?.removeFromSuperview()
        inlineTextEditor = nil
        inlineTextItemID = nil
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil {
            removeTextEditor()
            badgeRevealTimer?.invalidate()
            badgeRevealTimer = nil
            scanBeamView?.stop()
        }
        super.viewWillMove(toWindow: newWindow)
    }

    override func layout() {
        super.layout()
        scanBeamView?.frame = bounds
    }

    func revealPrivacyBadgesBriefly(duration: TimeInterval = 2.8) {
        badgeRevealTimer?.invalidate()
        badgeRevealUntil = Date().addingTimeInterval(duration)
        needsDisplay = true
        badgeRevealTimer = Timer.scheduledTimer(withTimeInterval: duration, repeats: false) { [weak self] _ in
            guard let self else { return }
            self.badgeRevealUntil = nil
            self.badgeRevealTimer = nil
            self.needsDisplay = true
        }
    }

    private func synchronizeScanBeam(scanning: Bool) {
        guard scanning != isShowingScanBeam else {
            if scanning { scanBeamView?.frame = bounds }
            return
        }
        isShowingScanBeam = scanning
        if scanning {
            let beam = scanBeamView ?? PrivacyScanBeamView(frame: bounds)
            beam.frame = bounds
            beam.autoresizingMask = [.width, .height]
            if beam.superview == nil { addSubview(beam) }
            scanBeamView = beam
            beam.start()
        } else {
            scanBeamView?.stopAndFadeOut { [weak self] in
                guard let self, !self.isShowingScanBeam else { return }
                self.scanBeamView?.removeFromSuperview()
                self.scanBeamView = nil
            }
        }
    }

    deinit {
        if let textClickMonitor { NSEvent.removeMonitor(textClickMonitor) }
        badgeRevealTimer?.invalidate()
    }

    private func cancelDraft() {
        if case .creating = mode { mode = .idle }
        if case .polygon = mode { mode = .idle }
        sketchPoints = []
        polygonPoints = []
        creatingEnd = .zero
        needsDisplay = true
    }

    // MARK: - 鼠标

    override func mouseDown(with event: NSEvent) {
        guard let controller else { return }
        onCanvasPress?()
        updateInteractionState()
        let wasEditingText = inlineTextEditor != nil
        if wasEditingText { finishInlineText(commit: true) }
        window?.makeFirstResponder(self)
        let point = docPoint(event)
        hoverPoint = point

        if let action = badgeAction(at: point) {
            switch action {
            case .peekMask(let id):
                peekWasActiveOnDown = (peekingMaskID == id)
                peekPressStart = Date()
                peekingMaskID = peekWasActiveOnDown ? nil : id
                mode = .peekingMask
                needsDisplay = true
                return
            case .releaseMask(let id):
                if peekingMaskID == id { peekingMaskID = nil }
                if let item = controller.document.items.first(where: { $0.id == id }) {
                    controller.remove(item)
                }
                hoveredMaskID = nil
                needsDisplay = true
                return
            case .approveSuggestion(let id):
                peekingMaskID = nil
                controller.applyPrivacySuggestion(id)
                needsDisplay = true
                return
            case .ignoreSuggestion(let id):
                peekingMaskID = nil
                controller.ignorePrivacySuggestion(id)
                needsDisplay = true
                return
            }
        }
        if peekingMaskID != nil {
            peekingMaskID = nil
            needsDisplay = true
        }

        if controller.isSpacePressed {
            mode = .movingCanvas(anchor: event.locationInWindow)
            NSCursor.closedHand.set()
            return
        }
        if controller.isCropping {
            mode = .cropping(start: point)
            return
        }
        if controller.selectedTool == .eraser {
            mode = .erasing
            erase(at: point)
            return
        }
        if controller.selectedTool == .polygon {
            if event.clickCount == 2 {
                finishPolygon()
                return
            }
            polygonPoints.append(point)
            mode = .polygon
            needsDisplay = true
            return
        }
        // 序号是连续盖章工具，鼠标上的下一序号应直接落点，不误拖已有图元。
        if controller.selectedTool == .serialNumber {
            controller.clearSelection()
            creatingEnd = point
            mode = .creating(kind: .serialNumber, start: point)
            needsDisplay = true
            return
        }
        let hit = controller.document.item(at: point, tolerance: hitTolerance)
        if event.clickCount == 2, let item = hit as? TextItem {
            controller.beginTextEditing(item, isNew: false)
            synchronizeTextEditor()
            return
        }
        if let selected = controller.document.selectedItem,
           controller.document.canResizeSelectedItem,
           let handle = handleHit(at: point, in: selected.bounds) {
            mode = .resizing(item: selected, handle: handle, original: selected.bounds,
                             originalTextWidth: (selected as? TextItem)?.textContainerWidth)
            needsDisplay = true
            return
        }
        if event.clickCount == 2, !wasEditingText, allowsDoubleClickCopy(at: point, controller: controller) {
            mode = .idle
            controller.copyAndClose()
            return
        }
        if let item = hit,
           controller.selectedTool != .privacy || item.kind == .privacy {
            controller.select(item)
            mode = .moving(item: item, start: point, original: item.bounds)
            NSCursor.closedHand.set()
            needsDisplay = true
            return
        }
        if let tool = controller.selectedTool,
           let kind = EditItemFactory.itemKind(for: tool) {
            controller.clearSelection()
            sketchPoints = [point]
            creatingEnd = point
            mode = .creating(kind: kind, start: point)
            needsDisplay = true
            return
        }
        if controller.usesInPlaceWindow && controller.selectedTool == nil {
            mode = .movingCanvas(anchor: event.locationInWindow)
            if controller.document.selectedItem == nil { return }
        }
        controller.clearSelection()
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        guard let controller else { return }
        if case .movingCanvas(let anchor) = mode, let window {
            let pointer = window.convertPoint(toScreen: event.locationInWindow)
            controller.moveInPlaceCanvas(anchor: anchor, pointer: pointer)
            NSCursor.closedHand.set()
            return
        }
        if scrollsDuringDrag { _ = autoscroll(with: event) }
        let point = docPoint(event)
        hoverPoint = point

        switch mode {
        case .creating(let kind, _):
            if kind.usesSketchPoints {
                if sketchPoints.last != point { sketchPoints.append(point) }
            } else {
                creatingEnd = point
            }
        case .moving(let item, let start, let original):
            let dx = point.x - start.x
            let dy = point.y - start.y
            item.bounds = original.offsetBy(dx: dx, dy: dy)
            NSCursor.closedHand.set()
            controller.noteDocumentChanged()
        case .resizing(let item, let handle, let original, _):
            item.bounds = Self.resized(original, handle: handle, to: point)
            if let text = item as? TextItem, item.bounds.width != original.width {
                let width = max(24, item.bounds.width)
                text.fitToText(maxWidth: width)
                text.bounds.size.width = width
            }
            controller.noteDocumentChanged()
        case .cropping(let start):
            let area = Self.rect(from: start, to: point).intersection(CGRect(origin: .zero, size: controller.document.canvasSize))
            let rect = area.isEmpty ? .zero : controller.cropAspect.fit(area, anchoredAt: start)
            controller.updateCropRect(rect.width > 4 && rect.height > 4 ? rect : nil)
        case .erasing:
            erase(at: point)
        case .polygon, .peekingMask:
            break
        case .idle, .movingCanvas:
            return
        }
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        guard let controller else { return }
        let currentMode = mode
        defer {
            mode = .idle
            if case .peekingMask = currentMode {
                let heldDuration = peekPressStart.map { Date().timeIntervalSince($0) } ?? 0
                // 点按切换透视开关；长按 (>= 0.28s) 则松手立即恢复遮罩。
                if !peekWasActiveOnDown && heldDuration >= 0.28 {
                    peekingMaskID = nil
                }
                peekPressStart = nil
                peekWasActiveOnDown = false
            }
            sketchPoints = []
            needsDisplay = true
            updateInteractionState()
        }

        switch mode {
        case .creating(let kind, let start):
            let end = docPoint(event)
            creatingEnd = end
            if kind == .privacy, start.distance(to: end) <= 2,
               let finding = controller.privacySuggestions.last(where: { controller.documentRect(for: $0).contains(end) }) {
                controller.applyPrivacySuggestion(finding.id)
                return
            }
            if kind.usesSketchPoints, sketchPoints.last != end { sketchPoints.append(end) }
            guard acceptsClick(kind) || start.distance(to: end) > 2 || sketchPoints.count > 2 else { return }

            let item = makeCreationItem(kind: kind, start: start, end: end)
            if let item {
                if let mosaic = item as? MosaicItem {
                    mosaic.autoDetect = controller.mosaicAutoDetect || controller.mosaicDetectText
                }
                controller.add(item)
            }
        case .moving(let item, _, let original):
            controller.registerBoundsUndo(for: item, original: original)
        case .resizing(let item, _, let original, let originalTextWidth):
            controller.registerBoundsUndo(for: item, original: original, originalTextWidth: originalTextWidth)
        case .movingCanvas:
            mode = .idle
            updateHoverCursor(at: docPoint(event))
        case .cropping, .erasing, .polygon, .peekingMask, .idle:
            break
        }
    }

    override func mouseEntered(with event: NSEvent) { mouseMoved(with: event) }

    override func mouseMoved(with event: NSEvent) {
        let point = docPoint(event)
        hoverPoint = point
        updateHoveredPrivacyMask(at: point)
        updateHoverCursor(at: point)
        if !polygonPoints.isEmpty { needsDisplay = true }
    }

    private func updateHoveredPrivacyMask(at point: CGPoint) {
        guard let controller else {
            if hoveredMaskID != nil {
                hoveredMaskID = nil
                needsDisplay = true
            }
            return
        }
        var nextID: UUID?
        if let badgeTarget = activeBadgeTargets.last(where: { $0.pillRect.insetBy(dx: -3 / max(displayScale, 0.1), dy: -3 / max(displayScale, 0.1)).contains(point) }),
           let maskID = badgeTarget.maskID {
            nextID = maskID
        } else if let hit = controller.document.items.reversed().first(where: { item in
            guard let mask = item as? PrivacyMaskItem else { return false }
            return mask.bounds.insetBy(dx: -4 / max(displayScale, 0.1), dy: -4 / max(displayScale, 0.1)).contains(point)
        }) {
            nextID = hit.id
        }
        if nextID != hoveredMaskID {
            hoveredMaskID = nextID
            needsDisplay = true
        }
    }

    private func badgeAction(at point: CGPoint) -> BadgeAction? {
        for target in activeBadgeTargets.reversed() {
            if target.primaryRect.contains(point) { return target.primaryAction }
            if target.secondaryRect.contains(point) { return target.secondaryAction }
        }
        return nil
    }

    private func updateHoverCursor(at point: CGPoint) {
        guard let controller else { NSCursor.arrow.set(); return }
        if badgeAction(at: point) != nil { NSCursor.pointingHand.set(); return }
        if case .moving = mode { NSCursor.closedHand.set(); return }
        if case .movingCanvas = mode { NSCursor.closedHand.set(); return }
        if controller.isSpacePressed { NSCursor.openHand.set(); return }
        if case .resizing(_, let handle, _, _) = mode { cursor(for: handle).set(); return }
        if let selected = controller.document.selectedItem,
           controller.document.canResizeSelectedItem,
           let handle = handleHit(at: point, in: selected.bounds) {
            cursor(for: handle).set()
            return
        }
        if controller.selectedTool != .eraser,
           let hit = controller.document.item(at: point, tolerance: hitTolerance),
           controller.selectedTool != .privacy || hit.kind == .privacy {
            NSCursor.openHand.set()
            return
        }
        if controller.selectedTool == .text {
            NSCursor.iBeam.set()
        } else if controller.selectedTool != nil || controller.isCropping {
            NSCursor.crosshair.set()
        } else if controller.usesInPlaceWindow {
            NSCursor.openHand.set()
        } else {
            NSCursor.arrow.set()
        }
    }

    private func cursor(for handle: Handle) -> NSCursor {
        switch handle {
        case .left, .right: return .resizeLeftRight
        case .top, .bottom: return .resizeUpDown
        case .topLeft, .topRight, .bottomLeft, .bottomRight: return .crosshair
        }
    }

    override func mouseExited(with event: NSEvent) {
        hoverPoint = nil
        if hoveredMaskID != nil {
            hoveredMaskID = nil
            needsDisplay = true
        }
        if !polygonPoints.isEmpty { needsDisplay = true }
    }

    private func acceptsClick(_ kind: EditItemKind) -> Bool {
        [.serialNumber, .text, .magnifier, .watermark, .highlight].contains(kind)
    }

    /// 仅在无工具或拖拽型绘图工具下支持双击快捷复制，避免与连续盖章、文字放置或隐私建议点击冲突。
    private func allowsDoubleClickCopy(at point: CGPoint, controller: EditController) -> Bool {
        if controller.selectedTool == .privacy,
           controller.privacySuggestions.contains(where: { controller.documentRect(for: $0).contains(point) }) {
            return false
        }
        guard let tool = controller.selectedTool,
              let kind = EditItemFactory.itemKind(for: tool) else { return true }
        return !acceptsClick(kind)
    }

    private func makeCreationItem(kind: EditItemKind, start: CGPoint, end: CGPoint) -> (any EditItem)? {
        guard let controller else { return nil }
        switch kind {
        case .pen: return PenItem(points: sketchPoints, style: controller.style)
        case .pathTag: return PathTagItem(points: sketchPoints, style: controller.style)
        case .highlight: return HighlightItem(points: sketchPoints, style: controller.style)
        case .text:
            guard let text = EditItemFactory.make(kind: .text, from: start, to: end,
                style: controller.style, options: controller.toolOptions) as? TextItem else { return nil }
            let rect = Self.rect(from: start, to: end)
            if rect.width >= 24 {
                text.bounds = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: max(24, rect.height))
                text.textContainerWidth = rect.width
            }
            return text
        case .serialNumber:
            return EditItemFactory.makeSerial(at: end, index: controller.nextSerialIndex, style: controller.style, format: controller.toolOptions.serialFormat)
        case .privacy:
            let clipped = Self.rect(from: start, to: end)
                .intersection(CGRect(origin: .zero, size: controller.document.canvasSize))
            guard !clipped.isNull else { return nil }
            return EditItemFactory.make(kind: kind, from: clipped.origin, to: CGPoint(x: clipped.maxX, y: clipped.maxY),
                                        style: controller.style, options: controller.toolOptions)
        default: return EditItemFactory.make(kind: kind, from: start, to: end, style: controller.style, options: controller.toolOptions)
        }
    }

    /// 橡皮：擦掉指针下的图元（可撤销）。
    private func erase(at point: CGPoint) {
        guard let controller else { return }
        for item in controller.document.items where item.hitTest(point, tolerance: hitTolerance) {
            controller.remove(item)
        }
    }

    private var hitTolerance: CGFloat { 4 / max(displayScale, 0.1) }

    /// 多边形：⌘ 双击或 ⏎ 闭合。
    private func finishPolygon() {
        guard let controller else { return }
        let points = polygonPoints
        polygonPoints = []
        mode = .idle
        needsDisplay = true
        guard points.count >= 3 else { return }
        controller.add(PolygonItem(points: points, style: controller.style))
    }

    override func keyDown(with event: NSEvent) {
        guard let controller else { return }

        if controller.handleKeyEvent(event) { return }
        switch event.keyCode {
        case 51, 117:
            if !polygonPoints.isEmpty {
                polygonPoints.removeLast()
                needsDisplay = true
            }
        case 53: // Esc
            if case .creating = mode {
                cancelDraft()
            } else if !polygonPoints.isEmpty {
                cancelDraft()
            } else if controller.isCropping {
                controller.updateCropRect(nil)
                controller.toggleCrop()
            } else {
                controller.cancelFromCanvas()
            }
        case 36, 76: // Return
            if controller.isCropping {
                controller.toggleCrop()
            } else if !polygonPoints.isEmpty {
                finishPolygon()
            }
        default:
            super.keyDown(with: event)
        }
    }

    // MARK: - 绘制

    override func draw(_ dirtyRect: NSRect) {
        guard let controller,
              let context = NSGraphicsContext.current?.cgContext,
              displayScale > 0
        else { return }

        let document = controller.document
        context.saveGState()
        context.scaleBy(x: displayScale, y: displayScale)

        let dirty = dirtyRect.applying(CGAffineTransform(scaleX: 1 / displayScale, y: 1 / displayScale))
        document.drawItems(in: context, excluding: peekingMaskID ?? controller.textEditingItem?.id, dirtyRect: dirty)
        if let peekingMaskID, let peeked = document.items.first(where: { $0.id == peekingMaskID }) {
            context.saveGState()
            context.setStrokeColor(NSColor.systemBlue.withAlphaComponent(0.85).cgColor)
            context.setLineWidth(1.5 / displayScale)
            context.stroke(peeked.bounds)
            context.restoreGState()
        }
        activeBadgeTargets = []
        drawPrivacySuggestions(controller, context: context, dirtyRect: dirty)
        drawPrivacyMaskBadges(controller, context: context, dirtyRect: dirty)

        if let selected = document.selectedItem, selected.id != controller.textEditingItem?.id {
            drawSelection(selected, context: context, resizable: document.canResizeSelectedItem)
        }
        drawCreationPreview(context)
        drawPolygonPreview(context)
        drawCrop(context)

        context.restoreGState()
    }

    private func drawPrivacySuggestions(_ controller: EditController, context: CGContext, dirtyRect: CGRect) {
        context.saveGState()
        context.setStrokeColor(NSColor.systemOrange.cgColor)
        context.setLineDash(phase: 0, lengths: [4 / displayScale, 3 / displayScale])
        for finding in controller.privacySuggestions {
            let rect = controller.documentRect(for: finding)
            let focused = controller.privacy.focusedID == finding.id
            if rect.intersects(dirtyRect) {
                context.stroke(rect, width: (focused ? 2.5 : 1.2) / displayScale)
            }
            drawFloatingBadge(
                anchor: rect,
                label: PrivacyMask.shortLabel(for: finding.label),
                accent: NSColor.systemOrange,
                pillFill: NSColor(srgbRed: 1.0, green: 0.98, blue: 0.92, alpha: 0.96),
                textColor: NSColor(srgbRed: 0.58, green: 0.25, blue: 0.05, alpha: 1),
                primaryText: "✓",
                primaryAction: .approveSuggestion(finding.id),
                secondaryText: "×",
                secondaryAction: .ignoreSuggestion(finding.id),
                maskID: nil,
                canvasSize: controller.document.canvasSize,
                context: context
            )
        }
        context.restoreGState()
    }

    private func drawPrivacyMaskBadges(_ controller: EditController, context: CGContext, dirtyRect: CGRect) {
        let isRevealing = badgeRevealUntil.map { $0 > Date() } ?? false
        let selectedID = controller.document.selectedItemID
        for item in controller.document.items {
            guard let mask = item as? PrivacyMaskItem else { continue }
            let isActive = mask.id == hoveredMaskID || mask.id == selectedID || mask.id == peekingMaskID
            let shouldShow = isActive || (isRevealing && mask.label != nil)
            guard shouldShow else { continue }
            let short = PrivacyMask.shortLabel(for: mask.label)
            let (accent, fill, fg) = Self.badgeColors(for: short)
            drawFloatingBadge(
                anchor: mask.bounds,
                label: short,
                accent: accent,
                pillFill: fill,
                textColor: fg,
                primaryText: "👁",
                primaryAction: .peekMask(mask.id),
                secondaryText: "×",
                secondaryAction: .releaseMask(mask.id),
                maskID: mask.id,
                canvasSize: controller.document.canvasSize,
                context: context
            )
        }
    }

    private static func badgeColors(for shortLabel: String) -> (accent: NSColor, fill: NSColor, text: NSColor) {
        switch shortLabel {
        case "密钥", "密码", "Cookie", "验证码":
            return (
                NSColor(srgbRed: 0.96, green: 0.62, blue: 0.04, alpha: 1),
                NSColor(srgbRed: 1.0, green: 0.985, blue: 0.93, alpha: 0.96),
                NSColor(srgbRed: 0.68, green: 0.32, blue: 0.04, alpha: 1)
            )
        case "手机号", "座机", "身份证", "银行卡":
            return (
                NSColor(srgbRed: 0.95, green: 0.25, blue: 0.37, alpha: 1),
                NSColor(srgbRed: 1.0, green: 0.945, blue: 0.95, alpha: 0.96),
                NSColor(srgbRed: 0.72, green: 0.08, blue: 0.23, alpha: 1)
            )
        default:
            return (
                NSColor(srgbRed: 0.39, green: 0.40, blue: 0.95, alpha: 1),
                NSColor(srgbRed: 0.94, green: 0.95, blue: 1.0, alpha: 0.96),
                NSColor(srgbRed: 0.25, green: 0.22, blue: 0.78, alpha: 1)
            )
        }
    }

    private func drawFloatingBadge(
        anchor: CGRect,
        label: String,
        accent: NSColor,
        pillFill: NSColor,
        textColor: NSColor,
        primaryText: String,
        primaryAction: BadgeAction,
        secondaryText: String,
        secondaryAction: BadgeAction,
        maskID: UUID?,
        canvasSize: CGSize,
        context: CGContext
    ) {
        let inv = 1 / max(displayScale, 0.25)
        let fontSize = 10.5 * inv
        let pillHeight = 20 * inv
        let padX = 6 * inv
        let dotSize = 5.5 * inv
        let gap = 4 * inv
        let btnW = 16 * inv
        let labelAttr = AnnotateDrawing.attributedText(label, fontSize: fontSize, color: textColor.cgColor)
        let labelW = ceil(labelAttr.size().width)
        let pillWidth = padX + dotSize + gap + labelW + gap * 1.6 + btnW * 2 + padX * 0.6

        let margin = 4 * inv
        let aboveY = anchor.minY - pillHeight - margin
        let y = aboveY >= 2 * inv ? aboveY : min(canvasSize.height - pillHeight - 2 * inv, anchor.maxY + margin)
        let x = min(max(2 * inv, anchor.minX), max(2 * inv, canvasSize.width - pillWidth - 2 * inv))
        let pillRect = CGRect(x: x, y: y, width: pillWidth, height: pillHeight)

        context.saveGState()
        context.setLineDash(phase: 0, lengths: [])
        context.setShadow(offset: CGSize(width: 0, height: 2 * inv), blur: 6 * inv,
                          color: NSColor.black.withAlphaComponent(0.16).cgColor)
        let path = CGPath(roundedRect: pillRect, cornerWidth: pillHeight / 2, cornerHeight: pillHeight / 2, transform: nil)
        context.setFillColor(pillFill.cgColor)
        context.addPath(path)
        context.fillPath()
        context.setShadow(offset: .zero, blur: 0, color: nil)

        context.setStrokeColor(accent.withAlphaComponent(0.45).cgColor)
        context.setLineWidth(1 * inv)
        context.addPath(path)
        context.strokePath()

        let dotRect = CGRect(x: pillRect.minX + padX, y: pillRect.midY - dotSize / 2, width: dotSize, height: dotSize)
        context.setFillColor(accent.cgColor)
        context.fillEllipse(in: dotRect)

        let labelRect = CGRect(x: dotRect.maxX + gap, y: pillRect.minY, width: labelW + 2 * inv, height: pillHeight)
        AnnotateDrawing.drawCentered(labelAttr, in: labelRect, context: context)

        let sepX = labelRect.maxX + gap * 0.5
        context.setStrokeColor(accent.withAlphaComponent(0.25).cgColor)
        context.setLineWidth(1 * inv)
        context.move(to: CGPoint(x: sepX, y: pillRect.minY + 4 * inv))
        context.addLine(to: CGPoint(x: sepX, y: pillRect.maxY - 4 * inv))
        context.strokePath()

        let primaryRect = CGRect(x: sepX + 2 * inv, y: pillRect.minY, width: btnW, height: pillHeight)
        let secondaryRect = CGRect(x: primaryRect.maxX, y: pillRect.minY, width: btnW, height: pillHeight)

        let isPeekingThis = maskID != nil && maskID == peekingMaskID
        if isPeekingThis {
            let activeBox = primaryRect.insetBy(dx: 1 * inv, dy: 2.5 * inv)
            let activePath = CGPath(roundedRect: activeBox, cornerWidth: activeBox.height / 2,
                                    cornerHeight: activeBox.height / 2, transform: nil)
            context.setFillColor(NSColor.systemBlue.withAlphaComponent(0.22).cgColor)
            context.addPath(activePath)
            context.fillPath()
        }

        let primaryColor = isPeekingThis ? NSColor.systemBlue : textColor
        let primaryAttr = AnnotateDrawing.attributedText(primaryText, fontSize: 10.5 * inv, color: primaryColor.cgColor)
        let secondaryAttr = AnnotateDrawing.attributedText(secondaryText, fontSize: 11.5 * inv, color: textColor.withAlphaComponent(0.85).cgColor)
        AnnotateDrawing.drawCentered(primaryAttr, in: primaryRect, context: context)
        AnnotateDrawing.drawCentered(secondaryAttr, in: secondaryRect, context: context)
        context.restoreGState()

        activeBadgeTargets.append(BadgeHitTarget(
            pillRect: pillRect,
            maskID: maskID,
            primaryRect: primaryRect,
            primaryAction: primaryAction,
            secondaryRect: secondaryRect,
            secondaryAction: secondaryAction
        ))
    }

    private func drawSelection(_ item: any EditItem, context: CGContext, resizable: Bool) {
        let bounds = item.bounds
        context.setStrokeColor(NSColor.controlAccentColor.cgColor)
        context.setLineWidth(1 / displayScale)
        context.setLineDash(phase: 0, lengths: [4 / displayScale, 3 / displayScale])
        context.stroke(bounds)
        context.setLineDash(phase: 0, lengths: [])

        guard resizable, let controller, !controller.isCropping else { return }
        context.setFillColor(NSColor.white.cgColor)
        for (_, rect) in handleRects(for: bounds) {
            context.fill(rect)
            context.stroke(rect)
        }
    }

    private func drawCreationPreview(_ context: CGContext) {
        guard case .creating(let kind, let start) = mode else { return }
        // 序号由带数字的鼠标图标预览，避免与半透明草稿重复叠色。
        guard kind != .serialNumber else { return }
        let end = kind.usesSketchPoints ? (sketchPoints.last ?? start) : creatingEnd
        guard acceptsClick(kind) || start.distance(to: end) > 2 || sketchPoints.count > 2,
              let item = makeCreationItem(kind: kind, start: start, end: end) else { return }
        drawPreview(item, in: context)
    }

    private func drawPreview(_ item: any EditItem, in context: CGContext) {
        guard let document = controller?.document else { return }
        context.saveGState()
        context.beginPath()
        context.setLineDash(phase: 0, lengths: [])
        if let mask = item.privacyMask {
            mask.prepareBackground(source: document.baseImage, scale: document.scale, excluding: document.privacyPixelBounds)
            mask.draw(in: context, scale: document.scale)
            context.restoreGState()
            return
        }
        if item is MagnifierItem || item is MosaicItem {
            guard let image = try? document.sourceForEffects() else {
                context.restoreGState()
                return
            }
            item.prepare(source: image, scale: document.scale)
        } else {
            item.prepare(source: document.baseImage, scale: document.scale)
        }
        item.draw(in: context, scale: document.scale)
        context.restoreGState()
    }

    /// 多边形逐点连线预览；有已落的点和正在悬停的位置。
    private func drawPolygonPreview(_ context: CGContext) {
        guard !polygonPoints.isEmpty, let controller else { return }
        var points = polygonPoints
        if let hoverPoint, hoverPoint != points.last { points.append(hoverPoint) }
        if points.count >= 3 {
            drawPreview(PolygonItem(points: points, style: controller.style), in: context)
        } else if points.count == 2 {
            drawPreview(LineItem(start: points[0], end: points[1], style: controller.style), in: context)
        }
        context.saveGState()
        context.setFillColor(controller.style.resolvedColor)
        let radius = 3 / max(displayScale, 0.1)
        for point in polygonPoints {
            context.fillEllipse(in: CGRect(
                x: point.x - radius,
                y: point.y - radius,
                width: radius * 2,
                height: radius * 2
            ))
        }
        context.restoreGState()
    }

    private func drawCrop(_ context: CGContext) {
        guard let controller else { return }

        // 没在裁剪模式但设了裁剪框：只描个虚边，提醒导出会按它裁。
        guard controller.isCropping else {
            guard let crop = controller.document.cropRect else { return }
            context.saveGState()
            context.setStrokeColor(NSColor.controlAccentColor.withAlphaComponent(0.8).cgColor)
            context.setLineWidth(1 / displayScale)
            context.setLineDash(phase: 0, lengths: [4 / displayScale, 3 / displayScale])
            context.stroke(crop)
            context.restoreGState()
            return
        }
        let canvas = controller.document.canvasSize.asRect

        if let crop = controller.document.cropRect {
            context.setFillColor(NSColor.black.withAlphaComponent(0.45).cgColor)
            // 四个方向压暗，中间留空。
            for rect in [
                CGRect(x: canvas.minX, y: canvas.minY, width: canvas.width, height: crop.minY - canvas.minY),
                CGRect(x: canvas.minX, y: crop.maxY, width: canvas.width, height: canvas.maxY - crop.maxY),
                CGRect(x: canvas.minX, y: crop.minY, width: crop.minX - canvas.minX, height: crop.height),
                CGRect(x: crop.maxX, y: crop.minY, width: canvas.maxX - crop.maxX, height: crop.height),
            ] where rect.width > 0 && rect.height > 0 {
                context.fill(rect)
            }
            context.setStrokeColor(NSColor.controlAccentColor.cgColor)
            context.setLineWidth(1.5 / displayScale)
            context.stroke(crop)

            let hint = AnnotateDrawing.attributedText(
                "按 ⏎ 应用裁剪",
                fontSize: 11 / displayScale,
                color: NSColor.white.cgColor
            )
            AnnotateDrawing.drawCentered(
                hint,
                in: CGRect(x: crop.midX - 70, y: crop.maxY + 4 / displayScale, width: 140, height: 16 / displayScale),
                context: context
            )
        }
    }

    // MARK: - 坐标与几何

    private func docPoint(_ event: NSEvent) -> CGPoint {
        let point = convert(event.locationInWindow, from: nil)
        guard displayScale > 0 else { return point }
        return CGPoint(x: point.x / displayScale, y: point.y / displayScale)
    }

    private func handleRects(for rect: CGRect) -> [(Handle, CGRect)] {
        let size = Self.handleSize / max(displayScale, 0.1)
        func box(_ x: CGFloat, _ y: CGFloat) -> CGRect {
            CGRect(x: x - size / 2, y: y - size / 2, width: size, height: size)
        }
        // y 向下：视觉上的「上」是 minY。
        return [
            (.topLeft, box(rect.minX, rect.minY)),
            (.top, box(rect.midX, rect.minY)),
            (.topRight, box(rect.maxX, rect.minY)),
            (.right, box(rect.maxX, rect.midY)),
            (.bottomRight, box(rect.maxX, rect.maxY)),
            (.bottom, box(rect.midX, rect.maxY)),
            (.bottomLeft, box(rect.minX, rect.maxY)),
            (.left, box(rect.minX, rect.midY)),
        ]
    }

    private func handleHit(at point: CGPoint, in rect: CGRect) -> Handle? {
        let basePad = 4 / displayScale
        let minSide = min(rect.width, rect.height)
        let pad = minSide > 0 ? max(1.5 / displayScale, min(basePad, minSide * 0.16)) : basePad
        return handleRects(for: rect)
            .first { $0.1.insetBy(dx: -pad, dy: -pad).contains(point) }?
            .0
    }

    private static func rect(from a: CGPoint, to b: CGPoint) -> CGRect {
        CGRect(
            x: min(a.x, b.x),
            y: min(a.y, b.y),
            width: abs(b.x - a.x),
            height: abs(b.y - a.y)
        )
    }

    private static func resized(_ rect: CGRect, handle: Handle, to point: CGPoint) -> CGRect {
        var minX = rect.minX, maxX = rect.maxX
        var minY = rect.minY, maxY = rect.maxY
        switch handle {
        case .topLeft: minX = point.x; minY = point.y
        case .top: minY = point.y
        case .topRight: maxX = point.x; minY = point.y
        case .right: maxX = point.x
        case .bottomRight: maxX = point.x; maxY = point.y
        case .bottom: maxY = point.y
        case .bottomLeft: minX = point.x; maxY = point.y
        case .left: minX = point.x
        }
        return CGRect(
            x: min(minX, maxX),
            y: min(minY, maxY),
            width: abs(maxX - minX),
            height: abs(maxY - minY)
        )
    }
}

/// 方案 A · 液态玻璃棱镜光幕扫描动效（纯 GPU CoreAnimation，不拦截鼠标事件，不参与导出）。
final class PrivacyScanBeamView: NSView {
    private let beamLayer = CAGradientLayer()
    private let edgeLayer = CALayer()
    private var isAnimating = false

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = true

        beamLayer.colors = [
            NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 0.0).cgColor,
            NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 0.09).cgColor,
            NSColor(srgbRed: 0.39, green: 0.40, blue: 0.95, alpha: 0.18).cgColor,
            NSColor(srgbRed: 0.05, green: 0.65, blue: 0.91, alpha: 0.40).cgColor,
            NSColor.white.withAlphaComponent(0.92).cgColor
        ]
        beamLayer.locations = [0, 0.46, 0.84, 0.97, 1.0]
        beamLayer.startPoint = CGPoint(x: 0.5, y: 0)
        beamLayer.endPoint = CGPoint(x: 0.5, y: 1)

        edgeLayer.backgroundColor = NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 0.92).cgColor
        edgeLayer.shadowColor = NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 0.75).cgColor
        edgeLayer.shadowOffset = CGSize(width: 0, height: 4)
        edgeLayer.shadowRadius = 10
        edgeLayer.shadowOpacity = 1.0
        beamLayer.addSublayer(edgeLayer)
        layer?.addSublayer(beamLayer)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layout() {
        super.layout()
        updateBeamGeometry()
    }

    private func updateBeamGeometry() {
        let beamHeight = min(120, max(56, bounds.height * 0.22))
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        beamLayer.bounds = CGRect(x: 0, y: 0, width: bounds.width, height: beamHeight)
        edgeLayer.frame = CGRect(x: 0, y: beamHeight - 2, width: bounds.width, height: 2)
        if !isAnimating {
            beamLayer.position = CGPoint(x: bounds.midX, y: -beamHeight / 2)
        }
        CATransaction.commit()
        if isAnimating { startSweepAnimation() }
    }

    func start() {
        isAnimating = true
        alphaValue = 1
        updateBeamGeometry()
        startSweepAnimation()
    }

    private func startSweepAnimation() {
        beamLayer.removeAnimation(forKey: "privacySweep")
        let beamHeight = beamLayer.bounds.height
        let anim = CABasicAnimation(keyPath: "position.y")
        anim.fromValue = -beamHeight * 0.5
        anim.toValue = bounds.height + beamHeight * 0.5
        anim.duration = 1.18
        anim.timingFunction = CAMediaTimingFunction(controlPoints: 0.32, 0.05, 0.22, 1.0)
        anim.repeatCount = .infinity
        beamLayer.position = CGPoint(x: bounds.midX, y: -beamHeight * 0.5)
        beamLayer.add(anim, forKey: "privacySweep")
    }

    func stop() {
        isAnimating = false
        beamLayer.removeAllAnimations()
    }

    func stopAndFadeOut(completion: @escaping () -> Void) {
        isAnimating = false
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.24
            animator().alphaValue = 0
        }, completionHandler: { [weak self] in
            self?.beamLayer.removeAllAnimations()
            completion()
        })
    }
}
