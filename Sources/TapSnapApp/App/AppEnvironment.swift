import AppKit
import Combine
import Foundation
import TapSnapActionsBar
import TapSnapConfig
import TapSnapCore
import TapSnapImageIO
import TapSnapOCR
import TapSnapPalette
import TapSnapScreen
import TapSnapStitching
import TapSnapSystem
import TapSnapTheme
import TapSnapToast
import SwiftUI
import UniformTypeIdentifiers

/// 依赖容器。
///
/// 集中创建应用依赖并传给各控制器，便于测试时替换。
///
/// 常驻控制器（截图、长截图、录制、识别）也挂在环境上：它们的生命周期要跨过
/// 一次菜单点击，交给调用方临时创建会被立刻释放。
final class AppEnvironment {
    let config: ConfigStore
    let palette: ColorPaletteStore
    let toast: ToastCenter
    let capture: ScreenCaptureService
    let ocr: OCRService
    let stitcher: FrameStitcher
    let pinGroups: PinGroupManager
    private let selectScreenshotFile: ((ImageFormat, URL) -> URL?)?

    @MainActor lazy var toastPresenter = ToastPresenter(center: toast, theme: { [weak self] in self?.theme ?? .dark })
    lazy var captureCoordinator = CaptureCoordinator(environment: self)
    @MainActor lazy var screenPermission = ScreenPermissionController(environment: self)
    lazy var longShot = LongShotSession(environment: self)
    lazy var record = RecordController(environment: self)
    lazy var ocrCoordinator = OCRCoordinator(environment: self)
    lazy var screenshotPresets = ScreenshotPresetsPanel(environment: self)
    lazy var desktopBar = DesktopBarController(config: config)
    lazy var tutorial = TutorialWindowController(theme: { [unowned self] in self.theme }, config: config)
    @MainActor lazy var translationPanel = TranslationPanel()
    @MainActor lazy var quickTranslatePanel = QuickTranslatePanel()
    lazy var formulaPanel = FormulaPanel(theme: { [weak self] in self?.theme ?? .dark })
    lazy var tableRecognizer = TableRecognizer(environment: self)
    lazy var pinTransfer = PinTransfer(environment: self)
    lazy var shortcutCenter = ShortcutCenter(environment: self)

    let clipboardHistory: ClipboardHistory
    let dropZoneStore = DropZoneStore()
    private var hasClipboardPanel = false
    private var hasDropGalleryPanel = false
    private var hasDropZonePanel = false
    private var clipboardPanelLoaded: Bool { hasClipboardPanel }
    private var dropGalleryPanelLoaded: Bool { hasDropGalleryPanel }
    private var dropZonePanelLoaded: Bool { hasDropZonePanel }

