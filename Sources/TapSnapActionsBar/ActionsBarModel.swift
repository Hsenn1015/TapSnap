import Foundation
import TapSnapConfig

/// 工具栏上可命中的控件标识（按钮、更多菜单、极简展开切换）。
public enum ActionsBarHitTarget: Hashable, Sendable {
    case action(ActionKind)
    case more
    case toggleExpand
}

/// 单个控件在工具栏坐标系内的布局槽位（SwiftUI 坐标：原点在左上角）。
public struct ActionsBarButtonSlot: Equatable, Sendable {
    public let target: ActionsBarHitTarget
    public let frame: CGRect

    public init(target: ActionsBarHitTarget, frame: CGRect) {
        self.target = target
        self.frame = frame
    }
}

/// 工具栏的分组与排序。
///
/// 模型保存工具顺序，并按可用宽度与所选视觉风格计算各组排布。
public struct ActionsBarModel: Codable, Hashable, Sendable {
    public var annotationTools: [ActionKind]
    public var outputActions: [ActionKind]
    /// 收进「更多」菜单的动作。
    public var overflow: [ActionKind]

    public init(
        annotationTools: [ActionKind] = ActionsBarModel.defaultAnnotationTools,
        outputActions: [ActionKind] = ActionsBarModel.defaultOutputActions,
        overflow: [ActionKind] = ActionsBarModel.defaultOverflow
    ) {
        self.annotationTools = annotationTools
        self.outputActions = outputActions
        self.overflow = overflow
    }

    public static let defaultAnnotationTools: [ActionKind] = [
        .arrow, .rectangle, .ellipse, .line, .pen, .text, .mosaic, .highlight,
        .serialNumber, .polygon, .spotlight, .eraser, .magnifier,
    ]

    public static let defaultOutputActions: [ActionKind] = [
        .privacy, .crop, .pin, .copy, .save, .print, .ocr, .translate,
    ]

    public static let defaultOverflow: [ActionKind] = [
        .qrCode, .longShot, .tableRecognize, .formula, .record, .watermark, .pathTag,
    ]

    private static let minimalCoreAnnotations: [ActionKind] = [.arrow, .rectangle, .text, .mosaic]
    private static let minimalCoreOutputs: [ActionKind] = [.pin, .ocr, .save]

