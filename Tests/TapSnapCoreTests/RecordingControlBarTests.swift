import AppKit
import TapSnapScreen
import XCTest
@testable import TapSnapApp

final class RecordingControlBarTests: XCTestCase {
    private let display = CGRect(x: 0, y: 0, width: 1440, height: 900)
    private let visible = CGRect(x: 0, y: 60, width: 1440, height: 816)
    private let barSize = CGSize(width: 370, height: 44)

    func testControlBarCentersBelowSelection() {
        let region = CGRect(x: 360, y: 100, width: 480, height: 260)
        let bar = RecordController.controlBarFrame(for: region, displayFrame: display, visibleFrame: visible, size: barSize)
        XCTAssertEqual(bar.midX, region.midX)
        XCTAssertEqual(bar.maxY, display.maxY - region.maxY - 16)
    }

    func testControlBarMovesAboveSelectionWhenDockBlocksSpaceBelow() {
        let region = CGRect(x: 360, y: 680, width: 480, height: 160)
        let bar = RecordController.controlBarFrame(for: region, displayFrame: display, visibleFrame: visible, size: barSize)
        XCTAssertEqual(bar.minY, display.maxY - region.minY + 16)
        XCTAssertTrue(visible.contains(bar))
    }

    func testControlBarStaysVisibleForFullDisplayCapture() {
        let bar = RecordController.controlBarFrame(for: display, displayFrame: display, visibleFrame: visible, size: barSize)
        XCTAssertEqual(bar.minY, visible.minY + 8)
        XCTAssertTrue(visible.contains(bar))
    }

    func testControlBarUsesOffsetDisplayAndClampsToItsLeftEdge() {
        let secondary = CGRect(x: -1280, y: -960, width: 1280, height: 960)
        let region = CGRect(x: 40, y: 100, width: 220, height: 140)
        let bar = RecordController.controlBarFrame(for: region, displayFrame: secondary, visibleFrame: secondary, size: barSize)
        XCTAssertEqual(bar.minX, secondary.minX + 8)
        XCTAssertEqual(bar.maxY, secondary.maxY - region.maxY - 16)
        XCTAssertTrue(secondary.contains(bar))
    }

    @MainActor
    func testRecordingBarKeepsTimerVisibleAndReturnsOnHoverOrPause() {
        _ = NSApplication.shared
        let model = RecordControlBarModel()
        let panel = RecordController.makeControlBar(for: display, displayFrame: display, visibleFrame: visible,
                                                    model: model, theme: .light)
        let original = panel.frame
        let near = CGPoint(x: original.midX, y: original.midY)
        let away = CGPoint(x: original.midX, y: original.maxY + 150)
        func check(_ elapsed: TimeInterval, at pointer: CGPoint, dragging: Bool = false, compact: Bool,
                   line: UInt = #line) {
            model.elapsed = elapsed
            model.updateVisibility(pointer: pointer, mouseDown: dragging)
            XCTAssertEqual(model.isCompact, compact, line: line)
            XCTAssertEqual(panel.ignoresMouseEvents, compact, line: line)
            XCTAssertEqual(panel.alphaValue, 1, line: line)
            XCTAssertEqual(panel.frame, original, line: line)
        }
        model.isBusy = false
        check(0, at: away, compact: false)
        check(1.6, at: away, compact: true)
        XCTAssertEqual(model.elapsedText, "00:01")
        let clearSide = CGPoint(x: original.minX + 20, y: original.midY)
        check(1.65, at: clearSide, compact: true)
        check(1.95, at: clearSide, compact: true)
        check(2, at: near, dragging: true, compact: true)
        check(2.4, at: near, dragging: true, compact: true)
        XCTAssertEqual(model.elapsedText, "00:02")
        check(3, at: near, compact: true)
        check(3.3, at: near, compact: false)
        check(3.6, at: away, compact: false)
        check(5, at: away, compact: true)
        model.isPaused = true
        check(5, at: away, compact: false)
        model.isPaused = false
        check(7, at: away, compact: true)
        model.isBusy = true
        check(7, at: away, compact: false)
    }

