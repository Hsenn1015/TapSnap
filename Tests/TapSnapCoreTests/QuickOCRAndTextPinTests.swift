import AppKit
import CoreText
import TapSnapConfig
import TapSnapScreen
import TapSnapSystem
import TapSnapToast
import XCTest
@testable import TapSnapApp

@MainActor
final class QuickOCRAndTextPinTests: XCTestCase {
    private func textImage(_ text: String, width: Int = 560, height: Int = 120) throws -> CGImage {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let context = try XCTUnwrap(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8,
            bytesPerRow: width * 4, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        ))
        context.setFillColor(CGColor(colorSpace: space, components: [1, 1, 1, 1])!)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let attributes: [NSAttributedString.Key: Any] = [
            NSAttributedString.Key(kCTFontAttributeName as String): CTFontCreateWithName("Helvetica-Bold" as CFString, 34, nil),
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): CGColor(colorSpace: space, components: [0, 0, 0, 1])!
        ]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
        context.textPosition = CGPoint(x: 32, y: 44)
        CTLineDraw(line, context)
        return try XCTUnwrap(context.makeImage())
    }

    func testSilentOCRCopiesTextWithoutOpeningResultPanelAndToastActionOpensOnDemand() async throws {
        _ = NSApplication.shared
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let config = ConfigStore(fileURL: root.appendingPathComponent("settings.json"))
        let env = AppEnvironment(config: config)
        env.toast.dismissAll()
        defer {
            env.ocrResultPanel.close()
            env.toast.dismissAll()
        }
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }

        let image = try textImage("TapSnap Quick OCR 2026")
        let extracted = try await env.ocrCoordinator.runSilently(image, to: board)
        let text = try XCTUnwrap(extracted)
        XCTAssertTrue(text.contains("TapSnap"))
        XCTAssertTrue(text.contains("2026"))
        XCTAssertEqual(board.string(forType: .string), text)

        let visibleResultWindows = NSApp.windows.filter { $0.isVisible && $0.title == "识别结果" }
        XCTAssertTrue(visibleResultWindows.isEmpty, "极速取字不应主动弹出识别结果窗口抢焦点")

        let toast = try XCTUnwrap(env.toast.messages.last)
        XCTAssertEqual(toast.actionTitle, "查看结果")

        env.toast.performAction(for: toast.id)
        let openedResultWindows = NSApp.windows.filter { $0.isVisible && $0.title == "识别结果" }
        XCTAssertFalse(openedResultWindows.isEmpty, "点击 Toast 上的「查看结果」应按需打开结果窗")
    }

    func testImagePinMenuRecognizesPixelsAndPreservesClipboardWhenEmpty() async throws {
        let app = NSApplication.shared
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        let env = AppEnvironment(config: config)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally(); env.toast.dismissAll() }
        let item = PinItem(image: try textImage("SAMPLE TEXT"), frame: CGRect(x: 0, y: 0, width: 280, height: 60), scale: 2)
        let view = PinImageView(item: item)
        view.onRecognizeText = { env.ocrCoordinator.recognizeSilently($0, to: board) }
        func chooseTextAction() async throws {
            let action = try XCTUnwrap(view.pinMenu().item(withTitle: "识别并复制文字")?.action)
            XCTAssertTrue(app.sendAction(action, to: view, from: nil))
            await view.recognitionTask?.value
        }
        try await chooseTextAction()
        XCTAssertTrue(board.string(forType: .string)?.contains("SAMPLE") == true)
        let previous = board.changeCount
        view.item.image = try textImage("")
        try await chooseTextAction()
        XCTAssertEqual(board.changeCount, previous)
        view.item.sourceText = "原始文字"
        XCTAssertNotNil(view.pinMenu().item(withTitle: "复制文字"))
        XCTAssertNil(view.pinMenu().item(withTitle: "识别并复制文字"))
    }

    func testPinScreenshotPreferenceFiltersVisiblePinsAndRestoresProtection() async throws {
        let app = NSApplication.shared
        guard let screen = NSScreen.main else { throw XCTSkip("需要 macOS WindowServer") }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("settings.json")
        let config = ConfigStore(fileURL: url)
        let manager = PinGroupManager(config: config, storageDirectory: directory.appendingPathComponent("pins"))
        let env = AppEnvironment(config: config, pinGroups: manager)
        let item = manager.show(try textImage("PIN"), at: screen.visibleFrame.origin, scale: 2)
        let toolbar = NSPanel(contentRect: CGRect(x: 0, y: 0, width: 30, height: 30),
                              styleMask: .borderless, backing: .buffered, defer: false)
        ScreenCaptureProtection.apply(to: toolbar)
        toolbar.orderFrontRegardless()
        defer {
            toolbar.close()
            manager.closeAll()
            manager.flushPersistence()
            ScreenCaptureProtection.setAllowsWindowCapture(false)
        }
        func panel() throws -> PinPanel {
            try XCTUnwrap(app.windows.compactMap { $0 as? PinPanel }.first {
                ($0.contentView as? PinImageView)?.item.id == item.id && $0.isVisible
            })
        }
        func excludes(_ window: NSWindow, _ options: ScreenCaptureService.Options) -> Bool {
            let pid = ProcessInfo.processInfo.processIdentifier
            return ScreenCaptureService.shouldExcludeWindow(id: CGWindowID(window.windowNumber),
                processID: pid, layer: window.level.rawValue, options: options, currentProcessID: pid)
        }
        XCTAssertFalse(config.settings.capture.includesPinsInScreenshots)
        try await env.captureCoordinator.withCaptureOptions(for: .edit) { options in
            XCTAssertTrue(excludes(try panel(), options))
            XCTAssertTrue(excludes(toolbar, options))
        }
        config.update { $0.capture.includesPinsInScreenshots = true }
        XCTAssertTrue(ConfigStore(fileURL: url).settings.capture.includesPinsInScreenshots)
        for clean in [false, true] {
            let beforeCapture = try panel()
            XCTAssertTrue(ScreenCaptureProtection.needsRebuildForCapture(beforeCapture))
            try await env.captureCoordinator.withCaptureOptions(for: .edit, cleanHandoff: clean) { options in
                let pin = try panel()
                XCTAssertTrue(pin !== beforeCapture, "曾设为 .none 的贴图窗口必须在截屏前重建为新窗口实例")
                XCTAssertFalse(ScreenCaptureProtection.needsRebuildForCapture(pin))
                XCTAssertFalse(excludes(pin, options))
                XCTAssertEqual(pin.sharingType, .readOnly)
                let halo = try XCTUnwrap(pin.childWindows?.first as? PinHaloPanel)
                XCTAssertFalse(excludes(halo, options))
                XCTAssertEqual(halo.sharingType, .readOnly)
                XCTAssertTrue(excludes(toolbar, options))
            }
            let afterCapture = try panel()
            XCTAssertEqual(afterCapture.sharingType, .none)
            XCTAssertTrue(ScreenCaptureProtection.needsRebuildForCapture(afterCapture))
        }
        try await env.captureCoordinator.withCaptureOptions(for: .longShot) { options in
            XCTAssertTrue(excludes(try panel(), options))
        }
        let beforeDemo = try panel()
        config.update { $0.capture.allowSelfCapture = true }
        let afterDemo = try panel()
        XCTAssertTrue(afterDemo !== beforeDemo, "开启演示模式时应重建曾被保护的贴图窗口")
        XCTAssertFalse(ScreenCaptureProtection.needsRebuildForCapture(afterDemo))
        try await env.captureCoordinator.withCaptureOptions(for: .edit) { options in
            XCTAssertFalse(excludes(try panel(), options))
            XCTAssertFalse(excludes(toolbar, options))
        }
    }

    private func visiblePin(_ item: PinItem) -> PinPanel? {
        NSApplication.shared.windows.compactMap { $0 as? PinPanel }.first {
            $0.isVisible && ($0.contentView as? PinImageView)?.item.id == item.id
        }
    }

    func testRemoteSharingRebuildsExistingPinsAndRespectsLocalFilters() async throws {
        _ = NSApplication.shared
        guard let screen = NSScreen.main else { throw XCTSkip("需要 macOS WindowServer") }
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let config = ConfigStore(fileURL: root.appendingPathComponent("settings.json"))
        let pins = PinGroupManager(config: config, storageDirectory: root.appendingPathComponent("pins"))
        let env = AppEnvironment(config: config, pinGroups: pins)
        var remote = false
        pins.start { remote }
        defer {
            remote = false
            pins.refreshRemoteSharing()
            pins.closeAll()
            pins.flushPersistence()
            ScreenCaptureProtection.setAllowsWindowCapture(false)
            try? FileManager.default.removeItem(at: root)
        }
        let image = try textImage("PIN")
        let item = pins.show(image, at: screen.visibleFrame.origin, scale: 2, focusNewPin: false)
        let old = try XCTUnwrap(visiblePin(item))
        XCTAssertEqual(old.sharingType, .none)
        pins.setGroup("hidden", visible: false)
        let hidden = pins.show(image, at: screen.visibleFrame.origin, group: "hidden", focusNewPin: false)
        let toolbar = NSPanel()
        ScreenCaptureProtection.apply(to: toolbar)
        remote = true
        pins.refreshRemoteSharing()
        let window = try XCTUnwrap(visiblePin(item))
        XCTAssertTrue(window !== old)
        XCTAssertEqual(window.frame, old.frame)
        XCTAssertFalse(ScreenCaptureProtection.needsRebuildForCapture(window))
        XCTAssertEqual(window.sharingType, .readOnly)
        XCTAssertNil(visiblePin(hidden))
        XCTAssertEqual(toolbar.sharingType, .none)
        pins.toggleVisibility()
        XCTAssertNil(visiblePin(item))
        pins.toggleVisibility()
        let halo = try XCTUnwrap(window.childWindows?.first as? PinHaloPanel)
        XCTAssertEqual(halo.sharingType, .readOnly)
        for include in [false, true, false] {
            config.update { $0.capture.includesPinsInScreenshots = include }
            await env.captureCoordinator.withCaptureOptions(for: .edit) { options in
                for layer in [window as NSWindow, halo] {
                    XCTAssertEqual(options.excludedWindowIDs.contains(CGWindowID(layer.windowNumber)), !include)
                }
            }
            let ocrOptions = env.ocrCoordinator.fullScreenCaptureOptions
            for layer in [window as NSWindow, halo] {
                XCTAssertTrue(ocrOptions.excludedWindowIDs.contains(CGWindowID(layer.windowNumber)))
                XCTAssertEqual(layer.sharingType, .readOnly)
            }
            XCTAssertTrue(visiblePin(item) === window)
        }
        config.update { $0.capture.allowSelfCapture = true }
        config.update { $0.capture.allowSelfCapture = false }
        XCTAssertEqual(window.sharingType, .readOnly)
        XCTAssertEqual(toolbar.sharingType, .none)
        remote = false
        pins.refreshRemoteSharing()
        XCTAssertEqual(window.sharingType, .none)
        XCTAssertEqual(halo.sharingType, .none)
        XCTAssertTrue(window.isVisible)
        remote = true
        pins.refreshRemoteSharing()
        XCTAssertEqual(try XCTUnwrap(visiblePin(item)).sharingType, .readOnly)
        XCTAssertNil(visiblePin(hidden))
        pins.setGroup("hidden", visible: true)
        let revealed = try XCTUnwrap(visiblePin(hidden))
        XCTAssertEqual(revealed.sharingType, .readOnly)
        await ScreenCaptureProtection.withCapturablePins {
            remote = false
            pins.refreshRemoteSharing()
            XCTAssertEqual(revealed.sharingType, .readOnly)
        }
        XCTAssertEqual(revealed.sharingType, .none)
    }

    func testRemoteSharingIncludesStartupRestoreClipboardAndReopenedPins() throws {
        _ = NSApplication.shared
        guard NSScreen.main != nil else { throw XCTSkip("需要 macOS WindowServer") }
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let config = ConfigStore(fileURL: root.appendingPathComponent("settings.json"))
        let storage = root.appendingPathComponent("pins")
        let image = try textImage("PIN")
        let saved = PinGroupManager(config: config, storageDirectory: storage, presentsWindows: false)
        let item = saved.show(image)
        saved.flushPersistence()
        let pins = PinGroupManager(config: config, storageDirectory: storage)
        let env = AppEnvironment(config: config, pinGroups: pins)
        let board = NSPasteboard.withUniqueName()
        var remote = true
        pins.start { remote }
        defer {
            remote = false
            pins.refreshRemoteSharing()
            board.releaseGlobally()
            env.toast.dismissAll()
            pins.closeAll()
            pins.flushPersistence()
            ScreenCaptureProtection.setAllowsWindowCapture(false)
            try? FileManager.default.removeItem(at: root)
        }
        XCTAssertEqual(try XCTUnwrap(visiblePin(item)).sharingType, .readOnly)
        XCTAssertTrue(env.pinTransfer.copySilently(image, to: board))
        let picture = try XCTUnwrap(env.pinTransfer.pinFromPasteboard(from: board))
        XCTAssertEqual(try XCTUnwrap(visiblePin(picture)).sharingType, .readOnly)
        env.pinTransfer.copy("测试文字", to: board)
        let text = try XCTUnwrap(env.pinTransfer.pinFromPasteboard(from: board))
        XCTAssertEqual(try XCTUnwrap(visiblePin(text)).sharingType, .readOnly)
        pins.close(text.id)
        XCTAssertNil(visiblePin(text))
        pins.restoreLastClosed()
        XCTAssertEqual(try XCTUnwrap(visiblePin(text)).sharingType, .readOnly)
        XCTAssertTrue(pins.replaceImage(text.id, with: image, scale: 1))
        config.update { $0.capture.allowSelfCapture = true }
        remote = false
        pins.refreshRemoteSharing()
        XCTAssertEqual(try XCTUnwrap(visiblePin(text)).sharingType, .readOnly)
        config.update { $0.capture.allowSelfCapture = false }
        for pin in [item, picture, text] {
            XCTAssertEqual(try XCTUnwrap(visiblePin(pin)).sharingType, .none)
        }
    }

    func testPinPixelsInSystemCaptureWhenPermissionAlreadyGranted() async throws {
        guard CGPreflightScreenCaptureAccess(), let screen = NSScreen.screens.first else {
            throw XCTSkip("实屏像素检查需要已有录屏权限和显示器")
        }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        config.update { $0.pin.showShadow = false; $0.pin.snapToEdges = false }
        let manager = PinGroupManager(config: config, storageDirectory: directory.appendingPathComponent("pins"))
        let env = AppEnvironment(config: config, pinGroups: manager)
        let rect = CGRect(x: screen.visibleFrame.midX, y: screen.visibleFrame.midY, width: 80, height: 80)
        let backdrop = NSPanel(contentRect: rect, styleMask: [.borderless, .nonactivatingPanel],
                               backing: .buffered, defer: false)
        backdrop.backgroundColor = .green
        backdrop.level = .floating
        backdrop.orderFrontRegardless()
        defer { manager.closeAll(); manager.flushPersistence(); backdrop.close() }
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let color = try XCTUnwrap(CGContext(data: nil, width: 80, height: 80, bitsPerComponent: 8,
            bytesPerRow: 320, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        color.setFillColor(red: 1, green: 0, blue: 0, alpha: 1)
        color.fill(CGRect(x: 0, y: 0, width: 80, height: 80))
        let item = manager.show(try XCTUnwrap(color.makeImage()), at: rect.origin)
        let sample = CGRect(x: rect.midX, y: screen.frame.maxY - rect.midY, width: 2, height: 2)
        for include in [false, true, false] {
            config.update { $0.capture.includesPinsInScreenshots = include }
            let captured = try await env.captureCoordinator.withCaptureOptions(for: .edit) { options in
                let pin = try XCTUnwrap(NSApp.windows.compactMap { $0 as? PinPanel }.first {
                    $0.isVisible && ($0.contentView as? PinImageView)?.item.id == item.id
                })
                pin.level = .statusBar
                pin.displayIfNeeded()
                try await Task.sleep(for: .milliseconds(90))
                return try await env.capture.capture(rect: sample, options: options)
            }
            var bytes = [UInt8](repeating: 0, count: 4)
            let context = try XCTUnwrap(CGContext(data: &bytes, width: 1, height: 1, bitsPerComponent: 8,
                bytesPerRow: 4, space: space,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue))
            context.draw(captured, in: CGRect(x: 0, y: 0, width: 1, height: 1))
            XCTAssertGreaterThan(include ? bytes[0] : bytes[1], 155)
            XCTAssertLessThan(include ? bytes[1] : bytes[0], 90)
        }
    }

    func testTextPinRendersCardPreservesSourceTextAcrossPersistenceAndCopiesTextOrImage() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let config = ConfigStore(fileURL: root.appendingPathComponent("settings.json"))
        let storage = root.appendingPathComponent("pins", isDirectory: true)
        let manager = PinGroupManager(config: config, storageDirectory: storage, presentsWindows: false)

        let sample = "工单 #4821\n复现步骤：先开启自动保存，再点击保存并复制"
        let rendered = try XCTUnwrap(PinTextRenderer.render(sample, isDark: true, scale: 2))
        XCTAssertEqual(rendered.scale, 2)
        XCTAssertGreaterThanOrEqual(rendered.image.width, Int(PinTextRenderer.minimumWidth * 2))
        XCTAssertLessThanOrEqual(rendered.image.width, Int(PinTextRenderer.maximumWidth * 2))
        XCTAssertGreaterThan(rendered.image.height, 60)

        let item = manager.show(rendered.image, at: CGPoint(x: 120, y: 140), scale: rendered.scale, sourceText: sample)
        XCTAssertEqual(item.sourceText, sample)

        let textBoard = NSPasteboard.withUniqueName()
        defer { textBoard.releaseGlobally() }
        manager.copyToPasteboard(item.id, to: textBoard)
        XCTAssertEqual(textBoard.string(forType: .string), sample, "纯文字贴图默认复制应还原原始文本")

        let imageBoard = NSPasteboard.withUniqueName()
        defer { imageBoard.releaseGlobally() }
        manager.copyImageToPasteboard(item.id, to: imageBoard)
        let env = AppEnvironment(config: config)
        let copiedImage = try XCTUnwrap(env.pinTransfer.imagePayload(from: imageBoard)?.image)
        XCTAssertEqual(copiedImage.width, rendered.image.width)
        XCTAssertEqual(copiedImage.height, rendered.image.height)

        manager.flushPersistence()
        let restored = PinGroupManager(config: config, storageDirectory: storage, presentsWindows: false)
        XCTAssertEqual(restored.items.first?.sourceText, sample, "重启恢复贴图后仍应保留原始文本")
    }

    func testPinTransferReadsPlainTextRejectsWhitespaceAndSupportsCommandCOnPinView() throws {
        _ = NSApplication.shared
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let config = ConfigStore(fileURL: root.appendingPathComponent("settings.json"))
        let env = AppEnvironment(config: config)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }

        board.clearContents()
        board.setString("   \n\t  ", forType: .string)
        XCTAssertNil(env.pinTransfer.textPayload(from: board))

        board.clearContents()
        board.setString("  TICKET-9921  ", forType: .string)
        XCTAssertEqual(env.pinTransfer.textPayload(from: board), "  TICKET-9921  ")

        let rendered = try XCTUnwrap(PinTextRenderer.render("TICKET-9921", isDark: false, scale: 2))
        let pin = PinItem(image: rendered.image, frame: CGRect(x: 0, y: 0, width: 160, height: 60),
                          scale: 2, sourceText: "TICKET-9921")
        let view = PinImageView(item: pin)
        var copied = 0
        view.onCopy = { copied += 1 }
        let cmdC = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command,
            timestamp: 0, windowNumber: 0, context: nil,
            characters: "c", charactersIgnoringModifiers: "c", isARepeat: false, keyCode: 8
        ))
        view.keyDown(with: cmdC)
        XCTAssertEqual(copied, 1)
    }

    func testCompleteScreenshotOutputsHonorAutoSaveAndAutoCopyWithPasteboard() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let saveDir = root.appendingPathComponent("captures", isDirectory: true)
        let config = ConfigStore(fileURL: root.appendingPathComponent("settings.json"))
        let env = AppEnvironment(config: config)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }

        func solid(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat) throws -> CGImage {
            let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
            let ctx = try XCTUnwrap(CGContext(
                data: nil, width: 4, height: 4, bitsPerComponent: 8, bytesPerRow: 16, space: space,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
            ))
            ctx.setFillColor(CGColor(colorSpace: space, components: [r, g, b, 1])!)
            ctx.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
            return try XCTUnwrap(ctx.makeImage())
        }

        let red = try solid(1, 0, 0)
        let blue = try solid(0, 0, 1)

        // 仅复制时不向自动保存目录写文件
        config.update {
            $0.capture.saveDirectory = saveDir.path
            $0.capture.saveFormat = "png"
            $0.capture.autoCopyToClipboard = true
            $0.capture.autoSaveToFile = false
        }
        XCTAssertTrue(env.completeScreenshotOutputs(red, to: board))
        XCTAssertFalse(FileManager.default.fileExists(atPath: saveDir.path))
        XCTAssertNotNil(env.pinTransfer.imagePayload(from: board))

        // 同时开启保存与复制：连续保存两张都落盘且不覆盖，剪贴板更新为最新一张
        config.update {
            $0.capture.autoCopyToClipboard = true
            $0.capture.autoSaveToFile = true
        }
        XCTAssertTrue(env.completeScreenshotOutputs(red, to: board))
        XCTAssertTrue(env.completeScreenshotOutputs(blue, to: board))
        let files = try FileManager.default.contentsOfDirectory(atPath: saveDir.path).filter { $0.hasSuffix(".png") }
        XCTAssertEqual(files.count, 2)
        XCTAssertNotNil(env.pinTransfer.imagePayload(from: board)?.image)

        // 仅自动保存时不改写剪贴板
        board.clearContents()
        board.setString("keep-me", forType: .string)
        config.update {
            $0.capture.autoCopyToClipboard = false
            $0.capture.autoSaveToFile = true
        }
        XCTAssertTrue(env.completeScreenshotOutputs(red, to: board))
        XCTAssertEqual(board.string(forType: .string), "keep-me")
        let filesAfterSaveOnly = try FileManager.default.contentsOfDirectory(atPath: saveDir.path).filter { $0.hasSuffix(".png") }
        XCTAssertEqual(filesAfterSaveOnly.count, 3)
    }

    func testPinImageViewDirectTextSelectionWithoutModifiers() throws {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let ctx = try XCTUnwrap(CGContext(
            data: nil, width: 200, height: 100, bitsPerComponent: 8, bytesPerRow: 800, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        ))
        let img = try XCTUnwrap(ctx.makeImage())
        let item = PinItem(image: img, frame: CGRect(x: 0, y: 0, width: 200, height: 100), scale: 1)
        let view = PinImageView(item: item)

        let text = "Hello World"
        let chars = text.enumerated().map { idx, ch in
            PinTextCharacter(
                lineIndex: 0,
                character: String(ch),
                normalizedBounds: CGRect(x: 0.1 + CGFloat(idx) * 0.06, y: 0.4, width: 0.06, height: 0.2)
            )
        }
        let line = PinTextLine(
            lineIndex: 0,
            text: text,
            normalizedBounds: CGRect(x: 0.1, y: 0.4, width: 0.66, height: 0.2),
            charStart: 0,
            charEnd: chars.count - 1
        )
        view.installTextDocumentForTesting(PinTextDocument(lines: [line], chars: chars))

        // 空白处不命中文字（留给贴图拖动）
        XCTAssertNil(view.hitLineIndex(at: CGPoint(x: 5, y: 5)))
        // 文字行边缘 4pt 外扩区也能直接命中（无需精准点在笔画上、无需按 Shift）
        XCTAssertEqual(view.hitLineIndex(at: CGPoint(x: 16, y: 50)), 0)
        // 直接左键拖选 "Hello"（无任何修饰键）
        let down = try XCTUnwrap(NSEvent.mouseEvent(
            with: .leftMouseDown, location: CGPoint(x: 22, y: 50), modifierFlags: [],
            timestamp: 0, windowNumber: 0, context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        let drag = try XCTUnwrap(NSEvent.mouseEvent(
            with: .leftMouseDragged, location: CGPoint(x: 74, y: 50), modifierFlags: [],
            timestamp: 0.02, windowNumber: 0, context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        let up = try XCTUnwrap(NSEvent.mouseEvent(
            with: .leftMouseUp, location: CGPoint(x: 74, y: 50), modifierFlags: [],
            timestamp: 0.04, windowNumber: 0, context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        view.mouseDown(with: down)
        view.mouseDragged(with: drag)
        view.mouseUp(with: up)
        XCTAssertEqual(view.activeSelectedText, "Hello")

        // 双击文字行选中整行
        let dbl = try XCTUnwrap(NSEvent.mouseEvent(
            with: .leftMouseDown, location: CGPoint(x: 50, y: 50), modifierFlags: [],
            timestamp: 0.1, windowNumber: 0, context: nil, eventNumber: 2, clickCount: 2, pressure: 1
        ))
        view.mouseDown(with: dbl)
        XCTAssertEqual(view.activeSelectedText, "Hello World")
    }
}