    /// Collapse buttons into More without changing their order when the selected annotation changes.
    public func layout(
        availableWidth: CGFloat? = nil,
        priorityOutputs: Set<ActionKind> = [.copy, .save],
        fixedOutputs: Set<ActionKind> = [],
        showsHistory: Bool = true,
        style: ActionsBarStyle = .liquidGlass,
        isExpanded: Bool = false
    ) -> ActionsBarLayout {
        var annotations = annotationTools
        var outputs = outputActions

        let prefersConfirmLabel: Bool = switch style {
        case .liquidGlass:
            availableWidth.map { $0 >= 320 } ?? false
        case .splitIslands, .dualTier, .precision:
            availableWidth.map { $0 >= 300 } ?? true
        case .compactMinimal:
            false
        }

        if style == .compactMinimal, !isExpanded {
            let preferredAnn = Self.minimalCoreAnnotations.filter { annotations.contains($0) }
            annotations = preferredAnn.isEmpty ? Array(annotations.prefix(4)) : preferredAnn
            if annotationTools.isEmpty {
                outputs = Array(outputs.prefix(5))
            } else {
                let preferredOut = Self.minimalCoreOutputs.filter { outputs.contains($0) }
                let merged = preferredOut.isEmpty ? Array(outputs.prefix(3)) : preferredOut
                outputs = outputs.filter { merged.contains($0) }
            }
        }

        func build(
            ann: [ActionKind],
            out: [ActionKind],
            confirmLabel: Bool
        ) -> ActionsBarLayout {
            let visible = Set(ann + out)
            var seen = Set<ActionKind>()
            let hidden = (annotationTools + outputActions + overflow).filter {
                !visible.contains($0) && seen.insert($0).inserted
            }
            let hasToggle = style == .compactMinimal && (!hidden.isEmpty || isExpanded)
            return ActionsBarLayout(
                annotationTools: ann,
                outputActions: out,
                overflow: hidden,
                showsHistory: showsHistory,
                style: style,
                showsConfirmLabel: confirmLabel,
                isExpanded: isExpanded,
                hasExpandToggle: hasToggle
            )
        }

        guard let availableWidth, availableWidth.isFinite else {
            return build(ann: annotations, out: outputs, confirmLabel: prefersConfirmLabel)
        }

        if style == .dualTier {
            var currentAnn = annotations
            var currentOut = outputs
            var confirmLabel = prefersConfirmLabel
            var candidate = build(ann: currentAnn, out: currentOut, confirmLabel: confirmLabel)
            if candidate.width <= availableWidth { return candidate }

            // 先按优先级收敛上排输出按钮
            let collapsibleOutputs = currentOut.reversed().filter { !priorityOutputs.contains($0) }
                + currentOut.reversed().filter { priorityOutputs.contains($0) }
            for action in collapsibleOutputs where !fixedOutputs.contains(action) {
                if candidate.topRowWidth <= availableWidth { break }
                currentOut.removeAll { $0 == action }
                candidate = build(ann: currentAnn, out: currentOut, confirmLabel: confirmLabel)
            }
            if candidate.topRowWidth > availableWidth && confirmLabel {
                confirmLabel = false
                candidate = build(ann: currentAnn, out: currentOut, confirmLabel: false)
            }
            // 再收敛下排标注按钮
            let collapsibleAnn = Array(currentAnn.dropFirst(4).reversed()) + Array(currentAnn.prefix(4).reversed())
            for action in collapsibleAnn {
                if candidate.bottomRowWidth <= availableWidth { break }
                currentAnn.removeAll { $0 == action }
                candidate = build(ann: currentAnn, out: currentOut, confirmLabel: confirmLabel)
            }
            return candidate
        }

        var confirmLabel = prefersConfirmLabel
        let collapsible = outputs.reversed().filter { !priorityOutputs.contains($0) }
            + Array(annotations.dropFirst(4).reversed())
            + outputs.reversed().filter { priorityOutputs.contains($0) }
            + Array(annotations.prefix(4).reversed())
        for action in collapsible where !fixedOutputs.contains(action) {
            if build(ann: annotations, out: outputs, confirmLabel: confirmLabel).width <= availableWidth { break }
            annotations.removeAll { $0 == action }
            outputs.removeAll { $0 == action }
        }
        var result = build(ann: annotations, out: outputs, confirmLabel: confirmLabel)
        if result.width > availableWidth && confirmLabel {
            confirmLabel = false
            result = build(ann: annotations, out: outputs, confirmLabel: false)
        }
        return result
    }

    /// 悬停时的提示文字，带上该动作的快捷键。
    public func toolTip(for action: ActionKind, config: ConfigStore) -> String {
        let operation = OperationShortcut.action(action)
        if OperationShortcut.defaults[operation.id] != nil {
            return operation.displayTitle(in: config.settings)
        }
        guard let shortcut = action.shortcutAction,
              let binding = config.binding(for: shortcut)
        else {
            return action.title
        }
        return "\(action.title) \(binding.displayString)"
    }
}

/// The dock uses these same fixed button, divider, spacing and padding dimensions in its view.
public struct ActionsBarLayout: Equatable, Sendable {
    public let annotationTools: [ActionKind]
    public let outputActions: [ActionKind]
    public let overflow: [ActionKind]
    public let showsAnnotationDivider: Bool
    public let showsHistory: Bool
    public let style: ActionsBarStyle
    public let showsConfirmLabel: Bool
    public let isExpanded: Bool
    public let hasExpandToggle: Bool
    public let width: CGFloat
    public let height: CGFloat
    public let topRowWidth: CGFloat
    public let bottomRowWidth: CGFloat
    public let leftIslandWidth: CGFloat
    public let rightIslandWidth: CGFloat
    public let slots: [ActionsBarButtonSlot]