    lazy var clipboardPanel: ClipboardHistoryPanel = {
        hasClipboardPanel = true
        return ClipboardHistoryPanel(
        history: clipboardHistory,
        config: config,
        theme: { [unowned self] in self.theme },
        editImage: { [unowned self] image in self.openEditor(image: image, scale: 1) },
        pinImage: { [unowned self] image in
            self.pinGroups.show(image, from: nil, scale: 1)
            self.toast.success("已贴图")
        },
        pinText: { [unowned self] text in
            let mouse = NSEvent.mouseLocation
            let screenScale = NSScreen.screens.first { $0.frame.contains(mouse) }?.backingScaleFactor
                ?? NSScreen.main?.backingScaleFactor ?? 2
            guard let rendered = PinTextRenderer.render(text, isDark: self.theme.isDark, scale: screenScale) else {
                self.toast.error("无法生成文字贴图")
                return
            }
            self.pinGroups.show(rendered.image, from: nil, scale: rendered.scale, sourceText: text)
            self.toast.success("已贴出文字")
        },
        recognizeImage: { [unowned self] image in
            self.ocrCoordinator.recognizeSilently(image)
        },
        openGallery: { [unowned self] in
            self.dropGalleryPanel.show()
        },
        notify: { [unowned self] message in
            self.toast.success(message)
        }
    )
    }()
    lazy var dropGalleryPanel: DropGalleryPanel = {
        hasDropGalleryPanel = true
        return DropGalleryPanel(
        history: clipboardHistory,
        config: config,
        theme: { [unowned self] in self.theme },
        editImage: { [unowned self] image in self.openEditor(image: image, scale: 1) },
        pinImageAt: { [unowned self] image, point in
            if let point {
                let scale = NSScreen.screens.first { $0.frame.contains(point) }?.backingScaleFactor
                    ?? NSScreen.main?.backingScaleFactor ?? 1
                let size = CGSize(width: CGFloat(image.width) / max(1, scale), height: CGFloat(image.height) / max(1, scale))
                let origin = CGPoint(x: point.x - size.width / 2, y: point.y - size.height / 2)
                self.pinGroups.show(image, at: origin, scale: max(1, scale), focusNewPin: false)
            } else {
                self.pinGroups.show(image, from: nil, scale: 1)
            }
        },
        recognizeImage: { [unowned self] image in
            self.ocrCoordinator.recognizeSilently(image)
        },
        addToDropZone: { [unowned self] image in
            if self.dropZoneStore.addImage(image) != nil {
                self.toast.success("已移入暂存空间")
                self.dropZonePanel.show()
            }
        },
        openHistory: { [unowned self] in
            self.clipboardPanel.show()
        },
        startCapture: { [unowned self] in
            self.captureCoordinator.start(.edit)
        },
        notify: { [unowned self] message in
            self.toast.success(message)
        }
    )
    }()
    lazy var dropZonePanel: DropZonePanel = {
        hasDropZonePanel = true
        return DropZonePanel(
            store: dropZoneStore,
            config: config,
            theme: { [unowned self] in self.theme },
            pinImageAt: { [unowned self] image, point in
                if let point {
                    let scale = NSScreen.screens.first { $0.frame.contains(point) }?.backingScaleFactor
                        ?? NSScreen.main?.backingScaleFactor ?? 1
                    let size = CGSize(width: CGFloat(image.width) / max(1, scale), height: CGFloat(image.height) / max(1, scale))
                    let origin = CGPoint(x: point.x - size.width / 2, y: point.y - size.height / 2)
                    self.pinGroups.show(image, at: origin, scale: max(1, scale))
                } else {
                    self.pinGroups.show(image, from: nil, scale: 1)
                }
            },
            copyImageSilently: { [unowned self] image in
                self.pinTransfer.copySilently(image, scale: 1, kind: .screenshot)
            },
            notify: { [unowned self] message in
                self.toast.success(message)
            }
        )
    }()
    lazy var pinGroupsPanel = PinGroupsPanel(
        groups: pinGroups,
        theme: { [unowned self] in self.theme }
    )
    lazy var ocrResultPanel = OCRResultPanel(theme: { [unowned self] in self.theme })

    /// 当前打开的编辑窗口（关掉后置 nil）。
    private var editor: EditController?
    private(set) var recentScreenshot: EditDocument?
    private var recentSourceID: UUID?
    private var settingsWindow: NSWindow?
    private var settingsAppearanceObservation: AnyCancellable?
    private var captureProtectionObservation: AnyCancellable?
    private var clipboardCapacityObservation: AnyCancellable?
    @MainActor lazy var accessibilityPermission = AccessibilityPermissionGuideController(
        theme: { [unowned self] in self.theme },
        onAuthorized: { [weak self] in self?.shortcutCenter.retryFailedRegistrations() }
    )

    @MainActor
    var isUpdateInteractionBusy: Bool {
        editor != nil || captureCoordinator.isCaptureActive || record.isRecordingOrEditing || longShot.hasActiveSession
    }

