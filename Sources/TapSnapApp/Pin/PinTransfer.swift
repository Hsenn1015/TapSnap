import AppKit
import Foundation
import TapSnapCore
import TapSnapImageIO

/// 剪贴板与贴图之间的搬运。
///
/// 复制时写入贴图元数据，重新粘贴到 TapSnap 后可还原为可编辑的贴图。
final class PinTransfer {
    private let environment: AppEnvironment

    init(environment: AppEnvironment) {
        self.environment = environment
    }

    /// 把剪贴板里的图片或纯文字贴到屏幕上（⌘⇧V 或菜单「贴图」）。
    @discardableResult
    func pinFromPasteboard(from pasteboard: NSPasteboard = .general) -> PinItem? {
        if let (image, meta) = imagePayload(from: pasteboard) {
            let item = environment.pinGroups.show(image, from: meta?.sourceTopLeft, scale: meta?.scale ?? 1)
            environment.toast.success("已贴图")
            return item
        }

        if let text = textPayload(from: pasteboard) {
            let mouse = NSEvent.mouseLocation
            let screenScale = NSScreen.screens.first { $0.frame.contains(mouse) }?.backingScaleFactor
                ?? NSScreen.main?.backingScaleFactor ?? 2
            guard let rendered = PinTextRenderer.render(text, isDark: environment.theme.isDark, scale: screenScale) else {
                environment.toast.error("无法生成文字贴图")
                return nil
            }
            let item = environment.pinGroups.show(rendered.image, from: nil, scale: rendered.scale, sourceText: text)
            environment.toast.success("已贴出文字")
            return item
        }

        environment.toast.warning("剪贴板里没有图片或文字")
        return nil
    }

    @discardableResult
    func copy(_ image: CGImage, scale: CGFloat = 1, sourceTopLeft: CGPoint? = nil,
              kind: ClipMetaData.Kind = .screenshot, to pasteboard: NSPasteboard = .general,
              successMessage: String = "已复制到剪贴板") -> Bool {
        guard writeToPasteboard(image, scale: scale, sourceTopLeft: sourceTopLeft, kind: kind, to: pasteboard, notifyError: true) else {
            return false
        }
        environment.toast.success(successMessage)
        return true
    }

    /// 编辑器直接使用原图。PNG 编码不占用主线程，也不能覆盖稍后复制的标注或其他内容。
    @discardableResult
    func copyForEditing(_ document: EditDocument, to pasteboard: NSPasteboard = .general) -> Task<Bool, Never> {
        let count = pasteboard.changeCount
        let image = document.baseImage
        let meta = ClipMetaData(kind: .screenshot, pixelWidth: image.width, pixelHeight: image.height,
                                scale: document.scale, sourceTopLeft: document.sourceTopLeft)
        let encoding = Task.detached(priority: .userInitiated) {
            try? ImageCodec.encode(image, as: .png)
        }
        return Task { @MainActor [environment] in
            // 新截图或隐私复核会替换或清除最近文档，旧任务不能再写入原图。
            guard let png = await encoding.value, environment.recentScreenshot === document,
                  let item = Self.pasteboardItem(png: png, metadata: meta),
                  pasteboard.changeCount == count else { return false }
            pasteboard.clearContents()
            return pasteboard.writeObjects([item])
        }
    }

    /// 静默写入剪贴板，不弹多余提示。
    @discardableResult
    func copySilently(_ image: CGImage, scale: CGFloat = 1, sourceTopLeft: CGPoint? = nil,
                      kind: ClipMetaData.Kind = .screenshot, to pasteboard: NSPasteboard = .general) -> Bool {
        writeToPasteboard(image, scale: scale, sourceTopLeft: sourceTopLeft, kind: kind, to: pasteboard, notifyError: false)
    }

    private func writeToPasteboard(_ image: CGImage, scale: CGFloat, sourceTopLeft: CGPoint?,
                                   kind: ClipMetaData.Kind, to pasteboard: NSPasteboard, notifyError: Bool) -> Bool {
        let meta = ClipMetaData(kind: kind, pixelWidth: image.width, pixelHeight: image.height,
                                scale: scale, sourceTopLeft: sourceTopLeft)
        guard let item = Self.pasteboardItem(for: image, metadata: meta) else {
            if notifyError { environment.toast.error("无法生成剪贴板图片") }
            return false
        }
        pasteboard.clearContents()
        guard pasteboard.writeObjects([item]) else {
            if notifyError { environment.toast.error("无法写入剪贴板，请重试") }
            return false
        }
        return true
    }

    static func pasteboardItem(for image: CGImage, metadata: ClipMetaData) -> NSPasteboardItem? {
        let bitmap = NSBitmapImageRep(cgImage: image)
        guard let png = bitmap.representation(using: .png, properties: [:]) else { return nil }
        return pasteboardItem(png: png, metadata: metadata)
    }

    private static func pasteboardItem(png: Data, metadata: ClipMetaData) -> NSPasteboardItem? {
        let item = NSPasteboardItem()
        guard item.setData(png, forType: .png) else { return nil }
        if let data = try? JSONEncoder().encode(metadata) {
            let type = NSPasteboard.PasteboardType(ClipMetaData.pasteboardType)
            item.setString(String(decoding: data, as: UTF8.self), forType: type)
        }
        return item
    }

    func copy(_ text: String, to pasteboard: NSPasteboard = .general) {
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    func textPayload(from pasteboard: NSPasteboard) -> String? {
        guard let text = pasteboard.string(forType: .string),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return nil }
        return text
    }

    func imagePayload(from pasteboard: NSPasteboard) -> (image: CGImage, metadata: ClipMetaData?)? {
        if let payload = Self.bitmapPayload(from: pasteboard.pasteboardItems ?? []) { return payload }
        if let urls = pasteboard.readObjects(forClasses: [NSURL.self]) as? [URL],
           let url = urls.first, url.isFileURL, let data = try? Data(contentsOf: url),
           let image = try? ImageCodec.decode(data) {
            return (image, nil)
        }
        return nil
    }

    static func bitmapPayload(from items: [NSPasteboardItem]) -> (image: CGImage, metadata: ClipMetaData?)? {
        for type in [NSPasteboard.PasteboardType.png, .tiff] {
            for item in items where item.types.contains(type) {
                if let data = item.data(forType: type), let image = try? ImageCodec.decode(data) {
                    return (image, metadata(for: image, from: item))
                }
            }
        }
        return nil
    }

    private static func metadata(for image: CGImage, from item: NSPasteboardItem) -> ClipMetaData? {
        // 用户可缩放至 8 倍；超长贴图在显示器断开后适应屏幕时可能进一步缩小。
        let maximumScale = Double(max(8, max(image.width, image.height)))
        guard let text = item.string(forType: NSPasteboard.PasteboardType(ClipMetaData.pasteboardType)),
              let meta = try? JSONDecoder().decode(ClipMetaData.self, from: Data(text.utf8)),
              meta.pixelWidth == image.width, meta.pixelHeight == image.height,
              (0.1...maximumScale).contains(meta.scale)
        else { return nil }
        return meta
    }
}