    @MainActor
    func testRecordingBorderNeverDrawsInsideCapturedPixelsAtDisplayEdges() throws {
        _ = NSApplication.shared
        let bounds = CGRect(x: 0, y: 0, width: 320, height: 200)
        let screen = ScreenDescriptor(id: 1, frame: bounds, visibleFrame: bounds,
                                      scale: 2, isMain: true, localizedName: "Test")
        for rect in [bounds, CGRect(x: 0, y: 0, width: 170, height: 80),
                     CGRect(x: 0.25, y: 0.25, width: 101.25, height: 77.5),
                     CGRect(x: 100, y: 70, width: 220, height: 130)] {
            let overlay = RecordingRegionOverlay(rect: rect, screen: screen, borderConfiguration: .init())
            defer { overlay.close() }
            let border = try XCTUnwrap(overlay.contentView as? SelectionBorderView)
            border.stopAnimating()
            let layer = try XCTUnwrap(border.layer)
            layer.sublayers?.forEach { $0.displayIfNeeded() }
            let context = try XCTUnwrap(CGContext(data: nil, width: 640, height: 400, bitsPerComponent: 8,
                bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
            context.scaleBy(x: 2, y: 2)
            layer.render(in: context)
            let data = try XCTUnwrap(context.data)
            let pixels = rect.applying(CGAffineTransform(scaleX: 2, y: 2)).integral
            var inside = 0, outside = 0
            for y in 0..<context.height {
                let row = data.advanced(by: y * context.bytesPerRow)
                for x in 0..<context.width where row.load(fromByteOffset: x * 4 + 3, as: UInt8.self) != 0 {
                    if pixels.contains(CGPoint(x: x, y: y)) { inside += 1 }
                    else { outside += 1 }
                }
            }
            XCTAssertEqual(inside, 0, "录制区内不应出现框线或光晕 \(rect)")
            if rect != bounds { XCTAssertGreaterThan(outside, 0, "选区外仍应有边界提示") }
        }
    }

    @MainActor
    func testNativeControlBarRemainsCenteredAsRecordingStateChanges() async throws {
        _ = NSApplication.shared
        guard let screen = NSScreen.screens.first else { throw XCTSkip("录屏控制条需要 macOS WindowServer") }
        let centerX = screen.visibleFrame.midX
        let region = CGRect(x: centerX - screen.frame.minX - 150, y: 80, width: 300, height: 160)
        let model = RecordControlBarModel()
        let panel = RecordController.makeControlBar(for: region, displayFrame: screen.frame,
                                                    visibleFrame: screen.visibleFrame, model: model, theme: .dark)
        let initialFrame = panel.frame
        XCTAssertFalse(panel.hasShadow)
        XCTAssertEqual(initialFrame.maxY, screen.frame.maxY - region.maxY - 16, accuracy: 1)
        panel.orderFrontRegardless()
        defer { panel.orderOut(nil) }

        try await Task.sleep(for: .milliseconds(100))
        try assertDrawnControlBarIsCentered(in: panel, at: centerX)
        XCTAssertEqual(panel.frame, initialFrame)

        model.isBusy = false
        model.elapsed = 65
        try await Task.sleep(for: .milliseconds(100))
        try assertDrawnControlBarIsCentered(in: panel, at: centerX, expectsClearSides: true)
        XCTAssertEqual(panel.frame, initialFrame)

        let windowID = panel.windowNumber
        model.updateVisibility(pointer: .zero, mouseDown: false)
        try await Task.sleep(for: .milliseconds(100))
        try assertDrawnControlBarIsCentered(in: panel, at: centerX, expectsClearSides: true, compact: true)
        XCTAssertEqual(panel.frame, initialFrame)
        XCTAssertEqual(panel.windowNumber, windowID)

        model.stopTimer()
        model.isBusy = true
        model.busyText = "正在重录…"
        try await Task.sleep(for: .milliseconds(100))
        try assertDrawnControlBarIsCentered(in: panel, at: centerX)
        XCTAssertEqual(panel.frame, initialFrame)
    }

    @MainActor
    private func assertDrawnControlBarIsCentered(in panel: NSPanel, at centerX: CGFloat, expectsClearSides: Bool = false,
                                                 compact: Bool = false,
                                                 file: StaticString = #filePath, line: UInt = #line) throws {
        let view = try XCTUnwrap(panel.contentView, file: file, line: line)
        view.layoutSubtreeIfNeeded()
        let bitmap = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds), file: file, line: line)
        view.cacheDisplay(in: view.bounds, to: bitmap)
        for y in [0, bitmap.pixelsHigh - 1] {
            for x in [0, bitmap.pixelsWide - 1] {
                let corner = try XCTUnwrap(bitmap.colorAt(x: x, y: y), file: file, line: line)
                XCTAssertLessThan(corner.alphaComponent, 0.02, "圆角外侧应保持透明", file: file, line: line)
            }
        }
        if expectsClearSides {
            for x in [0, bitmap.pixelsWide - 1] {
                let alpha = (0..<bitmap.pixelsHigh).compactMap { bitmap.colorAt(x: x, y: $0)?.alphaComponent }.max()
                XCTAssertLessThan(try XCTUnwrap(alpha), 0.02, "控制条两侧不应有阴影残边", file: file, line: line)
            }
        }
        let middleRow = bitmap.pixelsHigh / 2
        let opaquePixels = (0..<bitmap.pixelsWide).filter {
            (bitmap.colorAt(x: $0, y: middleRow)?.alphaComponent ?? 0) >= 0.9
        }
        let left = try XCTUnwrap(opaquePixels.first, file: file, line: line)
        let right = try XCTUnwrap(opaquePixels.last, file: file, line: line)
        if compact {
            let width = CGFloat(right - left + 1) * view.bounds.width / CGFloat(bitmap.pixelsWide)
            XCTAssertEqual(width, RecordControlBarModel.compactSize.width, accuracy: 2, file: file, line: line)
        }
        let localX = (CGFloat(left + right) + 1) / 2 * view.bounds.width / CGFloat(bitmap.pixelsWide)
        XCTAssertEqual(panel.frame.minX + localX, centerX, accuracy: 1, file: file, line: line)
    }
}