    init(config: ConfigStore = .shared, pinGroups: PinGroupManager? = nil,
         selectScreenshotFile: ((ImageFormat, URL) -> URL?)? = nil) {
        self.config = config
        self.clipboardHistory = ClipboardHistory(maxItems: config.settings.clipboard.maxItems)
        self.selectScreenshotFile = selectScreenshotFile
        self.palette = ColorPaletteStore()
        self.toast = ToastCenter.shared
        self.capture = ScreenCaptureService()
        self.ocr = OCRService()
        self.stitcher = FrameStitcher()
        self.pinGroups = pinGroups ?? PinGroupManager(config: config)
        self.pinGroups.recognizeImageText = { [weak self] image in self?.ocrCoordinator.recognizeSilently(image) }
        self.pinGroups.editPin = { [weak self] item in self?.reeditPin(item) }
        self.pinGroups.addToDropZone = { [weak self] item in
            guard let self else { return }
            if let text = item.sourceText {
                if self.dropZoneStore.addText(text) != nil {
                    self.toast.success("已移入暂存空间")
                    self.dropZonePanel.show()
                }
            } else if self.dropZoneStore.addImage(item.image) != nil {
                self.toast.success("已移入暂存空间")
                self.dropZonePanel.show()
            }
        }
        self.clipboardCapacityObservation = config.$settings
            .map(\.clipboard.maxItems)
            .removeDuplicates()
            .sink { [weak self] maxItems in
                self?.clipboardHistory.setMaxItems(maxItems)
            }
        self.captureProtectionObservation = config.$settings
            .map(\.capture.allowSelfCapture)
            .removeDuplicates()
            .sink { [weak self] allowed in
                if Thread.isMainThread {
                    MainActor.assumeIsolated {
                        self?.applyCaptureProtection(allowed)
                    }
                } else {
                    Task { @MainActor [weak self] in
                        self?.applyCaptureProtection(allowed)
                    }
                }
            }
    }

    @MainActor
    private func applyCaptureProtection(_ allowed: Bool) {
        ScreenCaptureProtection.setAllowsWindowCapture(allowed)
        toastPresenter.allowsScreenCapture = allowed
        if allowed {
            pinGroups.rebuildPanelsForCaptureProtection()
            desktopBar.refreshCaptureProtection()
            ToolBallController.shared.refreshCaptureProtection()
            if clipboardPanelLoaded { clipboardPanel.refreshCaptureProtection() }
            if dropGalleryPanelLoaded { dropGalleryPanel.refreshCaptureProtection() }
            if dropZonePanelLoaded { dropZonePanel.refreshCaptureProtection() }
        }
    }

    var theme: Theme {
        config.settings.appearance.useDarkTheme ? .dark : .light
    }