    public static let buttonSize: CGFloat = 28
    public static let spacing: CGFloat = 1
    public static let horizontalPadding: CGFloat = 6
    public static let confirmLeadingPadding: CGFloat = 2
    public static let dividerWidth: CGFloat = 7

    public static let splitIslandGap: CGFloat = 8
    public static let dualTierTopHeight: CGFloat = 38
    public static let dualTierBottomHeight: CGFloat = 36
    public static let dualTierLabelWidth: CGFloat = 30
    public static let precisionGripWidth: CGFloat = 10

    /// 双层工作台顶部带文字标签芯片的固定宽度。
    public static func dualTierChipWidth(for action: ActionKind) -> CGFloat {
        let count = action.shortTitle.count
        if count <= 2 { return 52 }
        if count == 3 { return 58 }
        return 66
    }

    public var isTwoRowDeck: Bool {
        style == .dualTier && (!annotationTools.isEmpty || showsHistory)
    }

    public var confirmButtonWidth: CGFloat {
        switch style {
        case .liquidGlass:
            return showsConfirmLabel ? 58 : Self.buttonSize
        case .splitIslands:
            return showsConfirmLabel ? 68 : 30
        case .dualTier:
            return showsConfirmLabel ? 58 : 28
        case .precision:
            return showsConfirmLabel ? 68 : 28
        case .compactMinimal:
            return 30
        }
    }

    public var cancelButtonWidth: CGFloat {
        switch style {
        case .precision:
            return showsConfirmLabel ? 36 : 28
        case .splitIslands, .compactMinimal:
            return 30
        case .liquidGlass, .dualTier:
            return Self.buttonSize
        }
    }

    /// 极简模式收起时「+」号展开按钮代替「更多」菜单显示在行内；展开后若有溢出再显示「更多」。
    public var showsMoreMenuButton: Bool {
        if style == .compactMinimal && !isExpanded {
            return false
        }
        return !overflow.isEmpty
    }

    init(
        annotationTools: [ActionKind],
        outputActions: [ActionKind],
        overflow: [ActionKind],
        showsHistory: Bool,
        style: ActionsBarStyle = .liquidGlass,
        showsConfirmLabel: Bool = false,
        isExpanded: Bool = false,
        hasExpandToggle: Bool = false
    ) {
        self.annotationTools = annotationTools
        self.outputActions = outputActions
        self.overflow = overflow
        self.showsHistory = showsHistory
        self.style = style
        self.showsConfirmLabel = showsConfirmLabel
        self.isExpanded = isExpanded
        self.hasExpandToggle = hasExpandToggle
        self.showsAnnotationDivider = showsHistory || !annotationTools.isEmpty

        let computed = Self.computeGeometry(
            annotationTools: annotationTools,
            outputActions: outputActions,
            overflow: overflow,
            showsAnnotationDivider: showsHistory || !annotationTools.isEmpty,
            showsHistory: showsHistory,
            style: style,
            showsConfirmLabel: showsConfirmLabel,
            isExpanded: isExpanded,
            hasExpandToggle: hasExpandToggle
        )
        self.width = computed.width
        self.height = computed.height
        self.topRowWidth = computed.topRowWidth
        self.bottomRowWidth = computed.bottomRowWidth
        self.leftIslandWidth = computed.leftIslandWidth
        self.rightIslandWidth = computed.rightIslandWidth
        self.slots = computed.slots
    }

    private struct ComputedGeometry {
        var width: CGFloat
        var height: CGFloat
        var topRowWidth: CGFloat
        var bottomRowWidth: CGFloat
        var leftIslandWidth: CGFloat
        var rightIslandWidth: CGFloat
        var slots: [ActionsBarButtonSlot]
    }

