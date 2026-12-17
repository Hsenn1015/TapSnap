import AppKit
import TapSnapConfig
import XCTest
@testable import TapSnapApp

final class ClipboardHistoryPersistenceTests: XCTestCase {
    private func storage() -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("TapSnap-ClipboardTests-\(UUID())")
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        return url
    }

    private func pasteboard() -> NSPasteboard {
        let board = NSPasteboard.withUniqueName()
        addTeardownBlock { board.releaseGlobally() }
        return board
    }

    private func write(_ text: String, to board: NSPasteboard, history: ClipboardHistory) {
        board.clearContents()
        board.setString(text, forType: .string)
        history.poll()
    }

    private func writeImage(to board: NSPasteboard, history: ClipboardHistory) throws {
        let context = try XCTUnwrap(CGContext(data: nil, width: 12, height: 10, bitsPerComponent: 8, bytesPerRow: 48,
                                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(gray: 0.5, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 12, height: 10))
        let image = try XCTUnwrap(context.makeImage())
        let png = try XCTUnwrap(NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]))
        board.clearContents()
        board.setData(png, forType: .png)
        history.poll()
    }

    func testTextAndImagePersistAndActivateWithoutDuplicatingHistory() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        write("本地历史", to: board, history: history)
        try writeImage(to: board, history: history)
        history.stop()
        let restored = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertEqual(restored.entries.count, 2)
        let imageEntry = try XCTUnwrap(restored.entries.first)
        let textEntry = try XCTUnwrap(restored.entries.last)
        if case .image(let image) = imageEntry.content {
            XCTAssertEqual(image.width, 12)
            XCTAssertEqual(image.height, 10)
        } else { XCTFail("应恢复图片") }
        restored.activate(textEntry)
        restored.poll()
        XCTAssertEqual(board.string(forType: .string), "本地历史")
        XCTAssertEqual(restored.entries.count, 2)
        restored.stop()
        let attributes = try FileManager.default.attributesOfItem(atPath: directory.appendingPathComponent("manifest.json").path)
        XCTAssertEqual((attributes[.posixPermissions] as? NSNumber)?.intValue, 0o600)
    }

    func testGalleryExportsIndependentPNGWithOrWithoutArchive() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        try writeImage(to: board, history: history)
        history.stop()
        let entry = try XCTUnwrap(history.recentImageEntries.first)
        let stored = directory.appendingPathComponent(entry.id.uuidString + ".png")
        let copy = directory.appendingPathComponent("copy.png")
        let fallback = directory.appendingPathComponent("fallback.png")
        let previous = board.changeCount
        try history.exportDragImage(entry, to: copy)
        XCTAssertEqual(try Data(contentsOf: stored), try Data(contentsOf: copy))
        try FileManager.default.removeItem(at: stored)
        try history.exportDragImage(entry, to: fallback)
        for url in [copy, fallback] {
            XCTAssertEqual(NSBitmapImageRep(data: try Data(contentsOf: url))?.pixelsWide, 12)
        }
        XCTAssertEqual(board.changeCount, previous)
    }

    func testGalleryDeleteRemovesOnlySelectedImageAndKeepsClipboard() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        write("保留文字", to: board, history: history)
        try writeImage(to: board, history: history)
        let kept = try XCTUnwrap(history.recentImageEntries.first)
        try writeImage(to: board, history: history)
        let selected = try XCTUnwrap(history.recentImageEntries.first)
        history.togglePin(kept.id)
        let previous = board.changeCount
        history.remove(selected.id)
        history.stop()
        let restored = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertEqual(restored.recentImageEntries.map(\.id), [kept.id])
        XCTAssertEqual(restored.recentImageEntries.first?.isPinned, true)
        XCTAssertTrue(restored.entries.contains { $0.textValue == "保留文字" })
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent(selected.id.uuidString + ".png").path))
        XCTAssertEqual(board.changeCount, previous)
        restored.stop()
    }

    func testClearRemovesPersistedImagesAndTextImmediately() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        write("will be removed", to: board, history: history)
        try writeImage(to: board, history: history)
        history.stop()
        history.clear()
        let restored = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertTrue(restored.entries.isEmpty)
        let files = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        XCTAssertTrue(files.filter { $0.pathExtension == "png" }.isEmpty)
        let metadata = try String(contentsOf: directory.appendingPathComponent("manifest.json"), encoding: .utf8)
        XCTAssertFalse(metadata.contains("will be removed"))
        restored.stop()
    }

    func testConcealedAndTransientContentsAreNotRecorded() {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        for marker in ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"] {
            board.clearContents()
            board.setString("private", forType: .string)
            board.setData(Data(), forType: NSPasteboard.PasteboardType(marker))
            history.poll()
        }
        XCTAssertTrue(history.entries.isEmpty)
        history.stop()
    }

    func testCapacityAndByteBudgetPruneOldEntries() {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        for index in 0..<60 { write("item \(index)", to: board, history: history) }
        XCTAssertEqual(history.entries.count, ClipboardHistory.capacity)
        history.stop()
        let budgetHistory = ClipboardHistory(storageDirectory: directory.appendingPathComponent("bounded"), pasteboard: board, byteLimit: 64)
        write(String(repeating: "a", count: 40), to: board, history: budgetHistory)
        write(String(repeating: "b", count: 40), to: board, history: budgetHistory)
        XCTAssertEqual(budgetHistory.entries.count, 1)
        write(String(repeating: "c", count: 100), to: board, history: budgetHistory)
        XCTAssertEqual(budgetHistory.entries.count, 1)
        budgetHistory.stop()
        let restored = ClipboardHistory(storageDirectory: directory.appendingPathComponent("bounded"), pasteboard: board, byteLimit: 64)
        XCTAssertEqual(restored.entries.count, 1)
        restored.stop()
    }

    func testCorruptManifestDoesNotPreventNewHistory() throws {
        let directory = storage()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try Data("invalid".utf8).write(to: directory.appendingPathComponent("manifest.json"))
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertTrue(history.entries.isEmpty)
        write("recovered", to: board, history: history)
        history.stop()
        let restored = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertEqual(restored.entries.count, 1)
        restored.stop()
    }

    func testPinRemoveSearchAndProtectedPruning() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        write("older note", to: board, history: history)
        write("important token", to: board, history: history)
        try writeImage(to: board, history: history)
        XCTAssertEqual(history.entries.count, 3)

        let pinnedTarget = try XCTUnwrap(history.entries.first { $0.textValue == "older note" })
        history.togglePin(pinnedTarget.id)
        let sorted = history.filteredEntries(filter: .all)
        XCTAssertEqual(sorted.first?.id, pinnedTarget.id)
        XCTAssertEqual(history.filteredEntries(filter: .all, pinnedOnly: true).map(\.id), [pinnedTarget.id])
        XCTAssertEqual(history.filteredEntries(filter: .all, query: "token").compactMap(\.textValue), ["important token"])
        XCTAssertEqual(history.filteredEntries(filter: .images, query: "12x10").count, 1)

        // 单条删除
        let toDelete = try XCTUnwrap(history.entries.first { $0.textValue == "important token" })
        history.remove(toDelete.id)
        XCTAssertFalse(history.entries.contains { $0.id == toDelete.id })

        // 超出容量时优先淘汰未收藏项，保留收藏置顶项
        for idx in 0..<ClipboardHistory.capacity {
            write("fill-\(idx)", to: board, history: history)
        }
        XCTAssertEqual(history.entries.count, ClipboardHistory.capacity)
        XCTAssertTrue(history.entries.contains { $0.id == pinnedTarget.id && $0.isPinned })
        history.stop()

        // 重启后收藏状态持久化保留
        let restored = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertTrue(restored.entries.contains { $0.id == pinnedTarget.id && $0.isPinned })
        restored.stop()
    }

    func testClearPreservesPinnedEntriesAndClearUnpinnedImagesWorks() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        write("keep text", to: board, history: history)
        write("drop text", to: board, history: history)
        try writeImage(to: board, history: history)
        let firstImg = try XCTUnwrap(history.recentImageEntries.first)
        try writeImage(to: board, history: history)
        let secondImg = try XCTUnwrap(history.recentImageEntries.first)
        XCTAssertEqual(history.entries.count, 4)

        // 钉住一条文字和较早的一张图片
        let pinnedText = try XCTUnwrap(history.entries.first { $0.textValue == "keep text" })
        history.togglePin(pinnedText.id)
        history.togglePin(firstImg.id)

        // 麻绳图片列表优先展示已钉住的图片
        XCTAssertEqual(history.recentImageEntries.first?.id, firstImg.id)

        // 麻绳「清空其他」：只清未钉住的图片，保留已钉住图片和所有文字
        let removedImages = history.clearUnpinnedImages()
        XCTAssertEqual(removedImages, 1)
        XCTAssertFalse(history.entries.contains { $0.id == secondImg.id })
        XCTAssertTrue(history.entries.contains { $0.id == firstImg.id && $0.isPinned })
        XCTAssertTrue(history.entries.contains { $0.textValue == "drop text" })
        XCTAssertTrue(history.entries.contains { $0.id == pinnedText.id && $0.isPinned })

        // 剪贴板「清空」默认保留所有已钉住内容（文字 + 图片）
        let removedAll = history.clear(keepingPinned: true)
        XCTAssertEqual(removedAll, 1)
        XCTAssertEqual(Set(history.entries.map(\.id)), Set([pinnedText.id, firstImg.id]))

        // 重启后已钉住内容依然持久保留
        history.stop()
        let restored = ClipboardHistory(storageDirectory: directory, pasteboard: board)
        XCTAssertEqual(Set(restored.entries.map(\.id)), Set([pinnedText.id, firstImg.id]))
        restored.stop()
    }

    func testClipboardCustomMaxItemsAndDynamicPruning() throws {
        let directory = storage()
        let board = pasteboard()
        let history = ClipboardHistory(storageDirectory: directory, pasteboard: board, maxItems: 120)
        XCTAssertEqual(history.maxItems, 120)

        for i in 0..<80 { write("entry-\(i)", to: board, history: history) }
        XCTAssertEqual(history.entries.count, 80)

        let oldest = try XCTUnwrap(history.entries.last)
        history.togglePin(oldest.id)
        history.setMaxItems(30)
        XCTAssertEqual(history.maxItems, 30)
        XCTAssertEqual(history.entries.count, 30)
        XCTAssertTrue(history.entries.contains { $0.id == oldest.id && $0.isPinned })

        write("entry-70", to: board, history: history)
        XCTAssertEqual(history.entries.first?.textValue, "entry-70")
        XCTAssertEqual(history.entries.filter { $0.textValue == "entry-70" }.count, 1)
        history.stop()
    }

    func testClipboardSettingsAndDropGalleryDefaults() throws {
        let defaults = Settings.withDefaultShortcuts()
        XCTAssertNotNil(defaults.shortcuts[ShortcutAction.showGallery.rawValue])
        XCTAssertEqual(defaults.clipboard.galleryMaxItems, 6)
        XCTAssertEqual(DropGalleryStyle.allCases.map(\.displayName),
                       ["扭绞天然麻绳", "徕卡编织伞绳", "双轨垂绳画廊", "相机编织宽挂带", "暗房电影胶片", "日光白胶片"])

        var settings = Settings()
        settings.clipboard.windowWidth = 820
        settings.clipboard.windowHeight = 560
        settings.clipboard.galleryStyle = .daylightFilm
        settings.clipboard.galleryEdge = .left
        settings.clipboard.galleryMaxItems = 10
        let encoded = try JSONEncoder().encode(settings)
        let decoded = try JSONDecoder().decode(Settings.self, from: encoded)
        XCTAssertEqual(decoded.clipboard.windowWidth, 820)
        XCTAssertEqual(decoded.clipboard.windowHeight, 560)
        XCTAssertEqual(decoded.clipboard.galleryStyle, .daylightFilm)
        XCTAssertEqual(decoded.clipboard.galleryEdge, .left)
        XCTAssertEqual(decoded.clipboard.galleryMaxItems, 10)

        settings.clipboard.galleryMaxItems = 99
        XCTAssertEqual(settings.clipboard.galleryMaxItems, 12)
        settings.clipboard.galleryMaxItems = 1
        XCTAssertEqual(settings.clipboard.galleryMaxItems, 3)
    }
}
