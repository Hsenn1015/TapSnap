import AppKit
import SwiftUI
import TapSnapConfig
import TapSnapIcons
import TapSnapTheme
import TapSnapUI

/// 工具栏展示环境：悬浮在选区下方（带毛玻璃与立体投影）或嵌入编辑器底栏。
public enum ActionsBarPresentation: Sendable, Equatable {
    case floating
    case embedded
}

/// 原生 macOS 窗口内毛玻璃背景（可实时模糊下方冻结截图画布）。
struct ToolbarVisualEffectBackdrop: NSViewRepresentable {
    var isDark: Bool

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.blendingMode = .withinWindow
        view.state = .active
        view.material = isDark ? .hudWindow : .popover
        view.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {
        view.material = isDark ? .hudWindow : .popover
        view.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
    }
}

/// 不同视觉风格对应的色彩与表面配置。
enum ActionsBarPalette {
    static let cobaltTop = Color(red: 0.23, green: 0.55, blue: 1.0)
    static let cobaltBottom = Color(red: 0.11, green: 0.39, blue: 0.95)
    static let teOrange = Color(red: 0.976, green: 0.451, blue: 0.086) // #f97316
    static let teOrangeHover = Color(red: 0.99, green: 0.54, blue: 0.20)
    static let indigoAccent = Color(red: 0.388, green: 0.400, blue: 0.945) // #6366f1
    static let appleBlue = Color(red: 0.04, green: 0.52, blue: 1.0) // #0a84ff
    static let recordRedDark = Color(red: 0.98, green: 0.44, blue: 0.52)
    static let recordRedLight = Color(red: 0.92, green: 0.22, blue: 0.32)
    static let privacyEmeraldDark = Color(red: 0.30, green: 0.85, blue: 0.64)
    static let privacyEmeraldLight = Color(red: 0.05, green: 0.60, blue: 0.42)

    static func iconColor(
        for action: ActionKind,
        style: ActionsBarStyle,
        theme: Theme,
        isSelected: Bool
    ) -> Color {
        if isSelected {
            switch style {
            case .liquidGlass:
                return theme.isDark ? Color(red: 0.08, green: 0.10, blue: 0.15) : Color(red: 0.05, green: 0.45, blue: 0.92)
            case .splitIslands:
                return theme.isDark ? Color(red: 0.49, green: 0.83, blue: 0.99) : Color(red: 0.02, green: 0.46, blue: 0.86)
            case .dualTier:
                return .white
            case .precision:
                return theme.isDark ? .white : Color(red: 0.08, green: 0.08, blue: 0.10)
            case .compactMinimal:
                return theme.isDark ? .white : Color(red: 0.07, green: 0.09, blue: 0.14)
            }
        }
        if action == .record {
            return theme.isDark ? recordRedDark : recordRedLight
        }
        if action == .privacy && (style == .liquidGlass || style == .dualTier || style == .compactMinimal) {
            return theme.isDark ? privacyEmeraldDark : privacyEmeraldLight
        }
        switch style {
        case .liquidGlass:
            return theme.isDark ? Color.white.opacity(0.92) : Color(red: 0.12, green: 0.16, blue: 0.24)
        case .splitIslands, .dualTier, .compactMinimal:
            return theme.isDark ? Color.white.opacity(0.90) : Color(red: 0.12, green: 0.15, blue: 0.22)
        case .precision:
            return theme.isDark ? Color(white: 0.86) : Color(red: 0.18, green: 0.18, blue: 0.20)
        }
    }

    static func dividerColor(style: ActionsBarStyle, theme: Theme) -> Color {
        switch style {
        case .liquidGlass:
            return theme.isDark ? Color.white.opacity(0.16) : Color.black.opacity(0.11)
        case .splitIslands, .dualTier, .compactMinimal:
            return theme.isDark ? Color.white.opacity(0.13) : Color.black.opacity(0.10)
        case .precision:
            return theme.isDark ? Color.white.opacity(0.15) : Color.black.opacity(0.14)
        }
    }

    /// 从完整的确认标题（如「复制 ⏎」「保存并复制 ⏎」「编辑 ⏎」）提取精炼的胶囊短文案。
    static func shortConfirmTitle(from raw: String, style: ActionsBarStyle) -> String {
        let stripped = raw
            .replacingOccurrences(of: "⏎", with: "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if style == .precision {
            if stripped.contains("复制") { return "COPY" }
            if stripped.contains("保存") { return "SAVE" }
            if stripped.contains("编辑") { return "EDIT" }
            if stripped.contains("完成") { return "DONE" }
            return "OK"
        }
        if stripped.contains("保存并复制") { return "保存" }
        if stripped.isEmpty { return "完成" }
        if stripped.count <= 3 { return stripped }
        return String(stripped.prefix(2))
    }
}

