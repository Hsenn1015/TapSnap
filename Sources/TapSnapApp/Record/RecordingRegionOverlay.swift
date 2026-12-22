import AppKit
import TapSnapConfig
import TapSnapScreen
import TapSnapSystem

/// 录制区域提示，不接收焦点或鼠标事件。
@MainActor
final class RecordingRegionOverlay: NSPanel {
    private let borderView: SelectionBorderView

    var isPaused: Bool {
        get { borderView.isPaused }
        set { borderView.isPaused = newValue }
    }

    init(rect: CGRect, screen: ScreenDescriptor, borderConfiguration: SelectionBorderConfiguration) {
        // 屏幕描述使用左上原点，AppKit 的全局和视图坐标使用左下原点。
        let desktopTop = NSScreen.screens.first?.frame.maxY ?? CGDisplayBounds(CGMainDisplayID()).height
        let frame = screen.appKitFrame(primaryDisplayHeight: desktopTop)
        borderView = SelectionBorderView(frame: CGRect(origin: .zero, size: frame.size))
        borderView.configuration = borderConfiguration
        let selection = CGRect(x: rect.minX, y: frame.height - rect.maxY, width: rect.width, height: rect.height)
        // 只在录制区域外画提示，贴边时也不让边线、光晕或取整后的半像素进入成片。
        let opening = selection.insetBy(dx: -1, dy: -1).integral
        if !opening.contains(borderView.bounds) {
            borderView.selectionRect = selection
            let path = CGMutablePath()
            path.addRect(borderView.bounds)
            path.addRect(opening.intersection(borderView.bounds))
            let mask = CAShapeLayer()
            mask.frame = borderView.bounds
            mask.path = path
            mask.fillRule = .evenOdd
            borderView.layer?.mask = mask
        }
        super.init(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        ignoresMouseEvents = true
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        level = .floating
        ScreenCaptureProtection.apply(to: self)
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        contentView = borderView
        setFrame(frame, display: false)
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    override func close() {
        borderView.stopAnimating()
        super.close()
    }
}
