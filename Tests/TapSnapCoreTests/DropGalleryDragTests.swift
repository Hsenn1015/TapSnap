import AppKit
import XCTest
@testable import TapSnapApp

final class DropGalleryDragTests: XCTestCase {
    @MainActor
    func testCommandAndOptionLockPinModeWithoutExportingImageOrFile() throws {
        for key: NSEvent.ModifierFlags in [.command, .option] {
            for (down, drag) in [(key, NSEvent.ModifierFlags()), (NSEvent.ModifierFlags(), key)] {
                let payload = GalleryDragPayload(pressed: down, dragged: drag) {
                    XCTFail("强制贴图不应调用 PNG 导出")
                    return nil
                }
                XCTAssertNil(payload.fileURL)
                XCTAssertEqual(payload.mask(for: .outsideApplication), [])
                let marker = try XCTUnwrap(payload.writer() as? NSPasteboardItem)
                XCTAssertEqual(marker.types, [NSPasteboard.PasteboardType("com.tapsnap.gallery.pin")])
            }
        }
        let url = URL(fileURLWithPath: "/tmp/gallery.png")
        let native = GalleryDragPayload(pressed: [], dragged: []) { url }
        XCTAssertEqual(native.writer() as? NSURL, url as NSURL)
        XCTAssertEqual(native.mask(for: .outsideApplication), .copy)
        XCTAssertEqual(native.mask(for: .withinApplication), [.copy, .private])
    }

    func testNativeCopyAndDesktopOrRejectedDropAreMutuallyExclusive() {
        let frame = CGRect(x: 100, y: 300, width: 296, height: 500)
        let outside = CGPoint(x: -200, y: 480)
        XCTAssertEqual(GalleryDragResult(operation: .copy, at: outside, gallery: frame, cancelled: false), .copy)
        XCTAssertEqual(GalleryDragResult(operation: .private, at: outside, gallery: frame, cancelled: false), .pin)
        XCTAssertEqual(GalleryDragResult(operation: [], at: outside, gallery: frame, cancelled: false), .pin)
        XCTAssertEqual(GalleryDragResult(operation: [], at: outside, gallery: frame, cancelled: true), .cancel)
        for operation: NSDragOperation in [[], .private, .copy] {
            XCTAssertEqual(GalleryDragResult(operation: operation, at: CGPoint(x: 150, y: 330),
                                             gallery: frame, cancelled: false), .cancel)
        }
    }

    @MainActor
    func testDesktopTargetOnlyAcceptsTheGallerySourceBelowApplicationWindows() throws {
        _ = NSApplication.shared
        let source = NSView()
        let panel = GalleryDesktopDropView.makePanel(frame: CGRect(x: 0, y: 0, width: 280, height: 160), source: source)
        defer { panel.close() }
        let target = try XCTUnwrap(panel.contentView as? GalleryDesktopDropView)
        XCTAssertFalse(panel.isVisible)
        XCTAssertTrue(panel.styleMask.contains(.nonactivatingPanel))
        XCTAssertGreaterThan(panel.level.rawValue, Int(CGWindowLevelForKey(.desktopIconWindow)))
        XCTAssertLessThan(panel.level.rawValue, NSWindow.Level.normal.rawValue)
        XCTAssertTrue(target.registeredDraggedTypes.contains(.fileURL))
        XCTAssertEqual(target.operation(for: source), .private)
        XCTAssertEqual(target.operation(for: NSView()), [])
        XCTAssertEqual(target.operation(for: nil), [])
    }
}