/// 五套视觉风格的通用容器外壳（承载毛玻璃、渐变表面、高光描边与悬浮阴影）。
struct ActionsBarSurfaceBackground: View {
    var style: ActionsBarStyle
    var theme: Theme
    var presentation: ActionsBarPresentation
    var cornerRadius: CGFloat? = nil

    var body: some View {
        let isDark = theme.isDark
        let floating = presentation == .floating

        switch style {
        case .liquidGlass:
            let shape = Capsule(style: .continuous)
            ZStack {
                if floating {
                    ToolbarVisualEffectBackdrop(isDark: isDark)
                }
                LinearGradient(
                    colors: isDark
                        ? [Color(red: 0.19, green: 0.24, blue: 0.35).opacity(floating ? 0.68 : 0.90),
                           Color(red: 0.10, green: 0.13, blue: 0.21).opacity(floating ? 0.78 : 0.95)]
                        : [Color.white.opacity(floating ? 0.85 : 0.96),
                           Color(red: 0.94, green: 0.97, blue: 1.0).opacity(floating ? 0.74 : 0.92)],
                    startPoint: .top,
                    endPoint: .bottom
                )
            }
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: isDark
                            ? [Color.white.opacity(0.28), Color.white.opacity(0.09)]
                            : [Color.white.opacity(0.96), Color.black.opacity(0.08)],
                        startPoint: .top,
                        endPoint: .bottom
                    ),
                    lineWidth: 1
                )
            }
            .shadow(
                color: floating
                    ? (isDark ? Color.black.opacity(0.42) : Color(red: 0.08, green: 0.14, blue: 0.26).opacity(0.16))
                    : .clear,
                radius: floating ? 14 : 0,
                y: floating ? 5 : 0
            )

        case .splitIslands:
            let radius = cornerRadius ?? 13
            let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
            ZStack {
                if floating {
                    ToolbarVisualEffectBackdrop(isDark: isDark)
                }
                (isDark
                    ? Color(red: 0.10, green: 0.11, blue: 0.14).opacity(floating ? 0.82 : 0.94)
                    : Color.white.opacity(floating ? 0.90 : 0.98))
            }
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    isDark ? Color.white.opacity(0.13) : Color.black.opacity(0.09),
                    lineWidth: 1
                )
            }
            .shadow(
                color: floating
                    ? (isDark ? Color.black.opacity(0.40) : Color(red: 0.08, green: 0.14, blue: 0.26).opacity(0.14))
                    : .clear,
                radius: floating ? 12 : 0,
                y: floating ? 4 : 0
            )

        case .dualTier:
            let radius = cornerRadius ?? 14
            let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
            ZStack {
                if floating {
                    ToolbarVisualEffectBackdrop(isDark: isDark)
                }
                (isDark
                    ? Color(red: 0.09, green: 0.10, blue: 0.13).opacity(floating ? 0.90 : 0.96)
                    : Color(red: 0.98, green: 0.985, blue: 0.995).opacity(floating ? 0.94 : 0.99))
            }
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    isDark ? Color.white.opacity(0.13) : Color.black.opacity(0.10),
                    lineWidth: 1
                )
            }
            .shadow(
                color: floating
                    ? (isDark ? Color.black.opacity(0.48) : Color(red: 0.08, green: 0.14, blue: 0.26).opacity(0.15))
                    : .clear,
                radius: floating ? 16 : 0,
                y: floating ? 6 : 0
            )

        case .precision:
            let radius = cornerRadius ?? 10
            let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
            LinearGradient(
                colors: isDark
                    ? [Color(red: 0.13, green: 0.14, blue: 0.16), Color(red: 0.085, green: 0.09, blue: 0.11)]
                    : [Color(red: 0.975, green: 0.97, blue: 0.955), Color(red: 0.925, green: 0.92, blue: 0.89)],
                startPoint: .top,
                endPoint: .bottom
            )
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: isDark
                            ? [Color.white.opacity(0.20), Color.white.opacity(0.08)]
                            : [Color.white.opacity(0.95), Color.black.opacity(0.14)],
                        startPoint: .top,
                        endPoint: .bottom
                    ),
                    lineWidth: 1
                )
            }
            .shadow(
                color: floating
                    ? (isDark ? Color.black.opacity(0.50) : Color.black.opacity(0.14))
                    : .clear,
                radius: floating ? 14 : 0,
                y: floating ? 5 : 0
            )

        case .compactMinimal:
            let shape = Capsule(style: .continuous)
            ZStack {
                if floating {
                    ToolbarVisualEffectBackdrop(isDark: isDark)
                }
                (isDark
                    ? Color(red: 0.08, green: 0.09, blue: 0.11).opacity(floating ? 0.78 : 0.92)
                    : Color.white.opacity(floating ? 0.84 : 0.97))
            }
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    isDark ? Color.white.opacity(0.14) : Color.black.opacity(0.09),
                    lineWidth: 0.75
                )
            }
            .shadow(
                color: floating
                    ? (isDark ? Color.black.opacity(0.36) : Color(red: 0.08, green: 0.14, blue: 0.26).opacity(0.12))
                    : .clear,
                radius: floating ? 12 : 0,
                y: floating ? 4 : 0
            )
        }
    }
}

