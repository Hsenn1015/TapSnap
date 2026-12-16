import AppKit
import Foundation
import TapSnapCore
import TapSnapImageIO
import UniformTypeIdentifiers

/// TapSnap Drop Zone 临时暂存空间数据模型与本机存储。
///
/// 本地文件仅保存路径引用（不冗余拷贝大文件），截图与文本保存在应用缓存目录中；
/// 支持单拖/整叠拖出、多图合并长图、打包 ZIP 与一键复制全部。
final class DropZoneStore: ObservableObject {
    enum Payload: Equatable {
        case file(URL)
        case image(fileName: String, width: Int, height: Int)
        case text(String)
    }

    struct Item: Identifiable, Equatable {
        let id: UUID
        let title: String
        let subtitle: String
        let date: Date
        let payload: Payload

        var isImage: Bool {
            switch payload {
            case .image:
                return true
            case .file(let url):
                if let type = UTType(filenameExtension: url.pathExtension) {
                    return type.conforms(to: .image)
                }
                return false
            case .text:
                return false
            }
        }
    }

    private struct SavedItem: Codable {
        enum Kind: String, Codable { case file, image, text }
        let id: UUID
        let kind: Kind
        let title: String
        let subtitle: String
        let date: Date
        let path: String?
        let width: Int?
        let height: Int?
        let text: String?
    }

    private struct Manifest: Codable {
        var items: [SavedItem]
    }

    static let maxItems = 60

    @Published private(set) var items: [Item] = []

    let storageDirectory: URL
    private let cacheDirectory: URL
    private let dragExportDirectory: URL
    private var thumbnailCache: [UUID: NSImage] = [:]

    init(storageDirectory: URL = AppPaths.applicationSupport.appendingPathComponent("dropzone", isDirectory: true)) {
        self.storageDirectory = storageDirectory
        self.cacheDirectory = storageDirectory.appendingPathComponent("cache", isDirectory: true)
        self.dragExportDirectory = FileManager.default.temporaryDirectory.appendingPathComponent("TapSnap-DropZoneDrag", isDirectory: true)
        load()
    }

    // MARK: - 增删与管理

    @discardableResult
    func addFileURLs(_ urls: [URL]) -> Int {
        var added = 0
        for rawURL in urls {
            let url = rawURL.standardizedFileURL
            guard url.isFileURL, FileManager.default.fileExists(atPath: url.path) else { continue }
            if let existingIndex = items.firstIndex(where: {
                if case .file(let existing) = $0.payload { return existing.path == url.path }
                return false
            }) {
                let existing = items.remove(at: existingIndex)
                items.insert(existing, at: 0)
                continue
            }
            let sizeText = Self.fileSizeDescription(for: url)
            let isDir = (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) ?? false
            let sub = isDir ? "文件夹 · 路径引用" : "\(sizeText) · 路径引用"
            let item = Item(
                id: UUID(),
                title: url.lastPathComponent,
                subtitle: sub,
                date: Date(),
                payload: .file(url)
            )
            items.insert(item, at: 0)
            added += 1
        }
        trimAndPersist()
        return added
    }