    private static func computeGeometry(
        annotationTools: [ActionKind],
        outputActions: [ActionKind],
        overflow: [ActionKind],
        showsAnnotationDivider: Bool,
        showsHistory: Bool,
        style: ActionsBarStyle,
        showsConfirmLabel: Bool,
        isExpanded: Bool,
        hasExpandToggle: Bool
    ) -> ComputedGeometry {
        var slots: [ActionsBarButtonSlot] = []
        let showsMore = !(style == .compactMinimal && !isExpanded) && !overflow.isEmpty

        switch style {
        case .liquidGlass:
            let height: CGFloat = 44
            let btn: CGFloat = Self.buttonSize
            let spacing: CGFloat = Self.spacing
            let pad: CGFloat = Self.horizontalPadding
            let div: CGFloat = Self.dividerWidth
            let confirmW: CGFloat = showsConfirmLabel ? 58 : btn
            let y = (height - btn) / 2
            var x = pad
            var itemCount = 0

            func appendItem(_ target: ActionsBarHitTarget, width: CGFloat = btn, leadingExtra: CGFloat = 0) {
                if itemCount > 0 { x += spacing }
                x += leadingExtra
                slots.append(ActionsBarButtonSlot(target: target, frame: CGRect(x: x, y: y, width: width, height: btn)))
                x += width
                itemCount += 1
            }
            func appendDivider() {
                if itemCount > 0 { x += spacing }
                x += div
                itemCount += 1
            }

            for action in annotationTools { appendItem(.action(action)) }
            if showsAnnotationDivider { appendDivider() }
            if showsHistory {
                appendItem(.action(.undo))
                appendItem(.action(.redo))
                appendDivider()
            }
            for action in outputActions { appendItem(.action(action)) }
            if showsMore { appendItem(.more) }
            appendDivider()
            appendItem(.action(.cancel))
            appendItem(.action(.confirm), width: confirmW, leadingExtra: Self.confirmLeadingPadding)

            let totalWidth = x + pad
            return ComputedGeometry(
                width: totalWidth, height: height,
                topRowWidth: totalWidth, bottomRowWidth: 0,
                leftIslandWidth: totalWidth, rightIslandWidth: 0,
                slots: slots
            )

        case .splitIslands:
            let height: CGFloat = 44
            let btn: CGFloat = 29
            let spacing: CGFloat = 2
            let leftPad: CGFloat = 6
            let rightPad: CGFloat = 5
            let div: CGFloat = 9
            let confirmW: CGFloat = showsConfirmLabel ? 68 : 30
            let cancelW: CGFloat = 30
            let y = (height - btn) / 2
            var x = leftPad
            var leftCount = 0

            func appendLeft(_ target: ActionsBarHitTarget) {
                if leftCount > 0 { x += spacing }
                slots.append(ActionsBarButtonSlot(target: target, frame: CGRect(x: x, y: y, width: btn, height: btn)))
                x += btn
                leftCount += 1
            }
            func appendLeftDivider() {
                if leftCount > 0 { x += spacing }
                x += div
                leftCount += 1
            }

            for action in annotationTools { appendLeft(.action(action)) }
            if showsAnnotationDivider { appendLeftDivider() }
            if showsHistory {
                appendLeft(.action(.undo))
                appendLeft(.action(.redo))
                appendLeftDivider()
            }
            for action in outputActions { appendLeft(.action(action)) }
            if showsMore { appendLeft(.more) }

            let leftW = leftCount > 0 ? (x + leftPad) : 0
            let gap: CGFloat = leftW > 0 ? Self.splitIslandGap : 0
            var rx = leftW + gap + rightPad
            let ry = (height - 30) / 2
            slots.append(ActionsBarButtonSlot(target: .action(.cancel), frame: CGRect(x: rx, y: ry, width: cancelW, height: 30)))
            rx += cancelW + 4
            slots.append(ActionsBarButtonSlot(target: .action(.confirm), frame: CGRect(x: rx, y: ry, width: confirmW, height: 30)))
            rx += confirmW + rightPad
            let rightW = rightPad + cancelW + 4 + confirmW + rightPad

            return ComputedGeometry(
                width: rx, height: height,
                topRowWidth: rx, bottomRowWidth: 0,
                leftIslandWidth: leftW, rightIslandWidth: rightW,
                slots: slots
            )

        case .dualTier:
            let twoRows = !annotationTools.isEmpty || showsHistory
            let topH: CGFloat = twoRows ? Self.dualTierTopHeight : 44
            let bottomH: CGFloat = twoRows ? Self.dualTierBottomHeight : 0
            let height = topH + bottomH
            let pad: CGFloat = 8
            let spacing: CGFloat = 2
            let chipH: CGFloat = 28
            let topY = (topH - chipH) / 2
            let confirmW: CGFloat = showsConfirmLabel ? 58 : 28

            // 先测量上排内容宽度（左组：输出动作 + 更多；右组：分隔线 + 取消 + 确认）
            var topLeftSlots: [ActionsBarButtonSlot] = []
            var tx = pad
            for action in outputActions {
                if !topLeftSlots.isEmpty { tx += spacing }
                let w = Self.dualTierChipWidth(for: action)
                topLeftSlots.append(ActionsBarButtonSlot(target: .action(action), frame: CGRect(x: tx, y: topY, width: w, height: chipH)))
                tx += w
            }
            if showsMore {
                if !topLeftSlots.isEmpty { tx += spacing }
                topLeftSlots.append(ActionsBarButtonSlot(target: .more, frame: CGRect(x: tx, y: topY, width: 28, height: chipH)))
                tx += 28
            }
            let topLeftEnd = tx
            let topRightGroupW: CGFloat = (topLeftSlots.isEmpty ? 0 : 9) + 28 + 4 + confirmW
            let naturalTopW = topLeftEnd + (topLeftSlots.isEmpty ? 0 : 4) + topRightGroupW + pad

            // 再测量下排内容宽度（标注工具 + 可选撤销重做）
            var bottomSlots: [ActionsBarButtonSlot] = []
            var bx = pad
            if twoRows {
                if !annotationTools.isEmpty {
                    bx += Self.dualTierLabelWidth + 4
                }
                let by = topH + (bottomH - 28) / 2
                for action in annotationTools {
                    if !bottomSlots.isEmpty { bx += spacing }
                    bottomSlots.append(ActionsBarButtonSlot(target: .action(action), frame: CGRect(x: bx, y: by, width: 28, height: 28)))
                    bx += 28
                }
                if showsHistory {
                    if !bottomSlots.isEmpty { bx += 9 }
                    bottomSlots.append(ActionsBarButtonSlot(target: .action(.undo), frame: CGRect(x: bx, y: by, width: 28, height: 28)))
                    bx += 28 + spacing
                    bottomSlots.append(ActionsBarButtonSlot(target: .action(.redo), frame: CGRect(x: bx, y: by, width: 28, height: 28)))
                    bx += 28
                }
                bx += pad
            }
            let naturalBottomW = twoRows ? bx : 0
            let totalWidth = max(naturalTopW, naturalBottomW)

            // 将上排右侧的取消/确认贴右对齐到 totalWidth
            slots.append(contentsOf: topLeftSlots)
            let confirmX = totalWidth - pad - confirmW
            let cancelX = confirmX - 4 - 28
            slots.append(ActionsBarButtonSlot(target: .action(.cancel), frame: CGRect(x: cancelX, y: topY, width: 28, height: chipH)))
            slots.append(ActionsBarButtonSlot(target: .action(.confirm), frame: CGRect(x: confirmX, y: topY, width: confirmW, height: chipH)))
            slots.append(contentsOf: bottomSlots)

            return ComputedGeometry(
                width: totalWidth, height: height,
                topRowWidth: naturalTopW, bottomRowWidth: naturalBottomW,
                leftIslandWidth: totalWidth, rightIslandWidth: 0,
                slots: slots
            )

        case .precision:
            let height: CGFloat = 44
            let btnW: CGFloat = 29
            let btnH: CGFloat = 32
            let spacing: CGFloat = 2
            let pad: CGFloat = 7
            let div: CGFloat = 9
            let cancelW: CGFloat = showsConfirmLabel ? 36 : 28
            let confirmW: CGFloat = showsConfirmLabel ? 68 : 28
            let y = (height - btnH) / 2
            var x = pad + Self.precisionGripWidth + 3
            var itemCount = 0

            func appendItem(_ target: ActionsBarHitTarget, width: CGFloat = btnW, extraLeading: CGFloat = 0) {
                if itemCount > 0 { x += spacing }
                x += extraLeading
                slots.append(ActionsBarButtonSlot(target: target, frame: CGRect(x: x, y: y, width: width, height: btnH)))
                x += width
                itemCount += 1
            }
            func appendDivider() {
                if itemCount > 0 { x += spacing }
                x += div
                itemCount += 1
            }

            for action in annotationTools { appendItem(.action(action)) }
            if showsAnnotationDivider { appendDivider() }
            if showsHistory {
                appendItem(.action(.undo))
                appendItem(.action(.redo))
                appendDivider()
            }
            for action in outputActions { appendItem(.action(action)) }
            if showsMore { appendItem(.more) }
            appendDivider()
            appendItem(.action(.cancel), width: cancelW)
            appendItem(.action(.confirm), width: confirmW, extraLeading: 2)

            let totalWidth = x + pad
            return ComputedGeometry(
                width: totalWidth, height: height,
                topRowWidth: totalWidth, bottomRowWidth: 0,
                leftIslandWidth: totalWidth, rightIslandWidth: 0,
                slots: slots
            )

        case .compactMinimal:
            let height: CGFloat = 42
            let btn: CGFloat = 30
            let spacing: CGFloat = 2
            let pad: CGFloat = 6
            let div: CGFloat = 9
            let y = (height - btn) / 2
            var x = pad
            var itemCount = 0

            func appendItem(_ target: ActionsBarHitTarget, extraLeading: CGFloat = 0) {
                if itemCount > 0 { x += spacing }
                x += extraLeading
                slots.append(ActionsBarButtonSlot(target: target, frame: CGRect(x: x, y: y, width: btn, height: btn)))
                x += btn
                itemCount += 1
            }
            func appendDivider() {
                if itemCount > 0 { x += spacing }
                x += div
                itemCount += 1
            }

            for action in annotationTools { appendItem(.action(action)) }
            if showsAnnotationDivider { appendDivider() }
            if showsHistory {
                appendItem(.action(.undo))
                appendItem(.action(.redo))
                appendDivider()
            }
            for action in outputActions { appendItem(.action(action)) }
            if showsMore { appendItem(.more) }
            if hasExpandToggle { appendItem(.toggleExpand) }
            appendDivider()
            appendItem(.action(.cancel))
            appendItem(.action(.confirm), extraLeading: 2)

            let totalWidth = x + pad
            return ComputedGeometry(
                width: totalWidth, height: height,
                topRowWidth: totalWidth, bottomRowWidth: 0,
                leftIslandWidth: totalWidth, rightIslandWidth: 0,
                slots: slots
            )
        }
    }

    /// 命中测试（输入为工具栏左上角原点坐标）。
    public func slot(atTopLeftPoint point: CGPoint) -> ActionsBarButtonSlot? {
        slots.first { $0.frame.contains(point) }
    }
}
