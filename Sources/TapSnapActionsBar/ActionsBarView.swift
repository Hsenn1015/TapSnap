import AppKit
import TapSnapConfig
import TapSnapIcons
import TapSnapTheme
import TapSnapUI
import SwiftUI

/// 编辑器和选区共用的工具栏，支持 5 套可选视觉风格。样式弹层由对应工具按钮锚定。
public struct ActionsBarView: View {
    public var theme: Theme
    public var model: ActionsBarModel
    public var style: ActionsBarStyle
    public var presentation: ActionsBarPresentation
    public var selectedTool: ActionKind?
    public var canUndo: Bool
    public var canRedo: Bool
    public var annotationOptions: ((ActionKind) -> AnyView)?
    public var availableWidth: CGFloat?
    public var resolvedLayout: ActionsBarLayout?
    public var showsHistory: Bool
    public var showsToolTips: Bool
    public var usesNativeToolTips: Bool
    public var confirmationTitle: String
    public var cancellationTitle: String
    public var isOutputBlocked: Bool
    public var isExpanded: Bool
    public var onToggleExpand: (() -> Void)?
    public var toolTip: (ActionKind) -> String
    public var onSelect: (ActionKind) -> Void

    @Binding private var openStyle: ActionKind?
    @State private var internalExpanded = false
    @State private var hoveredButton: HoverTarget?
    @State private var visibleTip: HoverTarget?
    @State private var hoveringPopover = false
    @State private var hoverCloseTask: Task<Void, Never>?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private enum HoverTarget: Hashable {
        case action(ActionKind)
        case more
        case toggleExpand
    }

    public init(
        theme: Theme = .dark,
        model: ActionsBarModel = ActionsBarModel(),
        style: ActionsBarStyle = .liquidGlass,
        presentation: ActionsBarPresentation = .floating,
        selectedTool: ActionKind? = nil,
        canUndo: Bool = false,
        canRedo: Bool = false,
        openStyle: Binding<ActionKind?> = .constant(nil),
        annotationOptions: ((ActionKind) -> AnyView)? = nil,
        availableWidth: CGFloat? = nil,
        resolvedLayout: ActionsBarLayout? = nil,
        showsHistory: Bool = true,
        showsToolTips: Bool = true,
        usesNativeToolTips: Bool = false,
        confirmationTitle: String = "完成",
        cancellationTitle: String = "关闭编辑器",
        isOutputBlocked: Bool = false,
        isExpanded: Bool = false,
        onToggleExpand: (() -> Void)? = nil,
        toolTip: @escaping (ActionKind) -> String = { $0.title },
        onSelect: @escaping (ActionKind) -> Void
    ) {
        self.theme = theme
        self.model = model
        self.style = style
        self.presentation = presentation
        self.selectedTool = selectedTool
        self.canUndo = canUndo
        self.canRedo = canRedo
        self._openStyle = openStyle
        self.annotationOptions = annotationOptions
        self.availableWidth = availableWidth
        self.resolvedLayout = resolvedLayout
        self.showsHistory = showsHistory
        self.showsToolTips = showsToolTips
        self.usesNativeToolTips = usesNativeToolTips
        self.confirmationTitle = confirmationTitle
        self.cancellationTitle = cancellationTitle
        self.isOutputBlocked = isOutputBlocked
        self.isExpanded = isExpanded
        self.onToggleExpand = onToggleExpand
        self.toolTip = toolTip
        self.onSelect = onSelect
    }

    private var effectiveExpanded: Bool {
        onToggleExpand != nil ? isExpanded : internalExpanded
    }

    private var effectiveStyle: ActionsBarStyle {
        resolvedLayout?.style ?? style
    }