    func openSettings(section: SettingsSection? = nil) {
        let window: NSWindow
        if let settingsWindow {
            window = settingsWindow
            if let section {
                window.contentViewController = NSHostingController(rootView: SettingsView(environment: self, section: section))
            }
        } else {
            let hosting = NSHostingController(rootView: SettingsView(environment: self, section: section))
            window = NSWindow(contentViewController: hosting)
            window.title = "\(AppInfo.displayName) 设置"
            window.titleVisibility = .hidden
            window.titlebarAppearsTransparent = true
            window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
            window.minSize = NSSize(width: 680, height: 480)
            window.maxSize = NSSize(width: 960, height: 1400)
            window.isReleasedWhenClosed = false
            settingsAppearanceObservation = config.$settings
                .map(\.appearance.useDarkTheme)
                .removeDuplicates()
                .sink { [weak window] isDark in
                    window?.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
                }
            hosting.view.layoutSubtreeIfNeeded()
            let frameName = NSWindow.FrameAutosaveName("TapSnap.SettingsWindow.v2")
            if !window.setFrameUsingName(frameName) {
                let mouse = NSEvent.mouseLocation
                if let screen = NSScreen.screens.first(where: { $0.frame.contains(mouse) }) ?? NSScreen.main {
                    let visible = screen.visibleFrame
                    let size = NSSize(width: 760, height: 580)
                    window.setFrame(
                        NSRect(
                            x: visible.midX - size.width / 2,
                            y: visible.midY - size.height / 2,
                            width: size.width,
                            height: size.height
                        ),
                        display: false
                    )
                }
            }
            window.setFrameAutosaveName(frameName)
            settingsWindow = window
        }
        // The long-shot preview is a floating panel.
        window.level = section == .privacy && NSApp.keyWindow?.level == .floating ? .floating : .normal
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    /// 按设置里的标注默认值及上次使用样式生成样式。
    var defaultEditStyle: EditItemStyle {
        let annotate = config.settings.annotate
        if let saved = annotate.lastEditorStyle {
            var style = EditItemStyle(
                color: saved.color,
                lineWidth: max(1, min(20, saved.lineWidth)),
                fontSize: max(8, min(96, saved.fontSize)),
                opacity: max(0.1, min(1.0, saved.opacity))
            )
            style.strokeStyle = saved.strokeStyle == "handDrawn" ? .handDrawn : .standard
            switch saved.strokePattern {
            case "dashed": style.strokePattern = .dashed
            case "dotted": style.strokePattern = .dotted
            default: style.strokePattern = .solid
            }
            switch saved.shapeFill {
            case "fill": style.shapeFill = .fill
            case "fillAndOutline": style.shapeFill = .fillAndOutline
            default: style.shapeFill = .outline
            }
            style.fillColor = saved.fillColor
            style.cornerRadius = max(0, min(40, saved.cornerRadius))
            var format = TextItem.Format()
            format.fontFamily = saved.textFontFamily
            format.isBold = saved.textBold
            format.isItalic = saved.textItalic
            format.isUnderlined = saved.textUnderlined
            format.isStruckThrough = saved.textStruckThrough
            switch saved.textAlignment {
            case "center": format.alignment = .center
            case "right": format.alignment = .right
            default: format.alignment = .left
            }
            style.textFormat = format
            style.textBackgroundColor = saved.textBackgroundColor
            return style
        }
        return EditItemStyle(
            color: RGBAColor(hex: annotate.defaultColorHex) ?? RGBAColor(rgb: 0xFF3B30),
            lineWidth: annotate.defaultLineWidth,
            fontSize: annotate.defaultFontSize
        )
    }

    func openEditor(image: CGImage, scale: CGFloat, captureRect: CGRect? = nil, captureScreen: ScreenDescriptor? = nil,
                    outputOptions: ScreenshotOutputOptions? = nil, forcePrivacy: Bool = false, reviewedAction: ActionKind? = nil,
                    initialAction: ActionKind? = nil, editingPinID: UUID? = nil, pinFrame: CGRect? = nil,
                    inPlace: Bool = false, restoring document: EditDocument? = nil) {
        let requiresPrivacyReview = forcePrivacy || config.settings.privacy.enabled || reviewedAction == .copy || reviewedAction == .save
            || reviewedAction == .confirm || reviewedAction == .print || reviewedAction == .qrCode
        let controller = EditController(
            environment: self,
            image: image,
            scale: scale,
            style: defaultEditStyle,
            captureRect: captureRect,
            captureScreen: captureScreen,
            outputOptions: outputOptions,
            scanPrivacyOnOpen: forcePrivacy || config.settings.privacy.enabled,
            requiresPrivacyReview: requiresPrivacyReview,
            reviewedAction: reviewedAction, editingPinID: editingPinID, pinFrame: pinFrame, inPlace: inPlace,
            restoring: document
        )
        presentEditor(controller, initialAction: initialAction)
    }

    /// 右键贴图「重新编辑…」：在贴图原位直接浮出无边框标注画布与悬浮工具栏，确认后原地更新贴图并后台复制。
    func reeditPin(_ item: PinItem) {
        let desktopTop = NSScreen.screens.first?.frame.maxY ?? CGDisplayBounds(CGMainDisplayID()).height
        let sourceTopLeft = CGPoint(x: item.frame.minX, y: desktopTop - item.frame.maxY)
        let document = EditDocument(baseImage: item.image, scale: item.scale, capturedAt: item.createdAt,
                                    sourceTopLeft: sourceTopLeft)
        openEditor(image: item.image, scale: item.scale, editingPinID: item.id, pinFrame: item.frame,
                   inPlace: true, restoring: document)
    }

    func rememberCapture(_ document: EditDocument, privateCapture: Bool) {
        recentSourceID = document.id
        recentScreenshot = privateCapture ? nil : document
    }

    func protectOriginal(_ document: EditDocument) {
        if recentSourceID == document.id { recentScreenshot = nil }
    }

    func rememberReviewedImage(_ image: CGImage, from document: EditDocument) {
        guard recentSourceID == document.id, recentScreenshot !== document else { return }
        recentScreenshot = EditDocument(baseImage: image, scale: document.scale, capturedAt: document.capturedAt,
                                        sourceTopLeft: document.outputTopLeft)
    }

    func editRecentScreenshot() {
        guard let document = recentScreenshot else { toast.info("还没有可编辑的最近截图"); return }
        if editor?.document === document { editor?.bringForward(); return }
        recentSourceID = document.id
        openEditor(image: document.baseImage, scale: document.scale, restoring: document)
    }

    func editImageFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.image]
        NSApp.activate(ignoringOtherApps: true)
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do { openEditor(image: try ImageCodec.decode(Data(contentsOf: url)), scale: 1) }
        catch { toast.error("无法打开图片：\(error.localizedDescription)") }
    }

    func editClipboardImage() {
        guard let (image, meta) = pinTransfer.imagePayload(from: .general) else { toast.info("剪贴板里没有图片"); return }
        let document = EditDocument(baseImage: image, scale: meta?.scale ?? 1, capturedAt: meta?.createdAt ?? Date(),
                                    sourceTopLeft: meta?.sourceTopLeft)
        openEditor(image: image, scale: document.scale, restoring: document)
    }

    func presentEditor(_ controller: EditController, initialAction: ActionKind? = nil) {
        editor?.close()
        editor = controller
        controller.onClose = { [weak self] in self?.editor = nil }
        if let initialAction, initialAction.isAnnotationTool { controller.perform(initialAction) }
        controller.present()
        if let initialAction, !initialAction.isAnnotationTool { controller.perform(initialAction) }
    }

    func chooseScreenshotDestination(format: ImageFormat, suggestedFileName: String? = nil) -> URL? {
        let directory = URL(fileURLWithPath: config.settings.capture.saveDirectory, isDirectory: true)
        if let selectScreenshotFile {
            return selectScreenshotFile(format, directory)
        }
        return Self.showSavePanel(format: format, directory: directory, suggestedFileName: suggestedFileName)
    }

    private static func showSavePanel(format: ImageFormat, directory: URL, suggestedFileName: String? = nil) -> URL? {
        let panel = NSSavePanel()
        panel.directoryURL = directory
        panel.allowedContentTypes = [UTType(format.uti) ?? .image]
        panel.nameFieldStringValue = "\(suggestedFileName ?? ImageCodec.defaultFileName()).\(format.fileExtension)"
        NSApp.activate(ignoringOtherApps: true)
        return panel.runModal() == .OK ? panel.url : nil
    }

    /// 按截图命名设置生成不含扩展名的文件名。
    func resolvedScreenshotFileName(
        in directory: URL,
        format: ImageFormat,
        sourceAppName: String? = nil,
        now: Date = Date()
    ) -> String {
        let capture = config.settings.capture
        switch capture.fileNamingMode {
        case .defaultTimestamp:
            return ImageCodec.defaultFileName(now: now)
        case .timestampOnly:
            return ImageCodec.timestampString(now: now)
        case .customPrefixSequence:
            return ImageCodec.nextSequentialFileName(prefix: capture.fileNamePrefix, in: directory, format: format)
        case .sourceAppTimestamp:
            let app = sourceAppName.map { ImageCodec.sanitizedFileNameComponent($0) } ?? ""
            let stamp = ImageCodec.timestampString(now: now)
            return app.isEmpty ? stamp : "\(app)_\(stamp)"
        }
    }

    @discardableResult
    func saveScreenshot(_ image: CGImage, formatOverride: String? = nil, chooseLocation: Bool = false,
                        sourceAppName: String? = nil) -> Bool {
        saveScreenshotImage(image, formatOverride: formatOverride, chooseLocation: chooseLocation,
                            sourceAppName: sourceAppName, notify: true) != nil
    }

    @discardableResult
    func saveScreenshotImage(_ image: CGImage, formatOverride: String? = nil, chooseLocation: Bool = false,
                             sourceAppName: String? = nil, notify: Bool = true) -> URL? {
        let settings = config.settings.capture
        let format = ImageFormat(fileExtension: formatOverride ?? settings.saveFormat) ?? .png
        let directory = URL(fileURLWithPath: settings.saveDirectory, isDirectory: true)
        let fileName = resolvedScreenshotFileName(in: directory, format: format, sourceAppName: sourceAppName)
        do {
            let url: URL
            if chooseLocation {
                guard let destination = chooseScreenshotDestination(format: format, suggestedFileName: fileName) else { return nil }
                url = destination
                try ImageCodec.encode(image, as: format, quality: settings.jpegQuality).write(to: url, options: .atomic)
            } else {
                url = try ImageCodec.write(image, to: directory, fileName: fileName, format: format, quality: settings.jpegQuality)
            }
            if notify { toast.success("已保存到 \(url.lastPathComponent)") }
            return url
        } catch {
            toast.error("保存失败：\(error)")
            return nil
        }
    }

    /// 按截图输出设置执行自动保存与/或复制，并给出合并后的轻提示。
    @discardableResult
    func completeScreenshotOutputs(
        _ image: CGImage,
        scale: CGFloat = 1,
        sourceTopLeft: CGPoint? = nil,
        sourceAppName: String? = nil,
        kind: ClipMetaData.Kind = .screenshot,
        formatOverride: String? = nil,
        autoSaveOverride: Bool? = nil,
        to pasteboard: NSPasteboard = .general
    ) -> Bool {
        let settings = config.settings.capture
        let autoCopy = settings.autoCopyToClipboard
        let autoSave = autoSaveOverride ?? settings.autoSaveToFile
        var savedURL: URL?
        if autoSave {
            guard let url = saveScreenshotImage(image, formatOverride: formatOverride, chooseLocation: false,
                                                sourceAppName: sourceAppName, notify: !autoCopy) else {
                return false
            }
            savedURL = url
        }
        if autoCopy {
            let message = savedURL.map { "已保存并复制 \($0.lastPathComponent)" } ?? "已复制到剪贴板"
            return pinTransfer.copy(image, scale: scale, sourceTopLeft: sourceTopLeft, kind: kind,
                                    to: pasteboard, successMessage: message)
        }
        return true
    }

    @MainActor
    func guideScreenCapturePermission(for error: Error, resuming capture: PendingScreenCapture) -> Bool {
        guard CaptureError.isPermissionDenied(error) else { return false }
        screenPermission.request(for: capture)
        return true
    }

    @MainActor
    func reportCheckedPermissions() {
        if Permissions.status(of: .accessibility) == .authorized {
            shortcutCenter.retryFailedRegistrations()
            toast.success("屏幕录制和辅助功能均已授权")
        } else {
            accessibilityPermission.show(for: "快捷键优先响应和自动滚动", screenCaptureAvailable: true)
        }
    }

    func showAccessibilityGuide(for operation: String) {
        Task { @MainActor in accessibilityPermission.show(for: operation) }
    }
}
