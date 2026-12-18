import AppKit
import CoreGraphics
import TapSnapConfig
import TapSnapCore
import TapSnapPrivacy
import TapSnapSystem
import XCTest
@testable import TapSnapApp
@testable import TapSnapScreen

@MainActor
final class LongShotPreviewTests: XCTestCase {
    private func image(width: Int = 600, height: Int = 6000, patterned: Bool = false) -> CGImage {
        let context = CGContext(data: nil, width: width, height: height,
                                bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceRGB(),
                                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        context.setFillColor(NSColor.white.cgColor)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        if patterned {
            var seed: UInt32 = 42
            for row in 0..<height {
                seed = seed &* 1_664_525 &+ 1_013_904_223
                context.setFillColor(CGColor(gray: CGFloat(seed >> 24) / 255, alpha: 1))
                context.fill(CGRect(x: 0, y: row, width: width, height: 1))
            }
        }
        return context.makeImage()!
    }

    private func descendants(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap(descendants)
    }

    private func previewWindow() throws -> NSWindow {
        try XCTUnwrap(NSApp.windows.first { window in
            guard window.isVisible, let content = window.contentView else { return false }
            return descendants(content).contains { $0 is LongShotPreviewView }
        })
    }

    private func requireWindowServer() throws {
        _ = NSApplication.shared
        guard !NSScreen.screens.isEmpty else {
            throw XCTSkip("预览窗口测试需要 macOS WindowServer")
        }
    }

    private func screen(visibleFrame: CGRect? = nil, frame: CGRect? = nil, scale: CGFloat? = nil) -> ScreenDescriptor {
        let actual = ScreenLayout.current()[0]
        return ScreenDescriptor(id: actual.id, frame: frame ?? actual.frame,
                                visibleFrame: visibleFrame ?? actual.visibleFrame,
                                scale: scale ?? actual.scale, isMain: true, localizedName: "Test")
    }

    func testLiveHintDoesNotOverlapFinishOrCancel() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showLive(on: screen(), avoiding: nil, onFinish: {}, onCancel: {})
        let window = try previewWindow()
        let content = try XCTUnwrap(window.contentView)
        content.layoutSubtreeIfNeeded()
        let views = descendants(content)
        let hint = try XCTUnwrap(views.compactMap { $0 as? NSTextField }.first {
            $0.stringValue.contains("滚动")
        })
        for button in views.compactMap({ $0 as? NSButton }).filter({ ["完成", "取消"].contains($0.title) }) {
            XCTAssertFalse(hint.convert(hint.bounds, to: content)
                .intersects(button.convert(button.bounds, to: content)))
        }
    }