    @discardableResult
    func addImage(_ image: CGImage, title: String? = nil) -> Item? {
        ensureDirectories()
        let id = UUID()
        let stamp = ImageCodec.timestampString()
        let fileName = "\(id.uuidString).png"
        let fileURL = cacheDirectory.appendingPathComponent(fileName)
        guard let data = try? ImageCodec.encode(image, as: .png) else { return nil }
        do {
            try data.write(to: fileURL, options: .atomic)
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fileURL.path)
        } catch {
            return nil
        }
        let displayTitle = title ?? "TapSnap_\(stamp).png"
        let item = Item(
            id: id,
            title: displayTitle,
            subtitle: "\(image.width) × \(image.height) · \(Self.formatBytes(data.count))",
            date: Date(),
            payload: .image(fileName: fileName, width: image.width, height: image.height)
        )
        items.insert(item, at: 0)
        trimAndPersist()
        return item
    }

    @discardableResult
    func addText(_ rawText: String) -> Item? {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let limited = String(trimmed.prefix(100_000))
        let firstLine = limited
            .split(whereSeparator: \.isNewline)
            .first
            .map { String($0).trimmingCharacters(in: .whitespaces) } ?? "文本片段"
        let displayTitle = firstLine.count > 28 ? String(firstLine.prefix(28)) + "…" : firstLine
        let item = Item(
            id: UUID(),
            title: displayTitle,
            subtitle: "纯文本 · \(limited.count) 字",
            date: Date(),
            payload: .text(limited)
        )
        items.insert(item, at: 0)
        trimAndPersist()
        return item
    }

    func remove(_ id: UUID) {
        guard let idx = items.firstIndex(where: { $0.id == id }) else { return }
        let removed = items.remove(at: idx)
        thumbnailCache.removeValue(forKey: id)
        cleanupCachedAsset(for: removed)
        persist()
    }

    func clear() {
        let old = items
        items.removeAll()
        thumbnailCache.removeAll()
        for item in old {
            cleanupCachedAsset(for: item)
        }
        persist()
    }

    // MARK: - 图像与缩略图读取

    func cgImage(for item: Item) -> CGImage? {
        switch item.payload {
        case .image(let fileName, _, _):
            let url = cacheDirectory.appendingPathComponent(fileName)
            guard let data = try? Data(contentsOf: url) else { return nil }
            return try? ImageCodec.decode(data)
        case .file(let url):
            guard item.isImage, let data = try? Data(contentsOf: url) else { return nil }
            return try? ImageCodec.decode(data)
        case .text:
            return nil
        }
    }

    func thumbnail(for item: Item, maxPixel: CGFloat = 200) -> NSImage {
        if let cached = thumbnailCache[item.id] { return cached }
        let rendered: NSImage
        switch item.payload {
        case .image(let fileName, _, _):
            let url = cacheDirectory.appendingPathComponent(fileName)
            rendered = Self.loadDownsampledImage(at: url, maxPixel: maxPixel)
                ?? NSWorkspace.shared.icon(for: .png)
        case .file(let url):
            if item.isImage, let img = Self.loadDownsampledImage(at: url, maxPixel: maxPixel) {
                rendered = img
            } else {
                rendered = NSWorkspace.shared.icon(forFile: url.path)
            }
        case .text:
            rendered = NSImage(systemSymbolName: "doc.text", accessibilityDescription: "文本")
                ?? NSWorkspace.shared.icon(for: .plainText)
        }
        thumbnailCache[item.id] = rendered
        return rendered
    }

    // MARK: - 拖出与快捷动作

    /// 为系统级拖放准备可安全交给目标应用的本地文件 URL 列表。
    func prepareDragURLs(for targetItems: [Item]) -> [URL] {
        try? FileManager.default.createDirectory(at: dragExportDirectory, withIntermediateDirectories: true)
        var urls: [URL] = []
        var usedNames: Set<String> = []

        func uniqueName(_ base: String) -> String {
            let clean = base.replacingOccurrences(of: "/", with: "_")
            if !usedNames.contains(clean) {
                usedNames.insert(clean)
                return clean
            }
            let ns = clean as NSString
            let stem = ns.deletingPathExtension
            let ext = ns.pathExtension
            var idx = 2
            while true {
                let candidate = ext.isEmpty ? "\(stem)_\(idx)" : "\(stem)_\(idx).\(ext)"
                if !usedNames.contains(candidate) {
                    usedNames.insert(candidate)
                    return candidate
                }
                idx += 1
            }
        }

        for item in targetItems {
            switch item.payload {
            case .file(let url):
                if FileManager.default.fileExists(atPath: url.path) {
                    urls.append(url)
                }
            case .image(let fileName, _, _):
                let source = cacheDirectory.appendingPathComponent(fileName)
                guard FileManager.default.fileExists(atPath: source.path) else { continue }
                let exportName = uniqueName(item.title.hasSuffix(".png") ? item.title : "\(item.title).png")
                let dest = dragExportDirectory.appendingPathComponent(exportName)
                try? FileManager.default.removeItem(at: dest)
                if (try? FileManager.default.copyItem(at: source, to: dest)) != nil {
                    urls.append(dest)
                }
            case .text(let text):
                let safeStem = ImageCodec.sanitizedFileNameComponent(item.title)
                let baseName = safeStem.isEmpty ? "TapSnap_Text.txt" : "\(safeStem).txt"
                let dest = dragExportDirectory.appendingPathComponent(uniqueName(baseName))
                if (try? Data(text.utf8).write(to: dest, options: .atomic)) != nil {
                    urls.append(dest)
                }
            }
        }
        return urls
    }

    /// 将暂存区里的多张图片垂直拼合为一张长图并加入暂存区。
    @discardableResult
    func stitchImages(from targetItems: [Item]? = nil) -> (item: Item, image: CGImage)? {
        let pool = (targetItems ?? items).compactMap { cgImage(for: $0) }
        guard pool.count >= 2 else { return nil }

        let targetWidth = pool.map(\.width).max() ?? 0
        guard targetWidth > 0 else { return nil }

        // 等比对齐宽度并计算总高度（保护极限内存，单张最长限制 24000px）
        var scaledHeights: [Int] = []
        var totalHeight = 0
        for img in pool {
            let ratio = CGFloat(targetWidth) / CGFloat(max(1, img.width))
            let h = max(1, Int((CGFloat(img.height) * ratio).rounded()))
            scaledHeights.append(h)
            totalHeight += h
        }
        guard totalHeight > 0, totalHeight <= 24_000 else { return nil }

        guard let ctx = CGContext(
            data: nil,
            width: targetWidth,
            height: totalHeight,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }

        ctx.interpolationQuality = .high
        // CGContext 原点在左下角，按列表顺序从上到下绘制
        var cursorY = totalHeight
        for (idx, img) in pool.enumerated() {
            let h = scaledHeights[idx]
            cursorY -= h
            ctx.draw(img, in: CGRect(x: 0, y: cursorY, width: targetWidth, height: h))
        }
        guard let stitched = ctx.makeImage() else { return nil }
        let title = "TapSnap_拼合长图_\(pool.count)张_\(ImageCodec.timestampString()).png"
        guard let item = addImage(stitched, title: title) else { return nil }
        return (item, stitched)
    }

    /// 将暂存区所有内容打包为一个本地 ZIP 文件并加入暂存区。
    @discardableResult
    func archiveAsZip(from targetItems: [Item]? = nil) -> Item? {
        let sourceItems = targetItems ?? items
        guard !sourceItems.isEmpty else { return nil }
        let urls = prepareDragURLs(for: sourceItems)
        guard !urls.isEmpty else { return nil }

        ensureDirectories()
        let staging = FileManager.default.temporaryDirectory
            .appendingPathComponent("TapSnap-ZipStage-\(UUID().uuidString)", isDirectory: true)
        let bundleFolder = staging.appendingPathComponent("TapSnap-素材包", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: staging) }

        do {
            try FileManager.default.createDirectory(at: bundleFolder, withIntermediateDirectories: true)
            var used: Set<String> = []
            for url in urls {
                var name = url.lastPathComponent
                var idx = 2
                while used.contains(name) {
                    let ns = url.lastPathComponent as NSString
                    let stem = ns.deletingPathExtension
                    let ext = ns.pathExtension
                    name = ext.isEmpty ? "\(stem)_\(idx)" : "\(stem)_\(idx).\(ext)"
                    idx += 1
                }
                used.insert(name)
                try FileManager.default.copyItem(at: url, to: bundleFolder.appendingPathComponent(name))
            }

            let zipName = "TapSnap_素材包_\(sourceItems.count)项_\(ImageCodec.timestampString()).zip"
            let zipURL = cacheDirectory.appendingPathComponent(zipName)
            try? FileManager.default.removeItem(at: zipURL)

            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
            process.arguments = ["-c", "-k", "--sequesterRsrc", "--keepParent", bundleFolder.path, zipURL.path]
            try process.run()
            process.waitUntilExit()
            guard process.terminationStatus == 0, FileManager.default.fileExists(atPath: zipURL.path) else {
                return nil
            }
            let sizeText = Self.fileSizeDescription(for: zipURL)
            let item = Item(
                id: UUID(),
                title: zipName,
                subtitle: "ZIP 压缩包 · \(sizeText)",
                date: Date(),
                payload: .file(zipURL)
            )
            items.insert(item, at: 0)
            trimAndPersist()
            return item
        } catch {
            return nil
        }
    }

    /// 复制暂存区全部内容到系统剪贴板（单项图片/文字直接写内容，多项写文件引用列表）。
    @discardableResult
    func copyAllToPasteboard(_ pasteboard: NSPasteboard = .general) -> Bool {
        guard !items.isEmpty else { return false }
        if items.count == 1, let only = items.first {
            switch only.payload {
            case .text(let text):
                pasteboard.clearContents()
                return pasteboard.setString(text, forType: .string)
            case .image:
                if let img = cgImage(for: only), let data = try? ImageCodec.encode(img, as: .png) {
                    pasteboard.clearContents()
                    return pasteboard.setData(data, forType: .png)
                }
            case .file:
                break
            }
        }
        let urls = prepareDragURLs(for: items)
        guard !urls.isEmpty else { return false }
        pasteboard.clearContents()
        return pasteboard.writeObjects(urls as [NSURL])
    }

    // MARK: - 持久化

    private func ensureDirectories() {
        let fm = FileManager.default
        try? fm.createDirectory(at: storageDirectory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try? fm.createDirectory(at: cacheDirectory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    }

    private func trimAndPersist() {
        while items.count > Self.maxItems {
            let victim = items.removeLast()
            thumbnailCache.removeValue(forKey: victim.id)
            cleanupCachedAsset(for: victim)
        }
        persist()
    }

    private func cleanupCachedAsset(for item: Item) {
        switch item.payload {
        case .image(let fileName, _, _):
            try? FileManager.default.removeItem(at: cacheDirectory.appendingPathComponent(fileName))
        case .file(let url):
            // 仅清理落在 TapSnap 自身缓存目录内的临时生成物（例如打包的 ZIP），绝不删除用户的原文件！
            if url.standardizedFileURL.path.hasPrefix(cacheDirectory.standardizedFileURL.path) {
                try? FileManager.default.removeItem(at: url)
            }
        case .text:
            break
        }
    }

    private func persist() {
        ensureDirectories()
        let saved: [SavedItem] = items.map { item in
            switch item.payload {
            case .file(let url):
                return SavedItem(id: item.id, kind: .file, title: item.title, subtitle: item.subtitle,
                                 date: item.date, path: url.path, width: nil, height: nil, text: nil)
            case .image(let fileName, let w, let h):
                return SavedItem(id: item.id, kind: .image, title: item.title, subtitle: item.subtitle,
                                 date: item.date, path: fileName, width: w, height: h, text: nil)
            case .text(let text):
                return SavedItem(id: item.id, kind: .text, title: item.title, subtitle: item.subtitle,
                                 date: item.date, path: nil, width: nil, height: nil, text: text)
            }
        }
        let url = storageDirectory.appendingPathComponent("manifest.json")
        if let data = try? JSONEncoder().encode(Manifest(items: saved)) {
            try? data.write(to: url, options: .atomic)
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        }
    }

    private func load() {
        let url = storageDirectory.appendingPathComponent("manifest.json")
        guard let data = try? Data(contentsOf: url),
              let manifest = try? JSONDecoder().decode(Manifest.self, from: data) else { return }
        let fm = FileManager.default
        items = manifest.items.prefix(Self.maxItems).compactMap { rec in
            switch rec.kind {
            case .file:
                guard let path = rec.path, fm.fileExists(atPath: path) else { return nil }
                return Item(id: rec.id, title: rec.title, subtitle: rec.subtitle, date: rec.date,
                            payload: .file(URL(fileURLWithPath: path)))
            case .image:
                guard let name = rec.path,
                      fm.fileExists(atPath: cacheDirectory.appendingPathComponent(name).path) else { return nil }
                return Item(id: rec.id, title: rec.title, subtitle: rec.subtitle, date: rec.date,
                            payload: .image(fileName: name, width: rec.width ?? 0, height: rec.height ?? 0))
            case .text:
                guard let text = rec.text, !text.isEmpty else { return nil }
                return Item(id: rec.id, title: rec.title, subtitle: rec.subtitle, date: rec.date,
                            payload: .text(text))
            }
        }
    }

    private static func loadDownsampledImage(at url: URL, maxPixel: CGFloat) -> NSImage? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        let opts: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixel,
            kCGImageSourceCreateThumbnailWithTransform: true
        ]
        guard let cg = CGImageSourceCreateThumbnailAtIndex(source, 0, opts as CFDictionary) else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
    }

    private static func fileSizeDescription(for url: URL) -> String {
        let bytes = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        return formatBytes(bytes)
    }

    private static func formatBytes(_ bytes: Int) -> String {
        if bytes < 1024 { return "\(max(0, bytes)) B" }
        let kb = Double(bytes) / 1024.0
        if kb < 1024 { return String(format: "%.0f KB", kb) }
        return String(format: "%.1f MB", kb / 1024.0)
    }
}