    public var body: some View {
        let layout = resolvedLayout ?? model.layout(
            availableWidth: availableWidth,
            showsHistory: showsHistory,
            style: style,
            isExpanded: effectiveExpanded
        )

        barContent(for: layout)
            .frame(width: layout.width, height: layout.height)
            .overlayPreferenceValue(ToolbarTipAnchor.self) { anchor in
                if showsToolTips, !usesNativeToolTips, let visibleTip, let anchor, openStyle == nil {
                    GeometryReader { proxy in
                        let bounds = proxy[anchor]
                        let title = hint(for: visibleTip, layout: layout)
                        let halfWidth = min(proxy.size.width / 2, CGFloat(title.count) * 6 + 10)
                        Text(title)
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(theme.token(.popoverForeground))
                            .padding(.horizontal, 9)
                            .padding(.vertical, 6)
                            .fixedSize()
                            .background(theme.token(.popover), in: RoundedRectangle(cornerRadius: 6))
                            .overlay {
                                RoundedRectangle(cornerRadius: 6)
                                    .strokeBorder(theme.token(.border), lineWidth: 1)
                            }
                            .shadow(color: .black.opacity(0.16), radius: 5, y: 2)
                            .frame(width: 0, height: 0, alignment: .bottom)
                            .offset(x: min(max(bounds.midX, halfWidth), proxy.size.width - halfWidth),
                                    y: bounds.minY - 6)
                    }
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
            .animation(reduceMotion ? nil : Interaction.hover, value: visibleTip)
            .task(id: hoveredButton) {
                guard let target = hoveredButton else {
                    scheduleHoverClose()
                    return
                }
                if let styleAction = hoverStyleAction(for: target, layout: layout) {
                    hoverCloseTask?.cancel()
                    hoverCloseTask = nil
                    if openStyle != styleAction {
                        try? await Task.sleep(for: .milliseconds(600))
                        guard !Task.isCancelled, hoveredButton == target else { return }
                        visibleTip = nil
                        openStyle = styleAction
                    }
                    return
                }
                if openStyle != nil { scheduleHoverClose() }
                guard showsToolTips, !usesNativeToolTips, openStyle == nil else { return }
                try? await Task.sleep(for: .milliseconds(300))
                guard !Task.isCancelled, hoveredButton == target, openStyle == nil else { return }
                visibleTip = target
            }
            .onChange(of: selectedTool) { _, action in
                visibleTip = nil
                if openStyle != action { openStyle = nil }
            }
            .onChange(of: openStyle) { _, value in
                if value == nil {
                    hoveringPopover = false
                    hoverCloseTask?.cancel()
                    hoverCloseTask = nil
                }
            }
    }

    // MARK: - 5 套风格布局

    @ViewBuilder
    private func barContent(for layout: ActionsBarLayout) -> some View {
        switch layout.style {
        case .liquidGlass:
            liquidGlassBar(layout)
        case .splitIslands:
            splitIslandsBar(layout)
        case .dualTier:
            dualTierBar(layout)
        case .precision:
            precisionBar(layout)
        case .compactMinimal:
            compactMinimalBar(layout)
        }
    }

    /// 方案 A · 液态玻璃浮岛
    private func liquidGlassBar(_ layout: ActionsBarLayout) -> some View {
        let btnSize = CGSize(width: ActionsBarLayout.buttonSize, height: ActionsBarLayout.buttonSize)
        return HStack(spacing: ActionsBarLayout.spacing) {
            if !layout.annotationTools.isEmpty {
                HStack(spacing: ActionsBarLayout.spacing) {
                    ForEach(layout.annotationTools, id: \.self) { action in
                        toolButton(action, layout: layout, size: btnSize)
                    }
                }
                .background {
                    Capsule(style: .continuous)
                        .fill(theme.isDark ? Color.white.opacity(0.065) : Color.black.opacity(0.045))
                        .overlay {
                            Capsule(style: .continuous)
                                .strokeBorder(theme.isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.05), lineWidth: 0.75)
                        }
                        .padding(.horizontal, -2)
                        .padding(.vertical, -2.5)
                }
            }
            if layout.showsAnnotationDivider {
                StyledBarDivider(style: .liquidGlass, theme: theme, width: ActionsBarLayout.dividerWidth)
            }
            if layout.showsHistory {
                toolButton(.undo, layout: layout, size: btnSize, enabled: canUndo)
                toolButton(.redo, layout: layout, size: btnSize, enabled: canRedo)
                StyledBarDivider(style: .liquidGlass, theme: theme, width: ActionsBarLayout.dividerWidth)
            }
            ForEach(layout.outputActions, id: \.self) { action in
                toolButton(action, layout: layout, size: btnSize, enabled: !isOutputBlocked || !action.exportsImage)
            }
            if layout.showsMoreMenuButton {
                moreButton(layout.overflow, layout: layout, size: btnSize)
            }
            StyledBarDivider(style: .liquidGlass, theme: theme, width: ActionsBarLayout.dividerWidth)
            cancelButton(layout)
            confirmButton(layout)
                .padding(.leading, ActionsBarLayout.confirmLeadingPadding)
        }
        .padding(.horizontal, ActionsBarLayout.horizontalPadding)
        .frame(width: layout.width, height: layout.height)
        .background {
            ActionsBarSurfaceBackground(style: .liquidGlass, theme: theme, presentation: presentation)
        }
    }

    /// 方案 B · 分体双岛 Dock
    private func splitIslandsBar(_ layout: ActionsBarLayout) -> some View {
        let btnSize = CGSize(width: 29, height: 29)
        return HStack(spacing: layout.leftIslandWidth > 0 ? ActionsBarLayout.splitIslandGap : 0) {
            if layout.leftIslandWidth > 0 {
                HStack(spacing: 2) {
                    ForEach(layout.annotationTools, id: \.self) { action in
                        toolButton(action, layout: layout, size: btnSize)
                    }
                    if layout.showsAnnotationDivider {
                        StyledBarDivider(style: .splitIslands, theme: theme, width: 9)
                    }
                    if layout.showsHistory {
                        toolButton(.undo, layout: layout, size: btnSize, enabled: canUndo)
                        toolButton(.redo, layout: layout, size: btnSize, enabled: canRedo)
                        StyledBarDivider(style: .splitIslands, theme: theme, width: 9)
                    }
                    ForEach(layout.outputActions, id: \.self) { action in
                        toolButton(action, layout: layout, size: btnSize, enabled: !isOutputBlocked || !action.exportsImage)
                    }
                    if layout.showsMoreMenuButton {
                        moreButton(layout.overflow, layout: layout, size: btnSize)
                    }
                }
                .padding(.horizontal, 6)
                .frame(width: layout.leftIslandWidth, height: layout.height)
                .background {
                    ActionsBarSurfaceBackground(style: .splitIslands, theme: theme, presentation: presentation)
                }
            }

            HStack(spacing: 4) {
                cancelButton(layout)
                confirmButton(layout)
            }
            .padding(.horizontal, 5)
            .frame(width: layout.rightIslandWidth, height: layout.height)
            .background {
                ActionsBarSurfaceBackground(style: .splitIslands, theme: theme, presentation: presentation)
            }
        }
        .frame(width: layout.width, height: layout.height)
    }

    /// 方案 C · 精致双层工作台
    private func dualTierBar(_ layout: ActionsBarLayout) -> some View {
        let topH: CGFloat = layout.isTwoRowDeck ? ActionsBarLayout.dualTierTopHeight : layout.height
        let annSize = CGSize(width: 28, height: 28)

        return VStack(spacing: 0) {
            // 上排：带中文短标签的高频输出动作 + 右侧取消/确认
            HStack(spacing: 0) {
                HStack(spacing: 2) {
                    ForEach(layout.outputActions, id: \.self) { action in
                        dualTierChipButton(action, layout: layout, enabled: !isOutputBlocked || !action.exportsImage)
                    }
                    if layout.showsMoreMenuButton {
                        moreButton(layout.overflow, layout: layout, size: CGSize(width: 28, height: 28))
                    }
                }
                Spacer(minLength: 4)
                HStack(spacing: 4) {
                    if !layout.outputActions.isEmpty || layout.showsMoreMenuButton {
                        StyledBarDivider(style: .dualTier, theme: theme, width: 9, height: 18)
                    }
                    cancelButton(layout)
                    confirmButton(layout)
                }
            }
            .padding(.horizontal, 8)
            .frame(width: layout.width, height: topH)

            // 下排：安静沉底的标注工具带
            if layout.isTwoRowDeck {
                HStack(spacing: 0) {
                    if !layout.annotationTools.isEmpty {
                        Text("标注")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(theme.isDark ? Color.white.opacity(0.48) : Color.black.opacity(0.45))
                            .frame(width: ActionsBarLayout.dualTierLabelWidth, alignment: .leading)
                            .padding(.trailing, 4)
                            .accessibilityHidden(true)
                    }
                    HStack(spacing: 2) {
                        ForEach(layout.annotationTools, id: \.self) { action in
                            toolButton(action, layout: layout, size: annSize)
                        }
                    }
                    if layout.showsHistory {
                        if !layout.annotationTools.isEmpty {
                            StyledBarDivider(style: .dualTier, theme: theme, width: 9, height: 16)
                        }
                        HStack(spacing: 2) {
                            toolButton(.undo, layout: layout, size: annSize, enabled: canUndo)
                            toolButton(.redo, layout: layout, size: annSize, enabled: canRedo)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 8)
                .frame(width: layout.width, height: ActionsBarLayout.dualTierBottomHeight)
                .background(theme.isDark ? Color.black.opacity(0.26) : Color.black.opacity(0.038))
                .overlay(alignment: .top) {
                    Rectangle()
                        .fill(theme.isDark ? Color.white.opacity(0.07) : Color.black.opacity(0.07))
                        .frame(height: 1)
                }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .background {
            ActionsBarSurfaceBackground(style: .dualTier, theme: theme, presentation: presentation)
        }
    }

    /// 方案 D · 光学精密仪表（Leica / Teenage Engineering）
    private func precisionBar(_ layout: ActionsBarLayout) -> some View {
        let btnSize = CGSize(width: 29, height: 32)
        return HStack(spacing: 2) {
            PrecisionGripDots(theme: theme)
                .padding(.trailing, 1)
            ForEach(layout.annotationTools, id: \.self) { action in
                toolButton(action, layout: layout, size: btnSize)
            }
            if layout.showsAnnotationDivider {
                StyledBarDivider(style: .precision, theme: theme, width: 9)
            }
            if layout.showsHistory {
                toolButton(.undo, layout: layout, size: btnSize, enabled: canUndo)
                toolButton(.redo, layout: layout, size: btnSize, enabled: canRedo)
                StyledBarDivider(style: .precision, theme: theme, width: 9)
            }
            ForEach(layout.outputActions, id: \.self) { action in
                toolButton(action, layout: layout, size: btnSize, enabled: !isOutputBlocked || !action.exportsImage)
            }
            if layout.showsMoreMenuButton {
                moreButton(layout.overflow, layout: layout, size: btnSize)
            }
            StyledBarDivider(style: .precision, theme: theme, width: 9)
            cancelButton(layout)
            confirmButton(layout)
                .padding(.leading, 2)
        }
        .padding(.horizontal, 7)
        .frame(width: layout.width, height: layout.height)
        .background {
            ActionsBarSurfaceBackground(style: .precision, theme: theme, presentation: presentation)
        }
    }

    /// 方案 E · 极简折叠胶囊
    private func compactMinimalBar(_ layout: ActionsBarLayout) -> some View {
        let btnSize = CGSize(width: 30, height: 30)
        return HStack(spacing: 2) {
            ForEach(layout.annotationTools, id: \.self) { action in
                toolButton(action, layout: layout, size: btnSize)
            }
            if layout.showsAnnotationDivider {
                StyledBarDivider(style: .compactMinimal, theme: theme, width: 9, height: 16)
            }
            if layout.showsHistory {
                toolButton(.undo, layout: layout, size: btnSize, enabled: canUndo)
                toolButton(.redo, layout: layout, size: btnSize, enabled: canRedo)
                StyledBarDivider(style: .compactMinimal, theme: theme, width: 9, height: 16)
            }
            ForEach(layout.outputActions, id: \.self) { action in
                toolButton(action, layout: layout, size: btnSize, enabled: !isOutputBlocked || !action.exportsImage)
            }
            if layout.showsMoreMenuButton {
                moreButton(layout.overflow, layout: layout, size: btnSize)
            }
            if layout.hasExpandToggle {
                expandToggleButton(layout)
            }
            StyledBarDivider(style: .compactMinimal, theme: theme, width: 9, height: 16)
            cancelButton(layout)
            confirmButton(layout)
                .padding(.leading, 2)
        }
        .padding(.horizontal, 6)
        .frame(width: layout.width, height: layout.height)
        .background {
            ActionsBarSurfaceBackground(style: .compactMinimal, theme: theme, presentation: presentation)
        }
    }

    // MARK: - 提示文案与悬浮交互

    private func hint(for action: ActionKind) -> String {
        if action == .confirm {
            return isOutputBlocked ? "正在扫描隐私内容" : confirmationTitle
        }
        if action.exportsImage && isOutputBlocked { return "\(action.title) · 正在扫描隐私内容" }
        if action == .cancel { return cancellationTitle }
        return toolTip(action)
    }

    private func hint(for target: HoverTarget, layout: ActionsBarLayout) -> String {
        switch target {
        case .action(let action): return hint(for: action)
        case .more: return "更多工具与操作"
        case .toggleExpand: return layout.isExpanded ? "收起进阶工具" : "展开全部工具"
        }
    }

    private func hoverStyleAction(for target: HoverTarget, layout: ActionsBarLayout) -> ActionKind? {
        guard annotationOptions != nil else { return nil }
        switch target {
        case .action(let action):
            return action.hasOptionsPanel ? action : nil
        case .more:
            guard let current = selectedTool, layout.overflow.contains(current), current.hasOptionsPanel else {
                return nil
            }
            return current
        case .toggleExpand:
            return nil
        }
    }

    private func scheduleHoverClose() {
        guard openStyle != nil else { return }
        hoverCloseTask?.cancel()
        hoverCloseTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(220))
            guard !Task.isCancelled, !hoveringPopover else { return }
            if let open = openStyle, hoveredButton == .action(open) { return }
            if let app = NSApp, app.keyWindow?.firstResponder is NSTextView { return }
            openStyle = nil
        }
    }

    private func activate(_ action: ActionKind) {
        visibleTip = nil
        hoverCloseTask?.cancel()
        hoverCloseTask = nil
        onSelect(action)
        if openStyle != action { openStyle = nil }
    }

    private func toggleExpand() {
        visibleTip = nil
        if let onToggleExpand {
            onToggleExpand()
        } else {
            withAnimation(reduceMotion ? nil : Interaction.toggle) {
                internalExpanded.toggle()
            }
        }
    }

    private func styleBinding(for actions: [ActionKind]) -> Binding<Bool> {
        Binding(
            get: { openStyle.map(actions.contains) ?? false },
            set: { presented in
                if !presented, let openStyle, actions.contains(openStyle) { self.openStyle = nil }
            }
        )
    }

    @ViewBuilder private func hover<V: View>(_ view: V, target: HoverTarget, layout: ActionsBarLayout) -> some View {
        let tracked = view
            .onHover { inside in
                if inside {
                    hoveredButton = target
                    visibleTip = nil
                } else if hoveredButton == target {
                    hoveredButton = nil
                    visibleTip = nil
                }
            }
            .anchorPreference(key: ToolbarTipAnchor.self, value: .bounds) {
                visibleTip == target ? $0 : nil
            }
        if showsToolTips, usesNativeToolTips {
            tracked.help(hint(for: target, layout: layout))
        } else {
            tracked
        }
    }

    // MARK: - 按钮构造

    private func toolButton(
        _ action: ActionKind,
        layout: ActionsBarLayout,
        size: CGSize,
        enabled: Bool = true
    ) -> some View {
        let button = StyledToolIconButton(
            actionKind: action,
            style: layout.style,
            theme: theme,
            size: size,
            isSelected: selectedTool == action || openStyle == action,
            isEnabled: enabled
        ) { activate(action) }
            .accessibilityLabel(action.title)
            .accessibilityHint(action == .privacy ? "点击切换隐私打码，悬浮打开扫描与规则" :
                action.hasOptionsPanel ? "点击选择工具，悬浮打开样式" : hint(for: action))
            .accessibilityIdentifier("editor-tool-\(action.rawValue)")
        return hover(button, target: .action(action), layout: layout)
            .popover(isPresented: styleBinding(for: [action]), arrowEdge: .top) {
                popoverContent(for: action)
            }
    }

    private func dualTierChipButton(
        _ action: ActionKind,
        layout: ActionsBarLayout,
        enabled: Bool = true
    ) -> some View {
        let button = DualTierLabeledChipButton(
            actionKind: action,
            theme: theme,
            width: ActionsBarLayout.dualTierChipWidth(for: action),
            isSelected: selectedTool == action || openStyle == action,
            isEnabled: enabled
        ) { activate(action) }
            .accessibilityLabel(action.title)
            .accessibilityHint(action == .privacy ? "点击切换隐私打码，悬浮打开扫描与规则" : hint(for: action))
            .accessibilityIdentifier("editor-tool-\(action.rawValue)")
        return hover(button, target: .action(action), layout: layout)
            .popover(isPresented: styleBinding(for: [action]), arrowEdge: .top) {
                popoverContent(for: action)
            }
    }

    private func cancelButton(_ layout: ActionsBarLayout) -> some View {
        let button = StyledCancelButton(
            style: layout.style,
            theme: theme,
            width: layout.cancelButtonWidth,
            height: layout.style == .compactMinimal || layout.style == .splitIslands ? 30 : ActionsBarLayout.buttonSize,
            showsKeycapText: layout.showsConfirmLabel
        ) { activate(.cancel) }
            .accessibilityLabel(cancellationTitle)
            .accessibilityHint(hint(for: .cancel))
            .accessibilityIdentifier("editor-tool-\(ActionKind.cancel.rawValue)")
        return hover(button, target: .action(.cancel), layout: layout)
    }

    private func confirmButton(_ layout: ActionsBarLayout) -> some View {
        let button = StyledConfirmButton(
            style: layout.style,
            theme: theme,
            title: confirmationTitle,
            width: layout.confirmButtonWidth,
            height: layout.style == .compactMinimal || layout.style == .splitIslands ? 30 : ActionsBarLayout.buttonSize,
            showsLabel: layout.showsConfirmLabel,
            isEnabled: !isOutputBlocked
        ) { activate(.confirm) }
            .accessibilityLabel(confirmationTitle)
            .accessibilityHint(hint(for: .confirm))
            .accessibilityIdentifier("editor-tool-\(ActionKind.confirm.rawValue)")
        return hover(button, target: .action(.confirm), layout: layout)
    }

    private func expandToggleButton(_ layout: ActionsBarLayout) -> some View {
        let button = MinimalExpandToggleButton(isExpanded: layout.isExpanded, theme: theme) {
            toggleExpand()
        }
        .accessibilityLabel(layout.isExpanded ? "收起进阶工具" : "展开全部工具")
        .accessibilityIdentifier("editor-tool-expand-toggle")
        return hover(button, target: .toggleExpand, layout: layout)
    }

    @ViewBuilder private func popoverContent(for action: ActionKind) -> some View {
        annotationOptions?(action)
            .onHover { inside in
                hoveringPopover = inside
                if inside {
                    hoverCloseTask?.cancel()
                    hoverCloseTask = nil
                } else {
                    scheduleHoverClose()
                }
            }
    }

    private func moreButton(_ actions: [ActionKind], layout: ActionsBarLayout, size: CGSize) -> some View {
        let selected = (selectedTool.map(actions.contains) ?? false) || (openStyle.map(actions.contains) ?? false)
        let isCircular = layout.style == .liquidGlass || layout.style == .compactMinimal
        let iconColor: Color = selected
            ? ActionsBarPalette.iconColor(for: .edit, style: layout.style, theme: theme, isSelected: true)
            : (theme.isDark ? Color.white.opacity(0.76) : Color.black.opacity(0.68))

        let menu = Menu {
            ForEach(actions, id: \.self) { action in
                Button {
                    // Wait for the native menu to release its mouse tracking before showing the popover.
                    DispatchQueue.main.async { activate(action) }
                } label: {
                    Label(hint(for: action), systemImage: selectedTool == action ? "checkmark" : action.icon.systemName)
                }
                .disabled(isOutputBlocked && action.exportsImage)
            }
        } label: {
            IconView(icon: .more, size: 14, color: iconColor)
                .frame(width: size.width, height: size.height)
                .background {
                    if selected {
                        if isCircular {
                            Circle().fill(theme.isDark ? Color.white : Color.white)
                        } else {
                            RoundedRectangle(cornerRadius: 8, style: .continuous).fill(ActionsBarPalette.indigoAccent)
                        }
                    } else if hoveredButton == .more {
                        if isCircular {
                            Circle().fill(theme.isDark ? Color.white.opacity(0.12) : Color.black.opacity(0.07))
                        } else {
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .fill(theme.isDark ? Color.white.opacity(0.10) : Color.black.opacity(0.06))
                        }
                    }
                }
                .contentShape(Rectangle())
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .frame(width: size.width, height: size.height)
        .accessibilityLabel("更多工具与操作")
        return hover(menu, target: .more, layout: layout)
            .popover(isPresented: styleBinding(for: actions), arrowEdge: .top) {
                if let openStyle, actions.contains(openStyle) { popoverContent(for: openStyle) }
            }
    }
}

private struct ToolbarTipAnchor: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        if let next = nextValue() { value = next }
    }
}