    func testMissingScrollViewportStitchesOriginalRetinaSelectionWithoutAskingAgain() async throws {
        try requireWindowServer()
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        config.update { $0.longShot.autoScroll = false }
        let streamer = ScreenStreamer(loadContent: {
            try await Task.sleep(for: .seconds(10))
            throw CaptureError.noDisplays
        })
        let session = LongShotSession(environment: AppEnvironment(config: config),
                                      makeStreamer: { streamer }, resolveRegion: { _, _, _ in nil })
        defer { session.cancel() }
        let origin = screen().frame.origin
        let rect = CGRect(x: origin.x + 60, y: origin.y + 60, width: 160, height: 120)
        let display = screen(frame: rect, scale: 2)
        let page = image(width: 320, height: 470, patterned: true)
        func frame(at offset: Int) throws -> CGImage {
            try XCTUnwrap(page.cropping(to: CGRect(x: 0, y: offset, width: 320, height: 240)))
        }
        let first = try frame(at: 0)
        session.beginCapturing(rect: rect, screen: display, initialImage: first)
        let window = try previewWindow()
        let content = try XCTUnwrap(window.contentView)
        let views = descendants(content)
        let regionButton = try XCTUnwrap(views.compactMap { $0 as? NSButton }.first { $0.title == "滚动区域…" })
        let status = try XCTUnwrap(views.compactMap { $0 as? NSTextField }.first { $0.stringValue.contains("滚动") })
        let liveImage = try XCTUnwrap(views.compactMap { $0 as? LongShotPreviewView }.first)
        for _ in 0..<100 where liveImage.image == nil {
            try await Task.sleep(for: .milliseconds(10))
        }
        session.didScroll(at: CGPoint(x: rect.midX, y: rect.midY))
        for _ in 0..<100 {
            if status.stringValue.contains("沿用原选区"), liveImage.image != nil { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(status.stringValue.contains("沿用原选区"))
        XCTAssertTrue(window.isVisible)
        XCTAssertTrue(regionButton.isEnabled)
        XCTAssertFalse(NSApp.windows.contains { $0 is SelectionOverlayWindow && $0.isVisible })

        regionButton.performClick(nil)
        let overlay = try XCTUnwrap(NSApp.windows.first { $0 is SelectionOverlayWindow && $0.isVisible })
        let selection = try XCTUnwrap(overlay.contentView as? SelectionOverlayView)
        streamer.onFrame?(.init(image: try frame(at: 54), timestamp: Date()))
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            DispatchQueue.main.async { continuation.resume() }
        }
        XCTAssertEqual(liveImage.image?.height, first.height)

        selection.keyDown(with: keyEvent(code: 53, characters: "\u{1b}", window: overlay))
        XCTAssertFalse(overlay.isVisible)
        XCTAssertTrue(window.isVisible, "取消第二次框选应回到原长截图预览")

        func assertStitched(offset: Int) async throws {
            for _ in 0..<100 {
                if liveImage.image?.height == first.height + offset { break }
                try await Task.sleep(for: .milliseconds(10))
            }
            XCTAssertEqual(liveImage.image?.height, first.height + offset)
        }
        try await assertStitched(offset: 54)
        streamer.onFrame?(.init(image: try frame(at: 108), timestamp: Date()))
        try await assertStitched(offset: 108)
        XCTAssertEqual(window.title, "正在截取长图")
        XCTAssertFalse(regionButton.isEnabled)
    }

    func testScrollInSelectionMarginKeepsTheExistingSession() async throws {
        try requireWindowServer()
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        config.update { $0.longShot.autoScroll = false }
        let session = LongShotSession(environment: AppEnvironment(config: config), makeStreamer: {
            ScreenStreamer(loadContent: {
                try await Task.sleep(for: .seconds(10))
                throw CaptureError.noDisplays
            })
        }, resolveRegion: { _, selection, _ in
            let body = selection.insetBy(dx: 20, dy: 20)
            return ScrollRegionResolution(viewport: body, content: body)
        })
        defer { session.cancel() }
        let display = screen()
        let rect = CGRect(x: display.frame.minX + 60, y: display.frame.minY + 60, width: 300, height: 220)
        session.beginCapturing(rect: rect, screen: display,
                               initialImage: image(width: Int(rect.width * display.scale), height: Int(rect.height * display.scale)))
        let window = try previewWindow()
        let views = descendants(try XCTUnwrap(window.contentView))
        let status = try XCTUnwrap(views.compactMap { $0 as? NSTextField }.first { $0.stringValue.contains("滚动") })
        let finish = try XCTUnwrap(views.compactMap { $0 as? NSButton }.first { $0.title == "完成" })
        session.didScroll(at: CGPoint(x: rect.midX, y: rect.midY))
        for _ in 0..<100 {
            if status.stringValue.contains("已确定滚动区域") { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(status.stringValue.contains("已确定滚动区域"))
        session.didScroll(at: CGPoint(x: rect.midX, y: rect.minY + 5))
        XCTAssertTrue(finish.isEnabled)
        XCTAssertTrue(window.isVisible)
        XCTAssertEqual(window.title, "正在截取长图")
    }

    func testManualRightwardCaptureKeepsEarlyFramesWithoutWheelEvents() async throws {
        try requireWindowServer()
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        config.update { $0.longShot.autoScroll = false; $0.privacy.enabled = false }
        let rect = CGRect(x: 100, y: 100, width: 180, height: 90)
        // An unmapped display ID makes the synthetic stream the sole source of output pixels.
        let display = ScreenDescriptor(id: .max, frame: rect, visibleFrame: screen().visibleFrame,
                                       scale: 1, isMain: false, localizedName: "Test")
        let page = try XCTUnwrap(image(width: 90, height: 360, patterned: true).rotated(clockwise: true))
        func frame(at x: Int) throws -> CGImage {
            try XCTUnwrap(page.cropping(to: CGRect(x: x, y: 0, width: 180, height: 90)))
        }
        for finishDuringProbe in [false, true] {
            let release = DispatchSemaphore(value: 0)
            let probing = expectation(description: "Look up the selected horizontal viewport")
            let streamer = ScreenStreamer(loadContent: {
                try await Task.sleep(for: .seconds(10))
                throw CaptureError.noDisplays
            })
            let session = LongShotSession(environment: AppEnvironment(config: config), makeStreamer: { streamer },
                                         resolveRegion: { point, selection, direction in
                XCTAssertEqual(point, CGPoint(x: rect.midX, y: rect.midY))
                XCTAssertEqual(direction, .right)
                probing.fulfill()
                _ = release.wait(timeout: .now() + 3)
                return finishDuringProbe ? ScrollRegionResolution(viewport: selection, content: selection) : nil
            })
            defer { session.cancel() }
            let first = try frame(at: 0)
            session.beginCapturing(rect: rect, screen: display, initialImage: finishDuringProbe ? first : nil, direction: .right)
            if !finishDuringProbe { streamer.onFrame?(.init(image: first, timestamp: Date())) }
            await fulfillment(of: [probing], timeout: 2)
            let views = descendants(try XCTUnwrap(try previewWindow().contentView))
            let live = try XCTUnwrap(views.compactMap { $0 as? LongShotPreviewView }.first)
            // The first and last screen have no overlap. Dropping the middle frame breaks the stitch.
            for x in [0, 0, 90, 180, 180] { streamer.onFrame?(.init(image: try frame(at: x), timestamp: Date())) }
            await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
            if finishDuringProbe { session.finish() }
            release.signal()
            if !finishDuringProbe {
                for _ in 0..<100 where live.image?.width != page.width { try await Task.sleep(for: .milliseconds(10)) }
                XCTAssertEqual(live.image?.width, page.width)
                session.finish()
            }
            for _ in 0..<200 {
                if NSApp.windows.contains(where: { $0.isVisible && $0.title == "长截图预览" }) { break }
                try await Task.sleep(for: .milliseconds(10))
            }
            let result = try previewWindow()
            XCTAssertEqual(result.title, "长截图预览")
            let resultViews = descendants(try XCTUnwrap(result.contentView))
            let preview = try XCTUnwrap(resultViews.compactMap { $0 as? LongShotPreviewView }.first)
            XCTAssertEqual(preview.image?.width, page.width)
            XCTAssertEqual(preview.image?.height, page.height)
        }
    }

    func testFinishedLongShotOpensSameDocumentInScrollableEditor() async throws {
        try await checkPreviewEditorHandoff(direction: .down)
    }

    func testCroppedHorizontalLongShotKeepsPrivacyAndScrollsInEditor() async throws {
        try await checkPreviewEditorHandoff(direction: .right)
    }

    private func checkPreviewEditorHandoff(direction: LongShotDirection) async throws {
        try requireWindowServer()
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        config.update {
            $0.longShot.autoScroll = false
            $0.privacy.enabled = false
        }
        let environment = AppEnvironment(config: config)
        let session = LongShotSession(environment: environment, makeStreamer: {
            ScreenStreamer(loadContent: {
                try await Task.sleep(for: .seconds(10))
                throw CaptureError.noDisplays
            })
        })
        environment.longShot = session
        defer { session.cancel() }
        let display = screen()
        let rect = CGRect(x: display.frame.minX + 60, y: display.frame.minY + 60, width: 300, height: 220)
        let horizontal = direction == .right
        let screenshot = image(width: Int((horizontal ? 3000 : rect.width) * display.scale),
                               height: Int((horizontal ? rect.height : 3000) * display.scale))
        session.beginCapturing(rect: rect, screen: display, initialImage: screenshot, direction: direction)
        XCTAssertTrue(environment.isUpdateInteractionBusy)

        let liveContent = try XCTUnwrap(try previewWindow().contentView)
        let finish = try XCTUnwrap(descendants(liveContent).compactMap { $0 as? NSButton }.first { $0.title == "完成" })
        finish.performClick(nil)
        for _ in 0..<100 {
            if NSApp.windows.contains(where: { $0.isVisible && $0.title == "长截图预览" }) { break }
            try await Task.sleep(for: .milliseconds(10))
        }

        let preview = try previewWindow()
        XCTAssertTrue(environment.isUpdateInteractionBusy)
        let content = try XCTUnwrap(preview.contentView)
        let views = descendants(content)
        let previewLayer = try XCTUnwrap(views.compactMap { $0 as? EditItemLayerView }.first)
        let editor = try XCTUnwrap(previewLayer.controller)
        defer { editor.close() }
        let document = editor.document
        let mask = PrivacyMaskItem(bounds: CGRect(x: horizontal ? 450 : 12, y: 120, width: 80, height: 20),
                                   appearance: .init(style: .solid, rgb: 0))
        editor.add(mask)
        if horizontal {
            let previewView = try XCTUnwrap(views.compactMap { $0 as? LongShotPreviewView }.first)
            previewView.setQuickCrop(0.1...0.9)
        }

        let edit = try XCTUnwrap(views.compactMap { $0 as? NSButton }.first { $0.title == "编辑" })
        edit.performClick(nil)
        XCTAssertFalse(preview.isVisible)
        XCTAssertTrue(environment.isUpdateInteractionBusy)
        let editorWindow = try XCTUnwrap(NSApp.windows.first { $0.isVisible && $0.title == "TapSnap 编辑" })
        let editorContent = try XCTUnwrap(editorWindow.contentView)
        editorContent.layoutSubtreeIfNeeded()
        let editorLayer = try XCTUnwrap(descendants(editorContent).compactMap { $0 as? EditItemLayerView }.first)
        XCTAssertTrue(editorLayer.controller === editor)
        XCTAssertTrue(editorLayer.controller?.document === document)
        XCTAssertEqual(document.baseImage.width, screenshot.width)
        XCTAssertEqual(document.baseImage.height, screenshot.height)
        XCTAssertEqual(document.items.map(\.id), [mask.id])
        XCTAssertTrue(editor.canUndo)

        let scroll = try XCTUnwrap(editorLayer.enclosingScrollView)
        let scrollDocument = try XCTUnwrap(scroll.documentView)
        if horizontal {
            XCTAssertEqual(document.outputPixelBounds, CGRect(x: CGFloat(screenshot.width) * 0.1, y: 0,
                                                              width: CGFloat(screenshot.width) * 0.8,
                                                              height: CGFloat(screenshot.height)))
            XCTAssertGreaterThan(scrollDocument.frame.width, scroll.contentSize.width)
            scroll.contentView.scroll(to: CGPoint(x: 100, y: 0))
            scroll.reflectScrolledClipView(scroll.contentView)
            XCTAssertGreaterThan(scroll.contentView.bounds.minX, 0)
        } else {
            XCTAssertGreaterThan(scrollDocument.frame.height, scroll.contentSize.height)
            scroll.contentView.scroll(to: CGPoint(x: 0, y: 100))
            scroll.reflectScrolledClipView(scroll.contentView)
            XCTAssertGreaterThan(scroll.contentView.bounds.minY, 0)
        }
        editor.close()
        XCTAssertFalse(environment.isUpdateInteractionBusy)
    }

    func testLongImageUsesTheEditableCanvasAndReenablesOutputAfterScan() async throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        let screenshot = image(width: 600, height: 2600)
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = ConfigStore(fileURL: directory.appendingPathComponent("settings.json"))
        config.update { settings in
            for rule in PrivacyRule.allCases { settings.privacy[rule] = .off }
        }
        let editor = EditController(environment: AppEnvironment(config: config), image: screenshot,
                                    scale: 2, style: EditItemStyle())
        var output: CGImage?
        editor.scanPrivacy()
        panel.showResult(screenshot, actions: [("复制", { output = editor.renderedImage() })],
                         privacyEditor: editor, onEdit: {}, onClose: {})
        let window = try previewWindow()
        let content = try XCTUnwrap(window.contentView)
        let views = descendants(content)
        let copy = try XCTUnwrap(views.compactMap { $0 as? NSButton }.first { $0.title == "复制" })
        let edit = try XCTUnwrap(views.compactMap { $0 as? NSButton }.first { $0.title == "编辑" })
        let canvas = try XCTUnwrap(views.compactMap { $0 as? EditItemLayerView }.first)
        XCTAssertTrue(canvas.controller === editor)
        XCTAssertFalse(copy.isEnabled)
        XCTAssertTrue(edit.isEnabled)
        let deadline = ContinuousClock.now + .seconds(10)
        while !copy.isEnabled && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        guard copy.isEnabled else {
            XCTFail("隐私扫描结束后应恢复复制按钮，当前扫描状态：\(editor.privacy.phase)")
            return
        }
        editor.add(PrivacyMaskItem(bounds: CGRect(x: 12, y: 120, width: 80, height: 20),
                                   appearance: .init(style: .solid, rgb: 0)))
        XCTAssertTrue(copy.isEnabled)
        copy.performClick(nil)
        let result = try XCTUnwrap(output)
        XCTAssertEqual(result.width, 600)
        XCTAssertEqual(result.height, 2600)
        let data = try XCTUnwrap(result.dataProvider?.data) as Data
        let offset = 246 * result.bytesPerRow + 30 * 4
        XCTAssertEqual(Array(data[offset..<(offset + 4)]), [0, 0, 0, 255])
    }

    func testLivePanelRemainsWithinSmallVisibleScreen() throws {
        try requireWindowServer()
        let visible = CGRect(x: 100, y: 100, width: 320, height: 300)
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showLive(on: screen(visibleFrame: visible), avoiding: nil, onFinish: {}, onCancel: {})
        XCTAssertTrue(visible.contains(try previewWindow().frame), "完成和取消不能落在屏幕外")
    }

    func testLiveDockFitsAllFourActionsWithTextPadding() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        for width: CGFloat in [480, 320] {
            let visible = CGRect(x: 100, y: 100, width: width, height: 300)
            panel.showLive(on: screen(visibleFrame: visible), avoiding: nil, direction: width == 320 ? .right : .down,
                           onFinish: {}, onCancel: {},
                           onSelectScrollRegion: {}, onToggleAutomaticScroll: {})
            let window = try previewWindow()
            let content = try XCTUnwrap(window.contentView)
            for active in [false, true] {
                panel.setAutomaticScroll(active)
                content.layoutSubtreeIfNeeded()
                let views = descendants(content)
                let buttons = views.compactMap { $0 as? LiquidGlassPillButton }.filter { !$0.isHidden }
                XCTAssertEqual(buttons.map(\.title), ["取消", "滚动区域…", active ? "暂停滚动" : "自动滚动", "完成"])
                let scroll = try XCTUnwrap(views.compactMap { $0 as? NSScrollView }.first)
                for (index, button) in buttons.enumerated() {
                    let label = ceil(button.attributedTitle.size().width)
                    let icon = button.image.map { ceil($0.size.width) + 4 } ?? 0
                    XCTAssertGreaterThanOrEqual(button.frame.width, label + icon + 16, button.title)
                    let rect = button.convert(button.bounds, to: content)
                    XCTAssertTrue(content.bounds.contains(rect))
                    XCTAssertFalse(scroll.frame.intersects(rect))
                    for other in buttons.dropFirst(index + 1) {
                        XCTAssertFalse(button.frame.intersects(other.frame))
                    }
                }
                XCTAssertEqual(Set(buttons.map { $0.frame.midY }).count, width == 320 ? 2 : 1)
            }
        }
    }

    func testResultMinimapShowsPositionAndReceivesClicksOnBothAxes() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        for direction in [LongShotDirection.down, .right] {
            let horizontal = direction == .right
            let page = horizontal ? image(width: 6000, height: 600) : image()
            panel.showResult(page, direction: direction, actions: [], onClose: {})
            let window = try previewWindow()
            let content = try XCTUnwrap(window.contentView)
            content.layoutSubtreeIfNeeded()
            let views = descendants(content)
            let map = try XCTUnwrap(views.first { $0.toolTip == "点击或拖动快速跳转到长图任意位置" })
            let scroll = try XCTUnwrap(views.compactMap { $0 as? NSScrollView }.first)
            XCTAssertFalse(map.isHidden)
            let bitmap = try XCTUnwrap(map.bitmapImageRepForCachingDisplay(in: map.bounds))
            map.cacheDisplay(in: map.bounds, to: bitmap)
            let blue = (0..<bitmap.pixelsHigh).contains { y in
                (0..<bitmap.pixelsWide).contains { x in
                    guard let color = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { return false }
                    return color.blueComponent - color.redComponent > 0.35
                }
            }
            XCTAssertTrue(blue, "缩略图的蓝色可视范围不能被背景盖住")
            let point = CGPoint(x: map.bounds.width * (horizontal ? 0.8 : 0.5),
                                y: map.bounds.height * (horizontal ? 0.5 : 0.8))
            let hit = try XCTUnwrap(content.hitTest(map.convert(point, to: content.superview)))
            XCTAssertTrue(hit === map, "不能让背景拦截缩略图上的点击")
            let event = try XCTUnwrap(NSEvent.mouseEvent(with: .leftMouseDown, location: map.convert(point, to: nil),
                modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                eventNumber: 1, clickCount: 1, pressure: 1))
            if hit === map { hit.mouseDown(with: event) }
            let offset = scroll.documentVisibleRect.origin
            XCTAssertGreaterThan(horizontal ? offset.x : offset.y, 100)
        }
    }