/// 风格化分隔线。
struct StyledBarDivider: View {
    var style: ActionsBarStyle
    var theme: Theme
    var width: CGFloat
    var height: CGFloat = 18

    var body: some View {
        Rectangle()
            .fill(ActionsBarPalette.dividerColor(style: style, theme: theme))
            .frame(width: 1, height: height)
            .frame(width: width)
    }
}

/// 光学精密仪表左侧的三点工业防滑纹理。
struct PrecisionGripDots: View {
    var theme: Theme

    var body: some View {
        VStack(spacing: 3) {
            ForEach(0..<3, id: \.self) { _ in
                Circle()
                    .fill(theme.isDark ? Color.white.opacity(0.32) : Color.black.opacity(0.30))
                    .frame(width: 2.5, height: 2.5)
            }
        }
        .frame(width: ActionsBarLayout.precisionGripWidth)
        .accessibilityHidden(true)
    }
}

/// 风格化的标准图标按钮（支持 5 种风格的选中态、悬停态、LED 点与语义着色）。
struct StyledToolIconButton: View {
    var actionKind: ActionKind
    var style: ActionsBarStyle
    var theme: Theme
    var size: CGSize
    var isSelected: Bool
    var isEnabled: Bool
    var onTap: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: onTap) {
            ZStack {
                if style == .precision {
                    VStack(spacing: 2) {
                        IconView(
                            icon: actionKind.icon,
                            size: 14.5,
                            color: ActionsBarPalette.iconColor(for: actionKind, style: style, theme: theme, isSelected: isSelected)
                        )
                        Circle()
                            .fill(ActionsBarPalette.teOrange)
                            .frame(width: 3.5, height: 3.5)
                            .shadow(color: ActionsBarPalette.teOrange.opacity(0.85), radius: 2.5)
                            .opacity(isSelected ? 1 : 0)
                    }
                } else {
                    IconView(
                        icon: actionKind.icon,
                        size: style == .compactMinimal ? 15.5 : theme.metrics.iconSize,
                        color: ActionsBarPalette.iconColor(for: actionKind, style: style, theme: theme, isSelected: isSelected)
                    )
                }
            }
            .frame(width: size.width, height: size.height)
            .background { buttonBackground }
            .contentShape(Rectangle())
        }
        .buttonStyle(SnapPressStyle(scale: 0.92))
        .onHoverChange { isHovering = $0 }
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.35)
    }

    @ViewBuilder
    private var buttonBackground: some View {
        let isDark = theme.isDark
        switch style {
        case .liquidGlass:
            if isSelected {
                Circle()
                    .fill(Color.white)
                    .shadow(color: isDark ? Color.white.opacity(0.28) : Color.black.opacity(0.14), radius: 4, y: 1)
            } else if isHovering {
                Circle()
                    .fill(hoverFill)
            }

        case .splitIslands:
            let shape = RoundedRectangle(cornerRadius: 8.5, style: .continuous)
            if isSelected {
                shape
                    .fill(Color(red: 0.22, green: 0.66, blue: 0.98).opacity(isDark ? 0.22 : 0.13))
                    .overlay {
                        shape.strokeBorder(Color(red: 0.22, green: 0.66, blue: 0.98).opacity(isDark ? 0.42 : 0.32), lineWidth: 1)
                    }
            } else if isHovering {
                shape.fill(hoverFill)
            }

        case .dualTier:
            let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
            if isSelected {
                shape
                    .fill(ActionsBarPalette.indigoAccent)
                    .shadow(color: ActionsBarPalette.indigoAccent.opacity(0.38), radius: 4, y: 1)
            } else if isHovering {
                shape.fill(hoverFill)
            }

        case .precision:
            let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
            if isSelected {
                shape
                    .fill(isDark ? Color.black.opacity(0.45) : Color.white)
                    .overlay {
                        shape.strokeBorder(isDark ? Color.white.opacity(0.12) : Color.black.opacity(0.12), lineWidth: 0.75)
                    }
            } else if isHovering {
                shape.fill(isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.06))
            }

        case .compactMinimal:
            if isSelected {
                Circle()
                    .fill(isDark ? Color.white.opacity(0.18) : Color.black.opacity(0.10))
            } else if isHovering {
                Circle()
                    .fill(isDark ? Color.white.opacity(0.11) : Color.black.opacity(0.06))
            }
        }
    }

    private var hoverFill: Color {
        if actionKind == .record {
            return Color.red.opacity(theme.isDark ? 0.20 : 0.12)
        }
        if actionKind == .privacy && style == .liquidGlass {
            return Color.green.opacity(theme.isDark ? 0.18 : 0.12)
        }
        return theme.isDark ? Color.white.opacity(0.12) : Color.black.opacity(0.07)
    }
}

