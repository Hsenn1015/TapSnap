import AppKit
import QuartzCore
import TapSnapConfig

/// Visual feedback stays in the small toolbar layers. It does not redraw the frozen desktop.
final class SelectionActionBar: NSView {
    typealias Action = SelectionOverlayView.BarButton

    private static let verticalTitle = "纵向长截"
    private static let horizontalTitle = "横向长截"
    private static let directionFontSize: CGFloat = 13
    private static let iconSpace: CGFloat = 16 + 6
    private static let directionTextWidth = [verticalTitle, horizontalTitle].map {
        AnnotateDrawing.measure(AnnotateDrawing.attributedText($0, fontSize: directionFontSize, color: NSColor.white.cgColor)).width
    }.max() ?? 0
    static let directionButtonWidth = directionTextWidth + iconSpace + 2 * 16

    var style: ActionsBarStyle = .liquidGlass {
        didSet {
            guard style != oldValue else { return }
            applyStyle()
        }
    }

    private let backdrop = CALayer()
    private let tip = CALayer()
    private let tipLabel = CATextLayer()
    private var buttons: [Action: CALayer] = [:]
    private var showsDirections: Bool { buttons[.horizontalLongShot] != nil }
    private var confirmationTitle = "确认 ⏎"
    private var primaryAction: Action = .confirm

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = false
        layer?.isGeometryFlipped = false
        backdrop.borderWidth = 1
        backdrop.shadowColor = NSColor.black.cgColor
        backdrop.shadowOpacity = 0.34
        backdrop.shadowRadius = 10
        backdrop.shadowOffset = CGSize(width: 0, height: -3)
        layer?.addSublayer(backdrop)
        tip.backgroundColor = NSColor(white: 0.10, alpha: 0.97).cgColor
        tip.cornerRadius = 6
        tip.isHidden = true
        tip.addSublayer(tipLabel)
        layer?.addSublayer(tip)
        applyStyle()
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func update(frame: CGRect, buttons layout: [(action: Action, rect: CGRect)], primaryAction: Action,
                confirmationTitle: String) {
        if self.frame != frame { hideTip() }
        self.frame = frame
        self.primaryAction = primaryAction
        self.confirmationTitle = confirmationTitle
        let available = Set(layout.map(\.action))
        for action in Array(buttons.keys) where !available.contains(action) {
            buttons.removeValue(forKey: action)?.removeFromSuperlayer()
        }

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let outerRadius = outerCornerRadius(for: bounds)
        let buttonRadius = buttonCornerRadius
        backdrop.frame = bounds
        backdrop.cornerRadius = outerRadius
        backdrop.shadowPath = CGPath(roundedRect: bounds, cornerWidth: outerRadius, cornerHeight: outerRadius, transform: nil)
        for (action, rect) in layout {
            let button = buttons[action] ?? CALayer()
            if button.superlayer == nil {
                button.addSublayer(CATextLayer())
                layer?.insertSublayer(button, below: tip)
                buttons[action] = button
            }
            let local = rect.offsetBy(dx: -frame.minX, dy: -frame.minY)
            button.bounds = CGRect(origin: .zero, size: local.size)
            button.position = CGPoint(x: local.midX, y: local.midY)
            button.cornerRadius = buttonRadius
        }
        CATransaction.commit()
    }

    func updateFeedback(hovered: Action?, pressed: Action?, pending: Action?) {
        let accent = primaryAccentColor
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (action, button) in buttons {
            let isPressed = action == pressed && action == hovered
            let isHovered = action == hovered && pending == nil
            let isPending = action == pending
            let color: NSColor
            if action == primaryAction || isPending {
                color = isPressed ? (accent.blended(withFraction: 0.22, of: .black) ?? accent)
                    : (isHovered ? (accent.blended(withFraction: 0.14, of: .white) ?? accent) : accent)
            } else {
                let idle: CGFloat = action == .horizontalLongShot ? 0.09 : 0
                color = .white.withAlphaComponent(isPressed ? 0.26 : (isHovered ? 0.14 : idle))
            }
            let background = color.cgColor
            if button.backgroundColor != background {
                animate(button, key: "backgroundColor", from: button.presentation()?.backgroundColor ?? button.backgroundColor,
                        to: background, duration: 0.10)
                button.backgroundColor = background
            }

            let scale: CGFloat = isPressed && !reduced ? 0.94 : 1
            let transform = CATransform3DMakeScale(scale, scale, 1)
            if !CATransform3DEqualToTransform(button.transform, transform) {
                animate(button, key: "transform", from: NSValue(caTransform3D: button.presentation()?.transform ?? button.transform),
                        to: NSValue(caTransform3D: transform), duration: isPressed ? 0.07 : 0.13)
                button.transform = transform
            }
            button.opacity = pending == nil || isPending ? 1 : 0.45
            updateContent(of: button, action: action, pending: isPending)
        }
        CATransaction.commit()
    }

