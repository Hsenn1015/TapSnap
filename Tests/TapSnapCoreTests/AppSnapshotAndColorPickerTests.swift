import AppKit
import CoreGraphics
import Foundation
import XCTest
@testable import TapSnapApp
@testable import TapSnapConfig
@testable import TapSnapCore
@testable import TapSnapSystem

final class AppSnapshotAndColorPickerTests: XCTestCase {
    func testColorCopyFormatsAndCycling() {
        let color = RGBAColor(rgb: 0x1A2B3C)
        XCTAssertEqual(color.formatted(as: .hex), "#1A2B3C")
        XCTAssertEqual(color.formatted(as: .rgb), "rgb(26, 43, 60)")
        XCTAssertEqual(color.formatted(as: .hsl), "hsl(210, 40%, 17%)")
        XCTAssertEqual(color.formatted(as: .hsv), "hsv(210, 57%, 24%)")

        XCTAssertEqual(ColorCopyFormat.hex.next, .rgb)
        XCTAssertEqual(ColorCopyFormat.rgb.next, .hsl)
        XCTAssertEqual(ColorCopyFormat.hsl.next, .hsv)
        XCTAssertEqual(ColorCopyFormat.hsv.next, .hex)
    }

    func testSelectionSnapHierarchyAndWheelStep() {
        let screen = CGRect(x: 0, y: 0, width: 1440, height: 900)
        let window = CGRect(x: 100, y: 100, width: 900, height: 650)
        let panel = CGRect(x: 120, y: 120, width: 420, height: 300)
        let button = CGRect(x: 150, y: 150, width: 80, height: 30)
        let point = CGPoint(x: 170, y: 165)

        let chain = SelectionSnap.hierarchy(
            at: point,
            in: screen,
            windows: [window],
            detected: [SelectionSnapRegion(bounds: panel, confidence: 0.9)],
            accessibilityFrames: [button, CGRect(x: 151, y: 151, width: 79, height: 29)]
        )
        XCTAssertEqual(chain.count, 4)
        XCTAssertEqual(chain[0], button)
        XCTAssertEqual(chain[1], panel)
        XCTAssertEqual(chain[2], window)
        XCTAssertEqual(chain[3], screen)

        XCTAssertEqual(SelectionSnap.step(index: 0, count: chain.count, deltaY: 1), 1)
        XCTAssertEqual(SelectionSnap.step(index: 3, count: chain.count, deltaY: 1), 3)
        XCTAssertEqual(SelectionSnap.step(index: 2, count: chain.count, deltaY: -1), 1)
        XCTAssertEqual(SelectionSnap.step(index: 0, count: chain.count, deltaY: -1), 0)
    }

    func testDoubleTapModifierDetector() {
        let detector = DoubleTapModifierDetector(target: .command)

        // 干净双击 ⌘ 触发
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 1.00))
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 1.08))
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 1.20))
        XCTAssertTrue(detector.handleFlagsChanged([], timestamp: 1.28))

        // ⌘C 后再按 ⌘ 不会误触发
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 2.00))
        detector.handleKeyDown()
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 2.08))
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 2.18))
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 2.25))

        // 间隔过长不触发
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 3.00))
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 3.05))
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 3.60))
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 3.65))

        // 同时按下其他修饰键不触发
        XCTAssertFalse(detector.handleFlagsChanged([.command, .shift], timestamp: 4.00))
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 4.06))
        XCTAssertFalse(detector.handleFlagsChanged(.command, timestamp: 4.15))
        XCTAssertFalse(detector.handleFlagsChanged([], timestamp: 4.21))
    }

    func testAppSnapshotSettingsPersistence() throws {
        var settings = TapSnapConfig.Settings()
        XCTAssertEqual(settings.capture.appSnapshotTrigger, .doubleCommand)
        XCTAssertEqual(settings.capture.appSnapshotOutput, .copy)

        settings.capture.appSnapshotTrigger = .doubleOption
        settings.capture.appSnapshotOutput = .pin
        let encoded = try JSONEncoder().encode(settings)
        let decoded = try JSONDecoder().decode(TapSnapConfig.Settings.self, from: encoded)
        XCTAssertEqual(decoded.capture.appSnapshotTrigger, .doubleOption)
        XCTAssertEqual(decoded.capture.appSnapshotOutput, .pin)
    }
}