/// 双层工作台上排的「图标 + 短中文标签」动作芯片按钮。
struct DualTierLabeledChipButton: View {
    var actionKind: ActionKind
    var theme: Theme
    var width: CGFloat
    var isSelected: Bool
    var isEnabled: Bool
    var onTap: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: onTap) {
            HStack(spacing: 3.5) {
                IconView(
                    icon: actionKind.icon,
                    size: 12.5,
                    color: ActionsBarPalette.iconColor(for: actionKind, style: .dualTier, theme: theme, isSelected: isSelected)
                )
                Text(actionKind.shortTitle)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(isSelected ? .white : (theme.isDark ? Color.white.opacity(0.90) : Color(red: 0.14, green: 0.17, blue: 0.24)))
                    .lineLimit(1)
            }
            .frame(width: width, height: 28)
            .background {
                RoundedRectangle(cornerRadius: 7.5, style: .continuous)
                    .fill(backgroundFill)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(SnapPressStyle(scale: 0.94))
        .onHoverChange { isHovering = $0 }
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.35)
    }

    private var backgroundFill: Color {
        if isSelected { return ActionsBarPalette.indigoAccent }
        if isHovering { return theme.isDark ? Color.white.opacity(0.10) : Color.black.opacity(0.06) }
        return .clear
    }
}

