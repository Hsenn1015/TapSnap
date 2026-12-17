import AppKit
import Foundation
import TapSnapCore
import TapSnapImageIO

/// 本机剪贴板历史，支持自定义最大保留条数（20 ~ 1000，默认 50 条）；清空同时删除落盘内容。
final class ClipboardHistory: ObservableObject {
    struct Entry: Identifiable {
        enum Content {
            case text(String)
            case image(CGImage)
        }
        let id: UUID
        let date: Date
        let content: Content
        var isPinned: Bool

        init(id: UUID = UUID(), date: Date, content: Content, isPinned: Bool = false) {
            self.id = id
            self.date = date
            self.content = content
            self.isPinned = isPinned
        }

        var isImage: Bool {
            if case .image = content { return true }
            return false
        }

        var textValue: String? {
            if case .text(let text) = content { return text }
            return nil
        }

        var imageValue: CGImage? {
            if case .image(let image) = content { return image }
            return nil
        }

        func matches(query: String) -> Bool {
            let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return true }
            switch content {
            case .text(let text):
                return text.localizedCaseInsensitiveContains(trimmed)
            case .image(let image):
                let descriptor = "图片 image png \(image.width)x\(image.height) \(image.width)×\(image.height)"
                return descriptor.localizedCaseInsensitiveContains(trimmed)
            }
        }
    }

    enum Filter: String, CaseIterable {
        case all = "全部", images = "图片", text = "文字"

        func includes(_ entry: Entry) -> Bool {
            switch (self, entry.content) {
            case (.all, _), (.images, .image), (.text, .text): return true
            default: return false
            }
        }
    }

    private struct SavedEntry: Codable {
        let id: UUID
        let date: Date
        let text: String?
        let isPinned: Bool?
    }
    private struct Manifest: Codable { var entries: [SavedEntry] }

    static let capacity = 50
    static let minimumCapacity = 20
    static let maximumCapacity = 1000
    static let maximumTextLength = 20_000
    static let maximumContentBytes = 128 * 1_024 * 1_024
    static let expandedContentBytesCap = 512 * 1_024 * 1_024
    @Published private(set) var entries: [Entry] = []
    @Published private(set) var maxItems: Int
    private let archive: LocalImageArchive<Manifest>
    private let pasteboard: NSPasteboard
    private let explicitByteLimit: Int?
    private var timer: Timer?
    private var lastChangeCount: Int

    private var effectiveByteLimit: Int {
        if let explicitByteLimit { return explicitByteLimit }
        // 调大最大条数时同步放宽字节预算上限，防止大条数被默认 128 MB 提前淘汰。
        let scaled = max(Self.maximumContentBytes, maxItems * 2 * 1_024 * 1_024)
        return min(Self.expandedContentBytesCap, scaled)
    }

    init(storageDirectory: URL = AppPaths.applicationSupport.appendingPathComponent("clipboard-history", isDirectory: true),
         pasteboard: NSPasteboard = .general,
         maxItems: Int = ClipboardHistory.capacity,
         byteLimit: Int? = nil) {
        archive = LocalImageArchive(directory: storageDirectory)
        self.pasteboard = pasteboard
        self.maxItems = min(Self.maximumCapacity, max(Self.minimumCapacity, maxItems))
        self.explicitByteLimit = byteLimit
        lastChangeCount = pasteboard.changeCount
        if let manifest = archive.load() {
            entries = manifest.entries.prefix(self.maxItems).compactMap { stored in
                let pinned = stored.isPinned ?? false
                if let text = stored.text {
                    return Entry(id: stored.id, date: stored.date, content: .text(String(text.prefix(Self.maximumTextLength))), isPinned: pinned)
                }
                guard let image = archive.image(stored.id) else { return nil }
                return Entry(id: stored.id, date: stored.date, content: .image(image), isPinned: pinned)
            }
            enforceLimit()
        }
    }

    /// 动态调整最大历史条数，缩小上限时立即按淘汰策略裁剪并落盘。
    func setMaxItems(_ newValue: Int) {
        let clamped = min(Self.maximumCapacity, max(Self.minimumCapacity, newValue))
        guard clamped != maxItems else { return }
        maxItems = clamped
        let before = entries.count
        enforceLimit()
        if entries.count != before {
            persist()
        }
    }

    var recentImageEntries: [Entry] {
        let images = entries.filter(\.isImage)
        return images.filter(\.isPinned) + images.filter { !$0.isPinned }
    }

    func filteredEntries(filter: Filter, pinnedOnly: Bool = false, query: String = "") -> [Entry] {
        let matched = entries.filter { entry in
            filter.includes(entry)
                && (!pinnedOnly || entry.isPinned)
                && entry.matches(query: query)
        }
        let pinned = matched.filter(\.isPinned)
        let regular = matched.filter { !$0.isPinned }
        return pinned + regular
    }

    func togglePin(_ id: UUID) {
        guard let index = entries.firstIndex(where: { $0.id == id }) else { return }
        entries[index].isPinned.toggle()
        persist()
    }

    func remove(_ id: UUID) {
        guard let index = entries.firstIndex(where: { $0.id == id }) else { return }
        entries.remove(at: index)
        persist()
    }

    func start() {
        guard timer == nil else { return }
        lastChangeCount = pasteboard.changeCount
        let timer = Timer(timeInterval: 0.6, repeats: true) { [weak self] _ in self?.poll() }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        archive.flush()
    }

    /// 清空历史记录。默认保留所有已钉住的条目，返回实际删除的条数。
    @discardableResult
    func clear(keepingPinned: Bool = true) -> Int {
        let before = entries.count
        if keepingPinned {
            entries.removeAll { !$0.isPinned }
        } else {
            entries.removeAll()
        }
        let removed = before - entries.count
        if removed > 0 || !keepingPinned {
            persist()
            archive.flush()
        }
        return removed
    }

    /// 仅清空未钉住的图片记录，保留所有已钉住图片及文字记录（供侧边画廊「清空其他」使用）。
    @discardableResult
    func clearUnpinnedImages() -> Int {
        let before = entries.count
        entries.removeAll { $0.isImage && !$0.isPinned }
        let removed = before - entries.count
        if removed > 0 {
            persist()
            archive.flush()
        }
        return removed
    }

    /// 拖动使用独立副本，接收方无需访问剪贴板历史目录。
    func exportDragImage(_ entry: Entry, to url: URL) throws {
        guard let image = entry.imageValue else { throw CocoaError(.fileWriteUnknown) }
        do {
            try archive.copyImage(entry.id, to: url)
        } catch CocoaError.fileReadNoSuchFile, CocoaError.fileNoSuchFile {
            // 新截图可能还在后台保存，不等待归档队列。
            try ImageCodec.encode(image, as: .png).write(to: url, options: .atomic)
        }
    }

    /// 把某一条放回剪贴板，不把自己恢复的内容再次收录。
    func activate(_ entry: Entry) {
        pasteboard.clearContents()
        switch entry.content {
        case .text(let text): pasteboard.setString(text, forType: .string)
        case .image(let image):
            if let data = try? ImageCodec.encode(image, as: .png) { pasteboard.setData(data, forType: .png) }
        }
        lastChangeCount = pasteboard.changeCount
    }

    func poll() {
        let changeCount = pasteboard.changeCount
        guard changeCount != lastChangeCount else { return }
        lastChangeCount = changeCount
        // 遵从密码管理器及来源应用标注的私密/临时剪贴板内容。
        let privateTypes = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"]
        guard !privateTypes.contains(where: { pasteboard.types?.contains(NSPasteboard.PasteboardType($0)) == true }),
              let entry = makeEntry() else { return }
        append(entry)
    }

    private func makeEntry() -> Entry? {
        if let text = pasteboard.string(forType: .string), !text.isEmpty {
            return Entry(date: Date(), content: .text(String(text.prefix(Self.maximumTextLength))))
        }
        if let data = pasteboard.data(forType: .png), let image = try? ImageCodec.decode(data) {
            return Entry(date: Date(), content: .image(image))
        }
        if let data = pasteboard.data(forType: .tiff), let image = NSBitmapImageRep(data: data)?.cgImage {
            return Entry(date: Date(), content: .image(image))
        }
        return nil
    }

    private func append(_ entry: Entry) {
        if case .text(let incoming) = entry.content {
            if case .text(let existing)? = entries.first?.content, incoming == existing { return }
            // 全历史文本去重：若已有相同文本，置顶刷新时间戳并保留钉住状态。
            if let existingIndex = entries.firstIndex(where: { $0.textValue == incoming }) {
                let wasPinned = entries[existingIndex].isPinned
                entries.remove(at: existingIndex)
                var refreshed = entry
                refreshed.isPinned = wasPinned
                entries.insert(refreshed, at: 0)
                enforceLimit()
                persist()
                return
            }
        }
        guard contentBytes(entry) <= effectiveByteLimit else { return }
        entries.insert(entry, at: 0)
        enforceLimit()
        persist()
    }

    private func contentBytes(_ entry: Entry) -> Int {
        switch entry.content {
        case .text(let text): return text.utf8.count
        case .image(let image): return image.bytesPerRow * image.height
        }
    }

    private func enforceLimit() {
        while entries.count > maxItems {
            if let victim = entries.lastIndex(where: { !$0.isPinned }) {
                entries.remove(at: victim)
            } else {
                entries.removeLast()
            }
        }
        let budget = effectiveByteLimit
        var bytes = entries.reduce(0) { $0 + contentBytes($1) }
        while bytes > budget, !entries.isEmpty {
            let victim = entries.lastIndex(where: { !$0.isPinned }) ?? (entries.count - 1)
            bytes -= contentBytes(entries.remove(at: victim))
        }
    }

    private func persist() {
        var images: [UUID: CGImage] = [:]
        let stored = entries.map { entry -> SavedEntry in
            let pinned: Bool? = entry.isPinned ? true : nil
            switch entry.content {
            case .text(let text): return SavedEntry(id: entry.id, date: entry.date, text: text, isPinned: pinned)
            case .image(let image):
                images[entry.id] = image
                return SavedEntry(id: entry.id, date: entry.date, text: nil, isPinned: pinned)
            }
        }
        archive.save(Manifest(entries: stored), images: images)
    }

    deinit { timer?.invalidate(); archive.flush() }
}
