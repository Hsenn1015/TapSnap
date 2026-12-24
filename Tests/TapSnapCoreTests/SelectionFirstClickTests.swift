import AppKit
import XCTest
import TapSnapScreen
@testable import TapSnapApp

@MainActor
final class SelectionFirstClickTests: XCTestCase {
    private func makeOverlay(activatesApp: Bool = false) -> (SelectionOverlayWindow, SelectionOverlayView) {
        _ = NSApplication.shared
        let bounds = CGRect(x: 0, y: 0, width: 400, height: 300)
        let screen = ScreenDescriptor(id: 1, frame: bounds, visibleFrame: bounds,
                                      scale: 1, isMain: true, localizedName: "Test")
        let window = SelectionOverlayWindow(screen: screen, activatesApp: activatesApp)
        window.isReleasedWhenClosed = false
        let view = SelectionOverlayView(frame: bounds)
        window.contentView = view
        window.makeFirstResponder(view)
        return (window, view)
    }

    private func mouse(_ type: NSEvent.EventType, at point: CGPoint, window: NSWindow) throws -> NSEvent {
        try XCTUnwrap(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [],
                                         timestamp: 0, windowNumber: window.windowNumber, context: nil,
                                         eventNumber: 1, clickCount: 1, pressure: 1))
    }

    private func waitForPreview(_ rect: CGRect, in view: SelectionOverlayView,
                                file: StaticString = #filePath, line: UInt = #line) async throws {
        for _ in 0..<50 where view.snapPreview != rect {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertEqual(view.snapPreview, rect, file: file, line: line)
    }

    func testNonKeyOverlayAcceptsFirstPressAtHitView() throws {
        let (window, view) = makeOverlay()
        defer { window.contentView = nil; window.close() }
        XCTAssertTrue(window.styleMask.contains(.nonactivatingPanel))
        XCTAssertFalse(window.isKeyWindow)
        XCTAssertFalse(window.isVisible)
        let point = CGPoint(x: 80, y: 90)
        let hit = try XCTUnwrap(view.hitTest(point))
        XCTAssertTrue(hit === view)
        XCTAssertTrue(hit.acceptsFirstMouse(for: try mouse(.leftMouseDown, at: point, window: window)),
                      "未激活覆盖层的首击必须交给选区视图，不能只用于激活窗口")
        XCTAssertTrue(hit.needsPanelToBecomeKey, "点击的屏幕需要接收 Enter/Esc，而不是留给另一块屏幕")
    }

    func testRemoteCaptureCanTakeFocusWithoutChangingOrdinaryCapture() {
        XCTAssertTrue(CaptureCoordinator.shouldActivateOverlay(for: .edit, bundleID: "com.netease.uuremote"))
        let helper = URL(fileURLWithPath: "/Applications/UURemote.app/Contents/Helpers/Window")
        XCTAssertTrue(CaptureCoordinator.shouldActivateOverlay(for: .pin, bundleID: nil, executableURL: helper))
        XCTAssertTrue(CaptureCoordinator.shouldActivateOverlay(for: .quickCapture, bundleID: "com.youqu.todesk.mac"))
        XCTAssertTrue(CaptureCoordinator.shouldActivateOverlay(for: .edit, bundleID: "com.carriez.rustdesk"))
        XCTAssertFalse(CaptureCoordinator.shouldActivateOverlay(for: .edit, bundleID: "com.apple.finder"))
        XCTAssertFalse(CaptureCoordinator.shouldActivateOverlay(for: .quickOCR, bundleID: "com.netease.uuremote"))
        XCTAssertFalse(CaptureCoordinator.shouldActivateOverlay(for: .longShot, bundleID: nil, executableURL: helper))
        XCTAssertFalse(CaptureCoordinator.shouldActivateOverlay(for: .edit, bundleID: nil))
        let (window, _) = makeOverlay(activatesApp: true)
        defer { window.contentView = nil; window.close() }
        XCTAssertFalse(window.styleMask.contains(.nonactivatingPanel))
        XCTAssertTrue(window.canBecomeKey)
        XCTAssertFalse(window.ignoresMouseEvents)
    }

    func testFirstDragAndEnterAtHitViewConfirmSelection() throws {
        let (window, view) = makeOverlay()
        defer { window.contentView = nil; window.close() }
        let rect = CGRect(x: 80, y: 90, width: 160, height: 100)
        let hit = try XCTUnwrap(view.hitTest(rect.origin))
        let down = try mouse(.leftMouseDown, at: rect.origin, window: window)
        XCTAssertTrue(hit.acceptsFirstMouse(for: down))
        // 离屏窗口不运行系统激活路径；在真实命中对象上检查首轮交互与确认坐标。
        hit.mouseDown(with: down)
        hit.mouseDragged(with: try mouse(.leftMouseDragged, at: CGPoint(x: rect.maxX - 3, y: rect.maxY - 4), window: window))
        hit.mouseUp(with: try mouse(.leftMouseUp, at: CGPoint(x: rect.maxX, y: rect.maxY), window: window))
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        XCTAssertEqual(border.selectionRect, rect, "首轮按下、拖动、松开即应完成框选")
        var confirmed: CGRect?
        view.onFinish = { confirmed = $0 }
        let enter = try XCTUnwrap(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
                                                 timestamp: 0, windowNumber: window.windowNumber, context: nil,
                                                 characters: "\r", charactersIgnoringModifiers: "\r",
                                                 isARepeat: false, keyCode: 36))
        window.firstResponder?.keyDown(with: enter)
        XCTAssertEqual(confirmed, rect)
        XCTAssertFalse(window.isVisible, "测试不显示窗口或向系统发送输入")
    }

    func testMoveBetweenPressAndReleasePreviewsDragButHoverDoesNotSelect() throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        let start = CGPoint(x: 80, y: 90)
        let end = CGPoint(x: 240, y: 190)
        view.mouseMoved(with: try mouse(.mouseMoved, at: start, window: window))
        XCTAssertNil(border.selectionRect)
        view.mouseDown(with: try mouse(.leftMouseDown, at: start, window: window))
        view.mouseMoved(with: try mouse(.mouseMoved, at: end, window: window))
        XCTAssertEqual(border.selectionRect, CGRect(x: 80, y: 90, width: 160, height: 100))
        view.mouseUp(with: try mouse(.leftMouseUp, at: end, window: window))
        view.mouseMoved(with: try mouse(.mouseMoved, at: .zero, window: window))
        XCTAssertEqual(border.selectionRect, CGRect(x: 80, y: 90, width: 160, height: 100))
    }

    func testRemoteSessionDragOnNonactivatingMacOverlayWithoutHardwarePress() throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        var button = CaptureCoordinator.RemoteDragButton(includeHardware: false)
        let start = CGPoint(x: 80, y: 90)
        let end = CGPoint(x: 240, y: 190)
        var finishes = 0
        view.onSelectionChange = { _, _, dragging in if !dragging { finishes += 1 } }
        XCTAssertNil(button.sample(hardware: false, session: false))
        XCTAssertEqual(button.sample(hardware: false, session: true), .down)
        view.sampleRemoteDrag(from: start, to: start, pressed: true)
        XCTAssertEqual(button.sample(hardware: false, session: true), .dragged)
        view.sampleRemoteDrag(from: start, to: end, pressed: true)
        XCTAssertEqual(border.selectionRect, CGRect(x: 80, y: 90, width: 160, height: 100))
        XCTAssertEqual(button.sample(hardware: false, session: false), .up)
        view.sampleRemoteDrag(from: start, to: end, pressed: false)
        view.mouseUp(with: try mouse(.leftMouseUp, at: end, window: window))
        XCTAssertEqual(finishes, 1)
    }

    func testRemoteSamplingIgnoresHeldButtonAndOrdinaryHardware() {
        var button = CaptureCoordinator.RemoteDragButton(includeHardware: false)
        XCTAssertNil(button.sample(hardware: false, session: true))
        XCTAssertNil(button.sample(hardware: false, session: false))
        XCTAssertNil(button.sample(hardware: true, session: true))
        XCTAssertNil(button.sample(hardware: false, session: true))
        XCTAssertNil(button.sample(hardware: false, session: false))
        XCTAssertEqual(button.sample(hardware: false, session: true), .down)
        XCTAssertEqual(button.sample(hardware: true, session: false), .up)
        XCTAssertNil(button.sample(hardware: false, session: false))
    }

    func testRemoteWindowHardwareReleaseCannotBecomeSecondSessionPress() {
        var button = CaptureCoordinator.RemoteDragButton(includeHardware: true)
        XCTAssertNil(button.sample(hardware: false, session: false))
        XCTAssertEqual(button.sample(hardware: true, session: true), .down)
        XCTAssertEqual(button.sample(hardware: true, session: false), .dragged)
        XCTAssertEqual(button.sample(hardware: false, session: true), .up)
        XCTAssertNil(button.sample(hardware: false, session: true))
        XCTAssertNil(button.sample(hardware: false, session: false))
        XCTAssertEqual(button.sample(hardware: false, session: true), .down)
        XCTAssertEqual(button.sample(hardware: false, session: false), .up)
    }

    func testRemoteDragWithoutAppKitEventsUsesOriginalAnchorAndFinishesOnce() throws {
        let (window, view) = makeOverlay(activatesApp: true)
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        let start = CGPoint(x: 80, y: 90)
        let end = CGPoint(x: 240, y: 190)
        var finishes: [CGRect?] = []
        view.confirmsOnRelease = true
        view.onFinish = { finishes.append($0) }
        view.sampleRemoteDrag(from: start, to: end, pressed: true)
        XCTAssertEqual(border.selectionRect, CGRect(x: 80, y: 90, width: 160, height: 100))
        XCTAssertTrue(finishes.isEmpty)
        view.mouseDown(with: try mouse(.leftMouseDown, at: end, window: window))
        view.sampleRemoteDrag(from: start, to: CGPoint(x: 260, y: 200), pressed: false)
        view.mouseUp(with: try mouse(.leftMouseUp, at: end, window: window))
        XCTAssertEqual(finishes, [CGRect(x: 80, y: 90, width: 180, height: 110)])
    }

    func testRemoteSamplesIgnoreClicksAndRespectExistingSelection() throws {
        let (window, view) = makeOverlay(activatesApp: true)
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        let start = CGPoint(x: 80, y: 90)
        let end = CGPoint(x: 240, y: 190)
        view.windowRegions = [view.bounds]
        view.sampleRemoteDrag(from: start, to: CGPoint(x: 82, y: 91), pressed: true)
        view.sampleRemoteDrag(from: start, to: end, pressed: false)
        view.sampleRemoteDrag(from: nil, to: end, pressed: true)
        XCTAssertNil(border.selectionRect)
        view.mouseDown(with: try mouse(.leftMouseDown, at: start, window: window))
        view.sampleRemoteDrag(from: nil, to: end, pressed: true)
        view.sampleRemoteDrag(from: nil, to: end, pressed: false)
        let rect = CGRect(x: 80, y: 90, width: 160, height: 100)
        XCTAssertEqual(border.selectionRect, rect)
        XCTAssertFalse(view.canStartRemoteSelection)
        view.sampleRemoteDrag(from: end, to: .zero, pressed: true)
        view.sampleRemoteDrag(from: end, to: .zero, pressed: false)
        XCTAssertEqual(border.selectionRect, rect)
    }

    func testRemoteDragStaysOnOriginalViewAcrossDisplays() throws {
        let (window, view) = makeOverlay(activatesApp: true)
        let (otherWindow, otherView) = makeOverlay(activatesApp: true)
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        defer { otherView.stopBorderAnimation(); otherWindow.contentView = nil; otherWindow.close() }
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        let start = CGPoint(x: 25, y: 80)
        let end = CGPoint(x: -85, y: 120)
        view.desktopDragBounds = CGRect(x: -400, y: 0, width: 800, height: 300)
        var finishes = 0
        view.onSelectionChange = { _, _, dragging in if !dragging { finishes += 1 } }
        let views = [otherView, view]
        let number = otherWindow.windowNumber
        XCTAssertTrue(CaptureCoordinator.remoteDragTarget(in: views, windowNumber: number) === otherView)
        view.mouseDown(with: try mouse(.leftMouseDown, at: start, window: window))
        otherView.synchronizeSelection(nil, showToolbar: false, dragging: true)
        let target = try XCTUnwrap(CaptureCoordinator.remoteDragTarget(in: views, windowNumber: number))
        XCTAssertTrue(target === view)
        target.sampleRemoteDrag(from: nil, to: end, pressed: true)
        target.sampleRemoteDrag(from: nil, to: end, pressed: false)
        view.mouseUp(with: try mouse(.leftMouseUp, at: end, window: window))
        XCTAssertEqual(border.selectionRect, CGRect(x: -85, y: 80, width: 110, height: 40))
        XCTAssertEqual(finishes, 1)
    }

    func testFirstClickSnapsToSmallestDetectedRegion() throws {
        let (window, view) = makeOverlay()
        defer { window.contentView = nil; window.close() }
        let inner = CGRect(x: 80, y: 90, width: 160, height: 100)
        view.snapRegions = [view.bounds.insetBy(dx: 10, dy: 10), inner].map {
            SelectionSnapRegion(bounds: $0, confidence: 0.9)
        }
        let point = CGPoint(x: inner.midX, y: inner.midY)
        let hit = try XCTUnwrap(view.hitTest(point))
        let down = try mouse(.leftMouseDown, at: point, window: window)
        XCTAssertTrue(hit.acceptsFirstMouse(for: down))
        hit.mouseDown(with: down)
        hit.mouseUp(with: try mouse(.leftMouseUp, at: point, window: window))
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        XCTAssertEqual(border.selectionRect, inner)
    }

    func testHoverPreviewsFrontWindowAndClickKeepsThePreviewWhenDetectionArrives() throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let front = CGRect(x: 100, y: 80, width: 200, height: 150)
        let back = CGRect(x: 25, y: 30, width: 300, height: 230)
        let point = CGPoint(x: 155, y: 130)
        view.windowRegions = [front, back]

        view.mouseMoved(with: try mouse(.mouseMoved, at: point, window: window))
        XCTAssertEqual(view.snapPreview, front)
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        XCTAssertNil(border.selectionRect, "悬停只预览，不能提前进入已选中状态")

        view.mouseDown(with: try mouse(.leftMouseDown, at: point, window: window))
        view.snapRegions = [SelectionSnapRegion(bounds: CGRect(x: 130, y: 110, width: 60, height: 40), confidence: 1)]
        view.mouseUp(with: try mouse(.leftMouseUp, at: point, window: window))
        XCTAssertEqual(border.selectionRect, front)
        XCTAssertNil(view.snapPreview)
    }

    func testSnapPrefersCredibleControlInsideFrontWindow() {
        let bounds = CGRect(x: 0, y: 0, width: 400, height: 300)
        let front = CGRect(x: 100, y: 80, width: 200, height: 150)
        let point = CGPoint(x: 155, y: 130)
        let crossing = SelectionSnapRegion(bounds: CGRect(x: 75, y: 110, width: 90, height: 35), confidence: 1)
        let tiny = SelectionSnapRegion(bounds: CGRect(x: 150, y: 125, width: 10, height: 10), confidence: 1)
        let weak = SelectionSnapRegion(bounds: CGRect(x: 140, y: 115, width: 30, height: 25), confidence: 0.7)
        let control = SelectionSnapRegion(bounds: CGRect(x: 120, y: 100, width: 100, height: 65), confidence: 0.95)
        let noise = [crossing, tiny]

        XCTAssertEqual(SelectionSnap.target(at: point, in: bounds, windows: [front, bounds], detected: noise), front)
        XCTAssertEqual(SelectionSnap.target(at: point, in: bounds, windows: [front, bounds],
                                           detected: noise + [weak, control]), control.bounds)
        XCTAssertNil(SelectionSnap.target(at: CGPoint(x: 60, y: 60), in: bounds, windows: [front], detected: []))
    }

    func testWindowEdgeJitterKeepsPreviewAndClickUntilPointerMovesAcross() throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let front = CGRect(x: 100, y: 80, width: 200, height: 150)
        let back = CGRect(x: 25, y: 30, width: 300, height: 230)
        view.windowRegions = [front, back]

        for x: CGFloat in [75, 99, 101, 98, 102] {
            view.previewSnap(at: CGPoint(x: x, y: 120))
            XCTAssertEqual(view.snapPreview, back)
        }
        for x: CGFloat in [115, 101, 99] {
            view.previewSnap(at: CGPoint(x: x, y: 120))
            XCTAssertEqual(view.snapPreview, front)
        }
        let point = CGPoint(x: 99, y: 120)
        view.mouseDown(with: try mouse(.leftMouseDown, at: point, window: window))
        view.mouseUp(with: try mouse(.leftMouseUp, at: point, window: window))
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        XCTAssertEqual(border.selectionRect, front)
    }

    func testGapBetweenWindowsDoesNotPreviewFullScreen() {
        let view = SelectionOverlayView(frame: CGRect(x: 0, y: 0, width: 400, height: 300))
        view.windowRegions = [CGRect(x: 0, y: 0, width: 180, height: 300),
                              CGRect(x: 220, y: 0, width: 180, height: 300)]
        view.previewSnap(at: CGPoint(x: 170, y: 120))
        view.previewSnap(at: CGPoint(x: 200, y: 120))
        XCTAssertNil(view.snapPreview)
    }

    func testHoveringOverCoveredControlSwitchesToFrontWindow() async throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let front = CGRect(x: 100, y: 80, width: 200, height: 150)
        let control = CGRect(x: 60, y: 100, width: 110, height: 50)
        view.windowRegions = [front, view.bounds]
        view.accessibilitySnapHierarchyLookup = { point in front.contains(point) ? [] : [control] }
        for x: CGFloat in [120, 172] {
            view.previewSnap(at: CGPoint(x: 80, y: 125))
            try await waitForPreview(control, in: view)
            view.previewSnap(at: CGPoint(x: x, y: 125))
            XCTAssertEqual(view.snapPreview, front)
        }
    }

    func testSmallCrossingSettlesOnFrontWindowDespitePendingLookupBehindIt() async throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let front = CGRect(x: 100, y: 80, width: 200, height: 150)
        let control = CGRect(x: 60, y: 100, width: 150, height: 50)
        view.windowRegions = [front, view.bounds]
        view.accessibilitySnapHierarchyLookup = { point in front.contains(point) ? [] : [control] }
        view.previewSnap(at: CGPoint(x: 99, y: 125))
        view.previewSnap(at: CGPoint(x: 101, y: 125))
        XCTAssertEqual(view.snapPreview, view.bounds)
        try await waitForPreview(front, in: view)
    }

    func testDetectedRegionsRefineOnlyAfterHoverAndResistEdgeJitter() async throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let outer = view.bounds.insetBy(dx: 20, dy: 20)
        let left = CGRect(x: 60, y: 100, width: 100, height: 50)
        let right = left.offsetBy(dx: 100, dy: 0)
        view.windowRegions = [outer]
        view.previewSnap(at: CGPoint(x: 100, y: 120))
        view.snapRegions = [left, right].map { SelectionSnapRegion(bounds: $0, confidence: 1) }
        view.previewSnap(at: CGPoint(x: 200, y: 120))
        XCTAssertEqual(view.snapPreview, outer, "移动过程中不应逐个闪过内部区域")
        try await waitForPreview(right, in: view)
        view.previewSnap(at: CGPoint(x: 159, y: 120))
        XCTAssertEqual(view.snapPreview, right)
        try await waitForPreview(left, in: view)
    }

    func testHoverCanRefineInsideAnAlreadyDetectedPanel() async throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let panel = CGRect(x: 50, y: 40, width: 300, height: 200)
        let button = CGRect(x: 140, y: 100, width: 90, height: 40)
        view.windowRegions = [view.bounds]
        view.snapRegions = [SelectionSnapRegion(bounds: panel, confidence: 1)]
        view.accessibilitySnapHierarchyLookup = { button.contains($0) ? [button] : [] }
        view.previewSnap(at: CGPoint(x: 80, y: 120))
        try await waitForPreview(panel, in: view)
        view.previewSnap(at: CGPoint(x: 180, y: 120))
        XCTAssertEqual(view.snapPreview, panel)
        try await waitForPreview(button, in: view)
    }

    func testWheelSelectionSurvivesLateDetection() throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let point = CGPoint(x: 160, y: 120)
        view.windowRegions = [view.bounds.insetBy(dx: 20, dy: 20)]
        view.previewSnap(at: point)
        let wheel = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1,
                                          wheel1: 1, wheel2: 0, wheel3: 0))
        wheel.location = CGPoint(x: point.x, y: CGDisplayBounds(CGMainDisplayID()).height - point.y)
        view.scrollWheel(with: try XCTUnwrap(NSEvent(cgEvent: wheel)))
        XCTAssertEqual(view.snapPreview, view.bounds)
        view.snapRegions = [SelectionSnapRegion(bounds: CGRect(x: 110, y: 100, width: 100, height: 40), confidence: 1)]
        XCTAssertEqual(view.snapPreview, view.bounds)
        let click = CGPoint(x: point.x + 12, y: point.y)
        view.previewSnap(at: click)
        view.mouseDown(with: try mouse(.leftMouseDown, at: click, window: window))
        view.mouseUp(with: try mouse(.leftMouseUp, at: click, window: window))
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        XCTAssertEqual(border.selectionRect, view.bounds)
    }

    func testSemanticHoverRefinesThePreviewBeforeClick() async throws {
        let (window, view) = makeOverlay()
        defer { view.stopBorderAnimation(); window.contentView = nil; window.close() }
        let control = CGRect(x: 55, y: 60, width: 84, height: 30)
        let point = CGPoint(x: control.midX, y: control.midY)
        view.windowRegions = [view.bounds.insetBy(dx: 10, dy: 10)]
        view.accessibilitySnapLookup = { _ in control }

        view.mouseMoved(with: try mouse(.mouseMoved, at: point, window: window))
        try await waitForPreview(control, in: view)
        view.mouseDown(with: try mouse(.leftMouseDown, at: point, window: window))
        view.mouseUp(with: try mouse(.leftMouseUp, at: point, window: window))
        let border = try XCTUnwrap(view.subviews.compactMap { $0 as? SelectionBorderView }.first)
        XCTAssertEqual(border.selectionRect, control)
    }
}