/// 风格化取消按钮（支持普通 ✕ 与精密仪表 ESC 键帽）。
struct StyledCancelButton: View {
    var style: ActionsBarStyle
    var theme: Theme
    var width: CGFloat
    var height: CGFloat
    var showsKeycapText: Bool
    var onTap: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: onTap) {
            Group {
                if style == .precision && showsKeycapText {
                    Text("ESC")
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(theme.isDark ? Color(white: 0.84) : Color(white: 0.24))
                        .frame(width: width, height: 28)
                        .background {
                            RoundedRectangle(cornerRadius: 6, style: .continuous)
                                .fill(theme.isDark
                                    ? Color.white.opacity(isHovering ? 0.12 : 0.05)
                                    : Color.black.opacity(isHovering ? 0.10 : 0.04))
                                .overlay {
                                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                                        .strokeBorder(theme.isDark ? Color.white.opacity(0.14) : Color.black.opacity(0.14), lineWidth: 0.75)
                                }
                        }
                } else {
                    IconView(
                        icon: .close,
                        size: 13.5,
                        color: theme.isDark ? Color.white.opacity(isHovering ? 0.96 : 0.74) : Color.black.opacity(isHovering ? 0.88 : 0.62)
                    )
                    .frame(width: width, height: height)
                    .background {
                        if isHovering {
                            if style == .liquidGlass || style == .compactMinimal {
                                Circle().fill(theme.isDark ? Color.white.opacity(0.12) : Color.black.opacity(0.07))
                            } else {
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .fill(theme.isDark ? Color.white.opacity(0.10) : Color.black.opacity(0.07))
                            }
                        }
                    }
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(SnapPressStyle(scale: 0.92))
        .onHoverChange { isHovering = $0 }
    }
}

/// 风格化确认/主按钮（钴蓝胶囊 / 高对比按键胶囊 / 靛蓝按钮 / 工程橘键帽 / 苹果蓝圆钮）。
struct StyledConfirmButton: View {
    var style: ActionsBarStyle
    var theme: Theme
    var title: String
    var width: CGFloat
    var height: CGFloat
    var showsLabel: Bool
    var isEnabled: Bool
    var onTap: () -> Void

    @State private var isHovering = false

    var body: some View {
        let shortText = ActionsBarPalette.shortConfirmTitle(from: title, style: style)
        Button(action: onTap) {
            HStack(spacing: 4) {
                IconView(icon: .confirm, size: showsLabel ? 12.5 : 14, color: foregroundColor)
                if showsLabel {
                    Text(shortText)
                        .font(style == .precision
                            ? .system(size: 10.5, weight: .bold, design: .monospaced)
                            : .system(size: 11.5, weight: .semibold))
                        .foregroundStyle(foregroundColor)
                        .lineLimit(1)
                    if style == .splitIslands {
                        Text("⏎")
                            .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
                            .foregroundStyle(foregroundColor.opacity(0.75))
                            .padding(.horizontal, 3.5)
                            .padding(.vertical, 1)
                            .background(foregroundColor.opacity(0.14), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                    } else if style == .precision {
                        Text("⏎")
                            .font(.system(size: 10, weight: .semibold, design: .monospaced))
                            .foregroundStyle(foregroundColor.opacity(0.9))
                    }
                }
            }
            .frame(width: width, height: effectiveHeight)
            .background { confirmBackground }
            .contentShape(Rectangle())
        }
        .buttonStyle(SnapPressStyle(scale: 0.94))
        .onHoverChange { isHovering = $0 }
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.40)
    }

    private var effectiveHeight: CGFloat {
        switch style {
        case .liquidGlass: return showsLabel ? 30 : height
        case .splitIslands: return 30
        case .dualTier, .precision: return 28
        case .compactMinimal: return 30
        }
    }

    private var foregroundColor: Color {
        switch style {
        case .splitIslands:
            return theme.isDark ? Color(red: 0.07, green: 0.08, blue: 0.11) : .white
        case .liquidGlass, .dualTier, .precision, .compactMinimal:
            return .white
        }
    }

    @ViewBuilder
    private var confirmBackground: some View {
        switch style {
        case .liquidGlass:
            Capsule(style: .continuous)
                .fill(
                    LinearGradient(
                        colors: [ActionsBarPalette.cobaltTop, ActionsBarPalette.cobaltBottom],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                )
                .overlay {
                    Capsule(style: .continuous)
                        .strokeBorder(Color.white.opacity(isHovering ? 0.45 : 0.30), lineWidth: 0.75)
                }
                .brightness(isHovering ? 0.06 : 0)
                .shadow(color: ActionsBarPalette.cobaltBottom.opacity(0.42), radius: 6, y: 2)

        case .splitIslands:
            RoundedRectangle(cornerRadius: 8.5, style: .continuous)
                .fill(theme.isDark
                    ? Color.white.opacity(isHovering ? 0.90 : 1.0)
                    : Color(red: 0.11, green: 0.12, blue: 0.15).opacity(isHovering ? 0.88 : 1.0))

        case .dualTier:
            RoundedRectangle(cornerRadius: 7.5, style: .continuous)
                .fill(ActionsBarPalette.indigoAccent)
                .brightness(isHovering ? 0.07 : 0)
                .shadow(color: ActionsBarPalette.indigoAccent.opacity(0.36), radius: 5, y: 1.5)

        case .precision:
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(isHovering ? ActionsBarPalette.teOrangeHover : ActionsBarPalette.teOrange)
                .overlay {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(Color.white.opacity(0.28), lineWidth: 0.75)
                }
                .shadow(color: ActionsBarPalette.teOrange.opacity(0.34), radius: 5, y: 1.5)

        case .compactMinimal:
            Circle()
                .fill(ActionsBarPalette.appleBlue)
                .brightness(isHovering ? 0.07 : 0)
                .shadow(color: ActionsBarPalette.appleBlue.opacity(0.38), radius: 5, y: 1.5)
        }
    }
}

/// 极简折叠胶囊专属的「+ / −」展开收起按钮。
struct MinimalExpandToggleButton: View {
    var isExpanded: Bool
    var theme: Theme
    var onToggle: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: onToggle) {
            Image(systemName: isExpanded ? "minus" : "plus")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(theme.isDark ? Color.white.opacity(0.90) : Color(red: 0.14, green: 0.17, blue: 0.24))
                .frame(width: 30, height: 30)
                .background {
                    Circle().fill(backgroundFill)
                }
                .contentShape(Circle())
        }
        .buttonStyle(SnapPressStyle(scale: 0.92))
        .onHoverChange { isHovering = $0 }
    }

    private var backgroundFill: Color {
        if isExpanded {
            return theme.isDark ? Color.white.opacity(0.16) : Color.black.opacity(0.10)
        }
        if isHovering {
            return theme.isDark ? Color.white.opacity(0.11) : Color.black.opacity(0.06)
        }
        return .clear
    }
}
