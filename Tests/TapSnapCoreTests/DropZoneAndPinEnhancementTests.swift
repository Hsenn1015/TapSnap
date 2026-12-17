import AppKit
import TapSnapConfig
import TapSnapCore
import XCTest
@testable import TapSnapApp

final class DropZoneAndPinEnhancementTests: XCTestCase {
    private func tempDirectory(_ prefix: String) -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(prefix)-\(UUID().uuidString)", isDirectory: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        return url
    }

    private func makeImage(width: Int, height: Int, gray: CGFloat = 0.5) throws -> CGImage {
        let ctx = try XCTUnwrap(CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        ctx.setFillColor(CGColor(gray: gray, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return try XCTUnwrap(ctx.makeImage())
    }

    // MARK: - 剪贴板自定义最大条数配置与持久化

    func testClipboardAndDropZoneSettingsClampingAndRoundTrip() throws {
        var settings = Settings.withDefaultShortcuts(includesGlobalShortcuts: true)
        XCTAssertNotNil(settings.shortcuts[ShortcutAction.showDropZone.rawValue])

        settings.clipboard.maxItems = 5000
        XCTAssertEqual(settings.clipboard.maxItems, 1000)
        settings.clipboard.maxItems = 5
        XCTAssertEqual(settings.clipboard.maxItems, 20)
        settings.clipboard.maxItems = 200
        settings.clipboard.dropZoneMode = .floatingPod
        settings.clipboard.dropZoneEdge = .left
        settings.clipboard.dropZoneAutoEdgeReveal = false
        settings.clipboard.dropZonePodX = 420
        settings.clipboard.dropZonePodY = 310

        let encoded = try JSONEncoder().encode(settings)
        let decoded = try JSONDecoder().decode(Settings.self, from: encoded)
        XCTAssertEqual(decoded.clipboard.dropZonePodX, 420)
        XCTAssertEqual(decoded.clipboard.dropZonePodY, 310)

        let pad = DropZonePanel.shadowPadding
        let windowSize = CGSize(width: 278 + pad * 2, height: 380 + pad * 2)
        let visible = CGRect(x: 0, y: 40, width: 1440, height: 830)
        let restored = DropZonePanel.clampedSavedPodFrame(savedVisibleOrigin: CGPoint(x: 420, y: 310), windowSize: windowSize, visibleFrame: visible)
        XCTAssertEqual(restored.minX + pad, 420, accuracy: 0.5)
        XCTAssertEqual(restored.minY + pad, 310, accuracy: 0.5)

        let clamped = DropZonePanel.clampedSavedPodFrame(savedVisibleOrigin: CGPoint(x: 5000, y: -200), windowSize: windowSize, visibleFrame: visible)
        XCTAssertLessThanOrEqual(clamped.maxX - pad, visible.maxX - 8 + 0.5)
        XCTAssertGreaterThanOrEqual(clamped.minY + pad, visible.minY + 8 - 0.5)
        XCTAssertEqual(decoded.clipboard.maxItems, 200)
        XCTAssertEqual(decoded.clipboard.dropZoneMode, .floatingPod)
        XCTAssertEqual(decoded.clipboard.dropZoneEdge, .left)
        XCTAssertFalse(decoded.clipboard.dropZoneAutoEdgeReveal)
    }

    // MARK: - Drop Zone 暂存空间核心能力

    func testDropZoneStoreFilesImagesTextStitchZipAndSafety() throws {
        let dir = tempDirectory("TapSnap-DropZone")
        let userDir = tempDirectory("TapSnap-UserFiles")
        try FileManager.default.createDirectory(at: userDir, withIntermediateDirectories: true)
        let userFile = userDir.appendingPathComponent("demo.txt")
        try Data("hello dropzone".utf8).write(to: userFile)

        let store = DropZoneStore(storageDirectory: dir)
        XCTAssertEqual(store.addFileURLs([userFile]), 1)
        let img1 = try makeImage(width: 80, height: 40, gray: 0.2)
        let img2 = try makeImage(width: 40, height: 50, gray: 0.8)
        XCTAssertNotNil(store.addImage(img1, title: "shot1.png"))
        XCTAssertNotNil(store.addImage(img2, title: "shot2.png"))
        XCTAssertNotNil(store.addText("一段临时文本"))
        XCTAssertEqual(store.items.count, 4)

        // 重启恢复
        let restored = DropZoneStore(storageDirectory: dir)
        XCTAssertEqual(restored.items.count, 4)

        // 合并长图（宽度对齐 80，第二张 40x50 放大到 80x100，总高 140）
        let stitched = try XCTUnwrap(restored.stitchImages())
        XCTAssertEqual(stitched.image.width, 80)
        XCTAssertEqual(stitched.image.height, 140)

        // 打包 ZIP
        let zipItem = try XCTUnwrap(restored.archiveAsZip())
        if case .file(let zipURL) = zipItem.payload {
            XCTAssertTrue(FileManager.default.fileExists(atPath: zipURL.path))
            XCTAssertEqual(zipURL.pathExtension, "zip")
        } else {
            XCTFail("打包结果应为 ZIP 文件")
        }

        // 导出拖放文件 URL（不依赖桌面剪贴板服务，CI 无头环境稳定运行）
        let dragURLs = restored.prepareDragURLs(for: restored.items)
        XCTAssertEqual(dragURLs.count, restored.items.count)
        XCTAssertTrue(dragURLs.allSatisfy { FileManager.default.fileExists(atPath: $0.path) })

        // 清空暂存区绝不能删除用户原本的本地文件
        restored.clear()
        XCTAssertTrue(restored.items.isEmpty)
        XCTAssertTrue(FileManager.default.fileExists(atPath: userFile.path))
    }

    // MARK: - 贴图 ⌘W / Esc / 右键重新编辑 / 原地更新

    func testPinKeyboardShortcutsContextMenuAndInPlaceReplace() throws {
        let dir = tempDirectory("TapSnap-Pins")
        let config = ConfigStore(fileURL: dir.appendingPathComponent("settings.json"))
        let manager = PinGroupManager(config: config, storageDirectory: dir.appendingPathComponent("store"), presentsWindows: false)

        let original = try makeImage(width: 100, height: 60, gray: 0.3)
        let item = manager.show(original, at: CGPoint(x: 200, y: 300), scale: 2, group: "工作")
        XCTAssertEqual(item.frame.size, CGSize(width: 50, height: 30))

        // 原地替换贴图图像（模拟右键重新编辑完成）
        let edited = try makeImage(width: 120, height: 80, gray: 0.9)
        XCTAssertTrue(manager.replaceImage(item.id, with: edited, scale: 2))
        let updated = try XCTUnwrap(manager.items.first { $0.id == item.id })
        XCTAssertEqual(updated.group, "工作")
        XCTAssertEqual(updated.image.width, 120)
        XCTAssertEqual(updated.image.height, 80)
        XCTAssertEqual(updated.frame.minX, 200, accuracy: 0.5)
        XCTAssertEqual(updated.frame.maxY, 330, accuracy: 0.5)

        // PinImageView 右键菜单含「重新编辑…」与「移入暂存空间」
        let view = PinImageView(item: updated)
        let menuTitles = view.pinMenu().items.map(\.title)
        XCTAssertTrue(menuTitles.contains("重新编辑…"))
        XCTAssertTrue(menuTitles.contains("移入暂存空间"))

        // ⌘W 触发关闭、⌘E 触发重新编辑
        var closedCount = 0
        var editCount = 0
        view.onClose = { closedCount += 1 }
        view.onEdit = { editCount += 1 }

        let cmdW = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command,
            timestamp: 0, windowNumber: 0, context: nil,
            characters: "w", charactersIgnoringModifiers: "w", isARepeat: false, keyCode: 13
        ))
        XCTAssertTrue(view.performKeyEquivalent(with: cmdW))
        XCTAssertEqual(closedCount, 1)

        let cmdE = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command,
            timestamp: 0, windowNumber: 0, context: nil,
            characters: "e", charactersIgnoringModifiers: "e", isARepeat: false, keyCode: 14
        ))
        XCTAssertTrue(view.performKeyEquivalent(with: cmdE))
        XCTAssertEqual(editCount, 1)

        let esc = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: 0, context: nil,
            characters: "\u{1B}", charactersIgnoringModifiers: "\u{1B}", isARepeat: false, keyCode: 53
        ))
        view.keyDown(with: esc)
        XCTAssertEqual(closedCount, 2)
    }
}