    func testResultHasScrollableReadableImageAndFixedActions() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showResult(image(), actions: [("贴图", {}), ("复制", {}), ("保存", {})], onClose: {})
        let window = try previewWindow()
        let content = try XCTUnwrap(window.contentView)
        content.layoutSubtreeIfNeeded()
        let scroll = try XCTUnwrap(descendants(content).compactMap { $0 as? NSScrollView }.first,
                                  "长图预览需要滚动查看，不能整图缩成细条")
        let document = try XCTUnwrap(scroll.documentView)
        XCTAssertGreaterThan(document.bounds.height, scroll.contentSize.height * 3)
        XCTAssertGreaterThan(document.bounds.width, 250)
        let save = try XCTUnwrap(descendants(content).compactMap { $0 as? NSButton }.first { $0.title == "保存" })
        XCTAssertNil(save.enclosingScrollView, "操作按钮应固定在滚动区外")
        XCTAssertTrue(window.canBecomeKey, "结果窗口必须能接收键盘快捷键")
        window.setContentSize(NSSize(width: 360, height: 240))
        content.layoutSubtreeIfNeeded()
        for button in descendants(content).compactMap({ $0 as? NSButton }) {
            XCTAssertTrue(content.bounds.contains(button.convert(button.bounds, to: content)),
                          "缩小预览时操作按钮仍应完整可见")
        }
    }

    func testOriginalPixelModeUsesDisplayBackingScale() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showResult(image(), actions: [], onClose: {})
        let window = try previewWindow()
        let content = try XCTUnwrap(window.contentView)
        let mode = try XCTUnwrap(descendants(content).compactMap { $0 as? NSSegmentedControl }.first)
        mode.selectedSegment = 1
        mode.sendAction(mode.action, to: mode.target)
        let preview = try XCTUnwrap(descendants(content).compactMap { $0 as? LongShotPreviewView }.first)
        XCTAssertEqual(preview.displayScale * window.backingScaleFactor, 1, accuracy: 0.001)
    }

    func testTrimBottomButtonKeepsOnePixelAndCanReset() throws {
        try requireWindowServer()
        let context = try XCTUnwrap(CGContext(data: nil, width: 120, height: 2001, bitsPerComponent: 8,
                                             bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                             bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(NSColor.white.cgColor)
        context.fill(CGRect(x: 0, y: 0, width: 120, height: 2001))
        context.setFillColor(NSColor.black.cgColor)
        context.fill(CGRect(x: 119, y: 2000, width: 1, height: 1))
        let original = try XCTUnwrap(context.makeImage())
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showResult(original, actions: [], onClose: {})
        let content = try XCTUnwrap(try previewWindow().contentView)
        let button = try XCTUnwrap(descendants(content).compactMap { $0 as? NSButton }.first { $0.title == "去除底部留白" })
        button.performClick(nil)
        XCTAssertEqual(LongShotPreviewPanel.crop(original, direction: .down, fraction: panel.cropFraction).height, 1)
        XCTAssertEqual(button.title, "还原底部留白")
        button.performClick(nil)
        XCTAssertEqual(panel.cropFraction, 0...1)
        XCTAssertEqual(button.title, "去除底部留白")
    }

    func testLiveFollowsNewContentUnlessUserScrolledBack() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showLive(on: screen(), avoiding: nil, onFinish: {}, onCancel: {})
        panel.update(image: image(height: 3000), viewportLength: 500)
        let content = try XCTUnwrap(try previewWindow().contentView)
        let scroll = try XCTUnwrap(descendants(content).compactMap { $0 as? NSScrollView }.first)
        let document = try XCTUnwrap(scroll.documentView)
        XCTAssertEqual(scroll.contentView.bounds.maxY, document.frame.maxY, accuracy: 1)
        scroll.contentView.scroll(to: .zero)
        scroll.reflectScrolledClipView(scroll.contentView)
        panel.update(image: image(height: 4000), viewportLength: 500)
        XCTAssertEqual(scroll.contentView.bounds.minY, 0, accuracy: 1,
                       "回看旧内容时不能被新帧强制拉回底部")
    }

    func testClosingLiveWindowCancelsAndExistingWindowCanBeRestored() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        var cancelled = 0
        panel.showLive(on: screen(), avoiding: nil, onFinish: {}, onCancel: { cancelled += 1 })
        let window = try previewWindow()
        window.orderOut(nil)
        panel.showExisting()
        XCTAssertTrue(window.isVisible)
        window.performClose(nil)
        XCTAssertEqual(cancelled, 1)
        XCTAssertNil(panel.windowNumber)
    }

    func testLivePreviewStaysProtectedEvenInSelfCaptureMode() throws {
        try requireWindowServer()
        let original = ScreenCaptureProtection.allowsWindowCapture
        defer { ScreenCaptureProtection.setAllowsWindowCapture(original) }
        ScreenCaptureProtection.setAllowsWindowCapture(true)
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        let descriptor = screen()
        panel.showLive(on: descriptor, avoiding: descriptor.frame, onFinish: {}, onCancel: {})
        let window = try previewWindow()
        XCTAssertEqual(window.sharingType, .none)
        ScreenCaptureProtection.setAllowsWindowCapture(false)
        ScreenCaptureProtection.setAllowsWindowCapture(true)
        XCTAssertEqual(window.sharingType, .none)
        let options = panel.captureOptions(hideDesktopIcons: true)
        let id = CGWindowID(window.windowNumber)
        XCTAssertTrue(options.excludingCurrentApplication)
        XCTAssertTrue(options.hideDesktopIcons)
        XCTAssertEqual(options.excludedWindowIDs, [id])
        XCTAssertTrue(ScreenCaptureService.shouldExcludeWindow(id: id, processID: nil, layer: 0, options: options,
                                                              currentProcessID: ProcessInfo.processInfo.processIdentifier))
        if NSScreen.screens.contains(where: {
            !$0.visibleFrame.intersects(descriptor.visibleFrame) && $0.visibleFrame.width >= window.frame.width + 24
                && $0.visibleFrame.height >= window.frame.height + 24
        }) {
            XCTAssertFalse(window.frame.intersects(descriptor.visibleFrame), "整屏长截图时优先将预览放到空闲显示器")
        }
        window.setFrameOrigin(descriptor.visibleFrame.origin)
        panel.setFinishing(avoiding: descriptor.frame)
        XCTAssertFalse(window.isVisible, "预览被拖回选区后，收尾取帧前要先隐藏")
    }

    func testLiveAvoidanceConvertsSelectionFromDisplayCoordinates() throws {
        try requireWindowServer()
        let descriptor = screen()
        guard descriptor.visibleFrame.width > 700, descriptor.visibleFrame.height > 600 else {
            throw XCTSkip("避让测试需要可容纳两列预览的显示器")
        }
        let avoidInAppKit = CGRect(x: descriptor.visibleFrame.maxX - 350,
                                  y: descriptor.visibleFrame.minY, width: 350, height: 480)
        let desktopTop = try XCTUnwrap(NSScreen.screens.first).frame.maxY
        let selection = CGRect(x: avoidInAppKit.minX, y: desktopTop - avoidInAppKit.maxY,
                               width: avoidInAppKit.width, height: avoidInAppKit.height)
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showLive(on: descriptor, avoiding: selection, onFinish: {}, onCancel: {})
        XCTAssertFalse(try previewWindow().frame.intersects(avoidInAppKit))
    }

    private func keyEvent(code: UInt16, characters: String, window: NSWindow) -> NSEvent {
        NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
                        timestamp: 0, windowNumber: window.windowNumber, context: nil,
                        characters: characters, charactersIgnoringModifiers: characters,
                        isARepeat: false, keyCode: code)!
    }

    func testLiveUnmodifiedReturnAndEscapeReachButtons() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        var finished = 0
        var cancelled = 0
        panel.showLive(on: screen(), avoiding: nil,
                       onFinish: { finished += 1 }, onCancel: { cancelled += 1 })
        let window = try previewWindow()
        window.makeKeyAndOrderFront(nil)
        let content = try XCTUnwrap(window.contentView)
        for button in descendants(content).compactMap({ $0 as? NSButton }) {
            XCTAssertEqual(button.keyEquivalentModifierMask, [], "完成/取消不应要求额外按住 Command")
        }
        XCTAssertTrue(window.performKeyEquivalent(with: keyEvent(code: 36, characters: "\r", window: window)))
        XCTAssertEqual(finished, 1)
        XCTAssertTrue(window.performKeyEquivalent(with: keyEvent(code: 53, characters: "\u{1b}", window: window)))
        XCTAssertEqual(cancelled, 1)
    }

    func testHorizontalLivePreviewFollowsRightEdgeUntilScrolledBack() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        panel.showLive(on: screen(), avoiding: nil, direction: .right, onFinish: {}, onCancel: {})
        panel.update(image: image(width: 3000, height: 500), viewportLength: 600)
        let content = try XCTUnwrap(try previewWindow().contentView)
        let scroll = try XCTUnwrap(descendants(content).compactMap { $0 as? NSScrollView }.first)
        let document = try XCTUnwrap(scroll.documentView)
        XCTAssertGreaterThan(document.frame.width, scroll.contentSize.width)
        XCTAssertEqual(scroll.contentView.bounds.maxX, document.frame.maxX, accuracy: 1)
        scroll.contentView.scroll(to: .zero)
        scroll.reflectScrolledClipView(scroll.contentView)
        panel.update(image: image(width: 4000, height: 500), viewportLength: 600)
        XCTAssertEqual(scroll.contentView.bounds.minX, 0, accuracy: 1)
    }

    func testHorizontalCropAndEditorKeepOriginalCoordinatesAndReadableScale() throws {
        let bounds = CGRect(x: 20, y: 45, width: 2000, height: 400)
        let cropped = LongShotPreviewPanel.croppedBounds(bounds, direction: .right, fraction: 0.125...0.75)
        XCTAssertEqual(cropped, CGRect(x: 270, y: 45, width: 1250, height: 400))
        let bitmap = image(width: 2000, height: 400)
        let output = LongShotPreviewPanel.crop(bitmap, direction: .right, fraction: 0.125...0.75)
        XCTAssertEqual(output.width, 1250)
        XCTAssertEqual(output.height, 400)

        let viewport = CGSize(width: 600, height: 300)
        let layout = CanvasLayout(canvas: bounds.size, in: viewport, direction: .right)
        XCTAssertEqual(layout.fitted, CGSize(width: 1500, height: 300))
        XCTAssertEqual(layout.origin, .zero)
    }

    func testResultUnmodifiedEscapeClosesPreview() throws {
        try requireWindowServer()
        let panel = LongShotPreviewPanel()
        defer { panel.close() }
        var closed = 0
        panel.showResult(image(), actions: [], onClose: { closed += 1 })
        let window = try previewWindow()
        let content = try XCTUnwrap(window.contentView)
        let close = try XCTUnwrap(descendants(content).compactMap { $0 as? NSButton }.first { $0.title == "关闭" })
        XCTAssertEqual(close.keyEquivalentModifierMask, [])
        XCTAssertTrue(window.performKeyEquivalent(with: keyEvent(code: 53, characters: "\u{1b}", window: window)))
        XCTAssertEqual(closed, 1)
    }
}