    func showTip(for action: Action, at button: CGRect, within screen: CGRect) {
        let title: String
        switch action {
        case .confirm: title = showsDirections ? "向下长截 ⏎" : confirmationTitle
        case .cancel: title = "取消框选 Esc"
        case .copy: title = "复制当前选区 ⌘C"
        case .longShot: title = "用当前选区开始长截图"
        case .horizontalLongShot: title = "用当前选区向右长截"
        case .record: title = "用当前选区开始录屏"
        }
        let width = min(screen.width - 12, action == .confirm || action == .cancel ? 104 : 140)
        let height: CGFloat = 25
        let x = min(max(screen.minX + 6, button.midX - width / 2), screen.maxX - width - 6)
        let below = frame.minY - height - 6
        let y = below >= screen.minY + 6 ? below : frame.maxY + 6
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        tip.frame = CGRect(x: x - frame.minX, y: min(y, screen.maxY - height - 6) - frame.minY,
                           width: width, height: height)
        configureLabel(tipLabel, in: tip.bounds, title: title, size: 11)
        tip.isHidden = false
        animate(tip, key: "opacity", from: 0, to: 1, duration: 0.12)
        CATransaction.commit()
    }

    func hideTip() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        tip.isHidden = true
        tip.removeAnimation(forKey: "opacity")
        CATransaction.commit()
    }

    private func title(for action: Action) -> String {
        switch action {
        case .confirm: return showsDirections ? Self.verticalTitle : confirmationTitle
        case .cancel: return showsDirections ? "取消" : "取消 ⎋"
        case .copy: return "复制 ⌘C"
        case .longShot: return "长截图"
        case .horizontalLongShot: return Self.horizontalTitle
        case .record: return "录屏"
        }
    }

    private func updateContent(of button: CALayer, action: Action, pending: Bool) {
        guard let label = button.sublayers?.first as? CATextLayer else { return }
        var rect = button.bounds
        let icon = button.sublayers?.last as? CAShapeLayer
        let padding = (rect.width - Self.directionTextWidth - Self.iconSpace) / 2
        if showsDirections, action != .cancel, !pending, padding >= 12 {
            let arrow = icon ?? Self.directionArrow(horizontal: action == .horizontalLongShot)
            if arrow.superlayer == nil { button.addSublayer(arrow) }
            arrow.position = CGPoint(x: padding + arrow.bounds.midX, y: rect.midY)
            rect = rect.insetBy(dx: padding, dy: 0)
            rect.origin.x += Self.iconSpace
            rect.size.width -= Self.iconSpace
        } else {
            icon?.removeFromSuperlayer()
        }
        label.opacity = showsDirections && action == .cancel ? 0.78 : 1
        configureLabel(label, in: rect, title: pending ? "处理中…" : title(for: action),
                       size: showsDirections ? Self.directionFontSize : 12)
    }

    private static func directionArrow(horizontal: Bool) -> CAShapeLayer {
        let arrow = CAShapeLayer()
        arrow.bounds = CGRect(x: 0, y: 0, width: 16, height: 16)
        let path = CGMutablePath()
        path.addLines(between: [CGPoint(x: 2, y: 8), CGPoint(x: 14, y: 8)])
        path.addLines(between: [CGPoint(x: 6, y: 4), CGPoint(x: 2, y: 8), CGPoint(x: 6, y: 12)])
        path.addLines(between: [CGPoint(x: 10, y: 4), CGPoint(x: 14, y: 8), CGPoint(x: 10, y: 12)])
        arrow.path = path
        arrow.setAffineTransform(CGAffineTransform(rotationAngle: horizontal ? 0 : .pi / 2))
        arrow.strokeColor = NSColor.white.cgColor
        arrow.fillColor = nil
        arrow.lineWidth = 1.7
        arrow.lineCap = .round
        arrow.lineJoin = .round
        return arrow
    }

    private func configureLabel(_ layer: CATextLayer, in bounds: CGRect, title: String, size: CGFloat) {
        let scale = window?.backingScaleFactor ?? 1
        let height = ceil(size * (showsDirections ? 1.2 : 1.45))
        layer.frame = CGRect(x: bounds.minX, y: ((bounds.height - height) * scale / 2).rounded() / scale,
                             width: bounds.width, height: height)
        layer.contentsScale = scale
        if (layer.string as? NSAttributedString)?.string != title {
            layer.string = AnnotateDrawing.attributedText(title, fontSize: size, color: NSColor.white.cgColor)
        }
        layer.alignmentMode = .center
        layer.isWrapped = false
    }

    private func animate(_ layer: CALayer, key: String, from: Any?, to: Any, duration: CFTimeInterval) {
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let animation = CABasicAnimation(keyPath: key)
        animation.fromValue = from
        animation.toValue = to
        animation.duration = duration
        animation.timingFunction = CAMediaTimingFunction(name: .easeOut)
        layer.add(animation, forKey: key)
    }

    private func outerCornerRadius(for rect: CGRect) -> CGFloat {
        switch style {
        case .liquidGlass, .compactMinimal: return min(rect.height / 2, 18)
        case .splitIslands: return 12
        case .dualTier: return 13
        case .precision: return 9
        }
    }

    private var buttonCornerRadius: CGFloat {
        switch style {
        case .liquidGlass, .compactMinimal: return 14
        case .splitIslands, .dualTier: return 8
        case .precision: return 6
        }
    }

    private var primaryAccentColor: NSColor {
        switch style {
        case .liquidGlass:
            return NSColor(srgbRed: 0.16, green: 0.46, blue: 0.96, alpha: 1)
        case .splitIslands:
            return NSColor(srgbRed: 0.14, green: 0.50, blue: 0.98, alpha: 1)
        case .dualTier:
            return NSColor(srgbRed: 0.39, green: 0.40, blue: 0.95, alpha: 1)
        case .precision:
            return NSColor(srgbRed: 0.976, green: 0.451, blue: 0.086, alpha: 1)
        case .compactMinimal:
            return NSColor(srgbRed: 0.04, green: 0.52, blue: 1.0, alpha: 1)
        }
    }

    private func applyStyle() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        switch style {
        case .liquidGlass:
            backdrop.backgroundColor = NSColor(srgbRed: 0.11, green: 0.14, blue: 0.22, alpha: 0.84).cgColor
            backdrop.borderColor = NSColor.white.withAlphaComponent(0.22).cgColor
        case .splitIslands:
            backdrop.backgroundColor = NSColor(srgbRed: 0.10, green: 0.11, blue: 0.14, alpha: 0.88).cgColor
            backdrop.borderColor = NSColor.white.withAlphaComponent(0.14).cgColor
        case .dualTier:
            backdrop.backgroundColor = NSColor(srgbRed: 0.09, green: 0.10, blue: 0.13, alpha: 0.92).cgColor
            backdrop.borderColor = NSColor.white.withAlphaComponent(0.14).cgColor
        case .precision:
            backdrop.backgroundColor = NSColor(srgbRed: 0.11, green: 0.12, blue: 0.14, alpha: 0.95).cgColor
            backdrop.borderColor = NSColor.white.withAlphaComponent(0.18).cgColor
        case .compactMinimal:
            backdrop.backgroundColor = NSColor(srgbRed: 0.08, green: 0.09, blue: 0.11, alpha: 0.82).cgColor
            backdrop.borderColor = NSColor.white.withAlphaComponent(0.15).cgColor
        }
        let radius = outerCornerRadius(for: bounds)
        backdrop.cornerRadius = radius
        if !bounds.isEmpty {
            backdrop.shadowPath = CGPath(roundedRect: bounds, cornerWidth: radius, cornerHeight: radius, transform: nil)
        }
        for button in buttons.values {
            button.cornerRadius = buttonCornerRadius
        }
        CATransaction.commit()
    }
}
