import AppKit
import Combine
import Foundation
import TapSnapConfig
import TapSnapCore
import TapSnapImageIO
import TapSnapScreen
import TapSnapSystem
import TapSnapTheme

/// 贴图、分组及最近关闭记录均只保存在本机。
final class PinGroupManager: ObservableObject {
    private struct SavedPin: Codable {
        let id: UUID
        let imageID: UUID
        let frame: CGRect
        let opacity: Double
        let alwaysOnTop: Bool
        let clickThrough: Bool
        let scale: CGFloat
        let group: String?
        let sourceText: String?
        let createdAt: Date

        init(_ item: PinItem) {
            id = item.id; imageID = item.imageID; frame = item.frame; opacity = item.opacity
            alwaysOnTop = item.isAlwaysOnTop; clickThrough = item.isClickThrough
            scale = item.scale; group = item.group; sourceText = item.sourceText; createdAt = item.createdAt
        }
        func item(image: CGImage) -> PinItem? {
            guard frame.origin.x.isFinite, frame.origin.y.isFinite,
                  frame.width.isFinite, frame.height.isFinite, frame.width > 0, frame.height > 0,
                  scale.isFinite, scale > 0 else { return nil }
            return PinItem(id: id, imageID: imageID, image: image, frame: frame,
                           opacity: min(1, max(0.1, opacity)), isAlwaysOnTop: alwaysOnTop,
                           isClickThrough: clickThrough, scale: scale, group: group,
                           sourceText: sourceText, createdAt: createdAt)
        }
    }
    private struct Manifest: Codable {
        var active: [SavedPin]
        var closed: [SavedPin]
        var groups: [String]
        var hiddenGroups: [String]
        var isHidden: Bool
        var hideForFullScreen: Bool
    }

    static let maximumActivePins = 40
    static let maximumClosedPins = 20
    static let maximumContentBytes = 512 * 1_024 * 1_024
    @Published private(set) var items: [PinItem] = []
    @Published private(set) var groupNames: [String] = []
    @Published private(set) var isHidden = false
    @Published var hidesForFullScreen = false {
        didSet { updateFullScreenMonitoring(); refreshVisibility(); persist() }
    }
    @Published private(set) var closedStack: [PinItem] = []
    private var hiddenGroups: Set<String> = []
    private var panels: [UUID: PinPanel] = [:]
    var recognizeImageText: ((CGImage) -> Task<Void, Never>?)?
    var editPin: ((PinItem) -> Void)?
    var addToDropZone: ((PinItem) -> Void)?
    private var ambientPalettes: [UUID: (imageID: UUID, palette: PinAmbientPalette)] = [:]
    private final class ZoomSession {
        var currentScale: CGFloat
        var targetScale: CGFloat
        var currentFrame: CGRect
        var anchorScreen: CGPoint
        var anchorRatioX: CGFloat
        var anchorRatioY: CGFloat
        var lastTimestamp: TimeInterval
        var animationTimer: Timer?
        var settleTimer: Timer?

        init(scale: CGFloat, frame: CGRect, anchor: CGPoint, ratioX: CGFloat, ratioY: CGFloat, now: TimeInterval) {
            currentScale = scale
            targetScale = scale
            currentFrame = frame
            anchorScreen = anchor
            anchorRatioX = ratioX
            anchorRatioY = ratioY
            lastTimestamp = now
        }

        func invalidate() {
            animationTimer?.invalidate()
            animationTimer = nil
            settleTimer?.invalidate()
            settleTimer = nil
        }
    }
    private var zoomSessions: [UUID: ZoomSession] = [:]
    private var persistTimer: Timer?
    private var persistPending = false
    private let config: ConfigStore
    private let archive: LocalImageArchive<Manifest>
    private let presentsWindows: Bool
    private let byteLimit: Int
    private var pinSettings: TapSnapConfig.Settings.Pin
    private var observation: AnyCancellable?
    private var runningAppsObservation: AnyCancellable?
    private var remoteControlRunning: () -> Bool = { false }
    private let fullScreenMonitor = WindowLayerMonitor()
    private var isOtherAppFullScreen = false
    private var started = false

    init(config: ConfigStore = .shared,
         storageDirectory: URL = AppPaths.applicationSupport.appendingPathComponent("pins", isDirectory: true),
         presentsWindows: Bool = true, byteLimit: Int = PinGroupManager.maximumContentBytes) {
        self.config = config
        archive = LocalImageArchive(directory: storageDirectory)
        self.presentsWindows = presentsWindows
        self.byteLimit = byteLimit
        pinSettings = config.settings.pin
        if let saved = archive.load() {
            func restore(_ records: [SavedPin], limit: Int) -> [PinItem] {
                records.suffix(limit).compactMap { record in
                    guard let image = archive.image(record.imageID) else { return nil }
                    return record.item(image: image)
                }
            }
            items = restore(saved.active, limit: Self.maximumActivePins)
            closedStack = restore(saved.closed, limit: Self.maximumClosedPins)
            groupNames = Array(Set(saved.groups + items.compactMap(\.group))).filter { !$0.isEmpty }.sorted()
            hiddenGroups = Set(saved.hiddenGroups)
            isHidden = saved.isHidden
            hidesForFullScreen = saved.hideForFullScreen
            enforceLimits()
        }
        observation = config.$settings.map(\.pin).removeDuplicates().sink { [weak self] in self?.applySettings($0) }
    }

    /// 应用完成初始化后恢复窗口；测试和数据读取不会意外显示贴图。
    @MainActor
    func start(remoteControlRunning: @escaping () -> Bool = CaptureCoordinator.isRemoteControlRunning) {
        guard !started else { return }
        started = true
        if presentsWindows {
            self.remoteControlRunning = remoteControlRunning
            // UU 主进程退出后可能还有后台助手，单靠应用退出通知会漏掉最后一个进程。
            runningAppsObservation = NSWorkspace.shared.publisher(for: \.runningApplications, options: [.new])
                .sink { [weak self] _ in
                    Task { @MainActor in self?.refreshRemoteSharing() }
                }
            refreshRemoteSharing()
            for index in items.indices {
                items[index].frame = Self.visibleFrame(items[index].frame, screens: NSScreen.screens.map(\.visibleFrame))
                items[index].scale = CGFloat(items[index].image.width) / items[index].frame.width
                present(items[index])
            }
            fullScreenMonitor.onChange = { [weak self] change in
                self?.isOtherAppFullScreen = change.isFullScreen
                self?.refreshVisibility()
            }
            updateFullScreenMonitoring()
            refreshVisibility()
        }
    }

    @MainActor
    func refreshRemoteSharing() {
        let running = remoteControlRunning()
        guard running != ScreenCaptureProtection.sharesPinsRemotely else { return }
        ScreenCaptureProtection.sharesPinsRemotely = running
        if running { rebuildPanelsForCaptureProtection() }
    }

    func flushPersistence() {
        commitAllInteractiveZooms(persistNow: false)
        if persistPending { persist() }
        archive.flush()
    }

    /// macOS 对已设为 `.none` 的窗口会单向锁定共享策略；允许采集时重建曾受保护的贴图窗口。
    @MainActor
    func rebuildPanelsForCaptureProtection() {
        commitAllInteractiveZooms(persistNow: false)
        guard presentsWindows, !panels.isEmpty else { return }
        let keyPin = panels.first { $0.value.isKeyWindow }?.key
        var rebuilt = false
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            context.allowsImplicitAnimation = false
            for item in items {
                guard let old = panels[item.id],
                      ScreenCaptureProtection.needsRebuildForCapture(old) else { continue }
                panels.removeValue(forKey: item.id)
                present(item)
                if old.isVisible, let replacement = panels[item.id] {
                    replacement.orderFrontRegardless()
                    replacement.order(.above, relativeTo: old.windowNumber)
                    replacement.displayIfNeeded()
                }
                old.onFrameChanged = nil
                old.close()
                rebuilt = true
            }
        }
        if rebuilt {
            if let keyPin, let panel = panels[keyPin], panel.isVisible, !panel.ignoresMouseEvents {
                panel.makeKey()
                panel.makeFirstResponder(panel.contentView)
            }
            CATransaction.flush()
        }
    }

    private func updateFullScreenMonitoring() {
        guard started, presentsWindows else { return }
        if hidesForFullScreen { fullScreenMonitor.start() }
        else { fullScreenMonitor.stop(); isOtherAppFullScreen = false }
    }

    var groupSummary: [(key: String, count: Int)] {
        var counts = Dictionary(uniqueKeysWithValues: ([""] + groupNames).map { ($0, 0) })
        for item in items { counts[item.group ?? "", default: 0] += 1 }
        return counts.map { ($0.key, $0.value) }.sorted { $0.0 < $1.0 }
    }

    func isGroupVisible(_ key: String) -> Bool { !hiddenGroups.contains(key) }

    func setGroup(_ key: String, visible: Bool) {
        objectWillChange.send()
        if visible { hiddenGroups.remove(key) } else { hiddenGroups.insert(key) }
        refreshVisibility()
        persist()
    }

    @discardableResult
    func createGroup(_ proposed: String) -> Bool {
        let name = proposed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name.count <= 60, !groupNames.contains(name) else { return false }
        groupNames.append(name)
        groupNames.sort()
        persist()
        return true
    }

    @discardableResult
    func renameGroup(_ old: String, to proposed: String) -> Bool {
        let name = proposed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard groupNames.contains(old), !name.isEmpty, name.count <= 60,
              name == old || !groupNames.contains(name) else { return false }
        guard name != old else { return true }
        groupNames = groupNames.map { $0 == old ? name : $0 }.sorted()
        for index in items.indices where items[index].group == old { items[index].group = name }
        for index in closedStack.indices where closedStack[index].group == old { closedStack[index].group = name }
        if hiddenGroups.remove(old) != nil { hiddenGroups.insert(name) }
        for item in items { updatePanel(item) }
        persist()
        return true
    }

    /// 删除分组不删除图片，成员移回默认分组。
    func deleteGroup(_ name: String) {
        guard !name.isEmpty else { return }
        groupNames.removeAll { $0 == name }
        hiddenGroups.remove(name)
        for index in items.indices where items[index].group == name { items[index].group = nil }
        for index in closedStack.indices where closedStack[index].group == name { closedStack[index].group = nil }
        for item in items { updatePanel(item) }
        refreshVisibility()
        persist()
    }

    func move(_ id: UUID, toGroup group: String?) {
        guard let index = items.firstIndex(where: { $0.id == id }),
              group == nil || group == "" || groupNames.contains(group!) else { return }
        items[index].group = group?.isEmpty == false ? group : nil
        updatePanel(items[index])
        refreshVisibility()
        persist()
    }

    @discardableResult
    func show(_ image: CGImage, from sourceTopLeft: CGPoint? = nil, scale: CGFloat = 1, sourceText: String? = nil) -> PinItem {
        let screens = NSScreen.screens
        let pointer = NSEvent.mouseLocation
        let desktopTop = screens.first?.frame.maxY ?? CGDisplayBounds(CGMainDisplayID()).height
        let visible = screens.first { $0.frame.contains(pointer) }?.visibleFrame
            ?? NSScreen.main?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let scale = max(0.1, scale)
        let size = CGSize(width: CGFloat(image.width) / scale, height: CGFloat(image.height) / scale)
        let frame = Self.initialFrame(size: size, sourceTopLeft: sourceTopLeft, desktopTop: desktopTop,
                                      screens: screens.map(\.frame), pointer: pointer, visible: visible)
        return add(image, frame: frame, scale: scale, sourceText: sourceText, focusNewPin: true)
    }

    /// 先把贴图放到位，再在同一次窗口更新中撤下框选、编辑器或长图预览。
    func show(_ image: CGImage, from sourceTopLeft: CGPoint?, scale: CGFloat, replacing dismissSource: () -> Void) {
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            context.allowsImplicitAnimation = false
            show(image, from: sourceTopLeft, scale: scale)
            dismissSource()
        }
    }

    /// 原图有位置时保持其左上角；普通剪贴板图片靠近指针，尽量让整张图可见。
    static func initialFrame(size: CGSize, sourceTopLeft: CGPoint?, desktopTop: CGFloat,
                             screens: [CGRect], pointer: CGPoint, visible: CGRect) -> CGRect {
        if let top = sourceTopLeft, top.x.isFinite, top.y.isFinite {
            let source = CGRect(x: top.x, y: desktopTop - top.y - size.height, width: size.width, height: size.height)
            if screens.contains(where: { !$0.intersection(source).isEmpty }) { return source }
        }
        let x = max(visible.minX, min(pointer.x - size.width / 2, visible.maxX - size.width))
        let top = min(visible.maxY, max(pointer.y + size.height / 2, visible.minY + size.height))
        return CGRect(x: x, y: top - size.height, width: size.width, height: size.height)
    }

    @discardableResult
    func show(_ image: CGImage, at origin: CGPoint, scale: CGFloat = 1, group: String? = nil, sourceText: String? = nil,
              focusNewPin: Bool = true) -> PinItem {
        let scale = max(0.1, scale)
        let size = CGSize(width: CGFloat(image.width) / scale, height: CGFloat(image.height) / scale)
        return add(image, frame: CGRect(origin: origin, size: size), scale: scale, group: group, sourceText: sourceText, focusNewPin: focusNewPin)
    }

    private func add(_ image: CGImage, frame: CGRect, scale: CGFloat, group: String? = nil, sourceText: String? = nil, focusNewPin: Bool = false) -> PinItem {
        let item = PinItem(image: image, frame: frame, opacity: pinSettings.defaultOpacity,
                           isAlwaysOnTop: pinSettings.alwaysOnTop, scale: scale, group: group, sourceText: sourceText)
        add(item, focusNewPin: focusNewPin)
        return item
    }

    func add(_ item: PinItem, focusNewPin: Bool = false) {
        if let group = item.group, !groupNames.contains(group) { groupNames.append(group); groupNames.sort() }
        items.removeAll { $0.id == item.id }
        items.append(item)
        if presentsWindows { present(item) }
        enforceLimits()
        refreshVisibility()
        if focusNewPin { focus(item.id) }
        persist()
    }

    /// 让指定贴图获得键盘焦点，贴出后可直接按 Esc / ⌘W 关闭或按 ⌘C 复制。
    func focus(_ id: UUID) {
        guard presentsWindows, let item = items.first(where: { $0.id == id }),
              !item.isClickThrough, let panel = panels[id], panel.isVisible else { return }
        if !NSApp.isActive {
            NSApp.activate(ignoringOtherApps: true)
        }
        panel.makeKey()
        if let view = panel.contentView {
            panel.makeFirstResponder(view)
        }
    }

    /// 原地替换已存在贴图的图像（供右键「重新编辑」完成后更新）。
    @discardableResult
    func replaceImage(_ id: UUID, with image: CGImage, scale: CGFloat) -> Bool {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return false }
        let safeScale = max(0.1, scale)
        let oldFrame = items[index].frame
        let newSize = CGSize(width: max(24, CGFloat(image.width) / safeScale),
                             height: max(24, CGFloat(image.height) / safeScale))
        // 保持左上角对齐，避免编辑裁剪后窗口跳动。
        let newOrigin = CGPoint(x: oldFrame.minX, y: oldFrame.maxY - newSize.height)
        let newFrame = CGRect(origin: newOrigin, size: newSize)
        items[index].imageID = UUID()
        items[index].image = image
        items[index].scale = safeScale
        items[index].frame = newFrame
        items[index].sourceText = nil
        ambientPalettes.removeValue(forKey: id)
        if let panel = panels[id] {
            panel.setFrame(newFrame, display: true)
        }
        updatePanel(items[index])
        refreshVisibility()
        focus(id)
        persist()
        return true
    }

    private func present(_ item: PinItem) {
        guard panels[item.id] == nil else { updatePanel(item); return }
        let panel = PinPanel(frame: item.frame)
        let view = PinImageView(item: item)
        view.onClose = { [weak self] in self?.close(item.id) }
        view.onEdit = { [weak self] in
            guard let self, let current = self.items.first(where: { $0.id == item.id }) else { return }
            self.editPin?(current)
        }
        view.onAddToDropZone = { [weak self] in
            guard let self, let current = self.items.first(where: { $0.id == item.id }) else { return }
            self.addToDropZone?(current)
        }
        view.onCopy = { [weak self] in self?.copyToPasteboard(item.id) }
        view.onCopyImage = { [weak self] in self?.copyImageToPasteboard(item.id) }
        view.onRecognizeText = { [weak self] image in self?.recognizeImageText?(image) }
        view.onSave = { [weak self] in self?.save(item.id) }
        view.onRotate = { [weak self] clockwise in self?.rotate(item.id, clockwise: clockwise) }
        view.onFlip = { [weak self] horizontal in self?.flip(item.id, horizontal: horizontal) }
        view.onScaleChange = { [weak self] scale in self?.rescale(item.id, to: scale) }
        view.onInteractiveZoom = { [weak self] deltaY, precise, anchor in
            self?.zoomInteractively(item.id, deltaY: deltaY, precise: precise, anchor: anchor)
        }
        view.onOpacityChange = { [weak self] value in self?.setOpacity(item.id, value: value) }
        view.onToggleClickThrough = { [weak self, weak view] in
            guard let view else { return }; self?.setClickThrough(item.id, enabled: !view.item.isClickThrough)
        }
        view.onToggleAlwaysOnTop = { [weak self, weak view] in
            guard let view else { return }; self?.setAlwaysOnTop(item.id, enabled: !view.item.isAlwaysOnTop)
        }
        view.groupChoices = { [weak self] in self?.groupNames ?? [] }
        view.onMoveToGroup = { [weak self] in self?.move(item.id, toGroup: $0) }
        view.shadowStyleChoice = { [weak self] in
            guard let self, self.pinSettings.showShadow else { return nil }
            return self.pinSettings.shadowStyle
        }
        view.onSelectShadowStyle = { [weak self] style in
            self?.config.update { settings in
                if let style {
                    settings.pin.showShadow = true
                    settings.pin.shadowStyle = style
                } else {
                    settings.pin.showShadow = false
                }
            }
        }
        panel.onFrameChanged = { [weak self] frame in self?.updatePosition(item.id, frame: frame) }
        panel.contentView = view
        panels[item.id] = panel
        updatePanel(item)
    }

    private func ambientPalette(for item: PinItem) -> PinAmbientPalette {
        if let cached = ambientPalettes[item.id], cached.imageID == item.imageID {
            return cached.palette
        }
        let extracted = PinAmbientPalette.extract(from: item.image)
        ambientPalettes[item.id] = (item.imageID, extracted)
        return extracted
    }

    private func updatePanel(_ item: PinItem) {
        guard let panel = panels[item.id], let view = panel.contentView as? PinImageView else { return }
        panel.alphaValue = CGFloat(item.opacity)
        panel.level = item.isAlwaysOnTop ? .floating : .normal
        panel.ignoresMouseEvents = item.isClickThrough
        let palette = pinSettings.shadowStyle == .ambilight ? ambientPalette(for: item) : .fallback
        let appearance = PinShadowAppearance(settings: pinSettings, ambientPalette: palette)
        panel.updateHalo(enabled: pinSettings.showShadow, appearance: appearance)
        view.doubleClickToClose = pinSettings.doubleClickToClose
        view.item = item
        view.frame = CGRect(origin: .zero, size: item.frame.size)
    }

    private func applySettings(_ settings: TapSnapConfig.Settings.Pin) {
        let previous = pinSettings
        pinSettings = settings
        for index in items.indices {
            if previous.alwaysOnTop != settings.alwaysOnTop { items[index].isAlwaysOnTop = settings.alwaysOnTop }
            if previous.defaultOpacity != settings.defaultOpacity { items[index].opacity = settings.defaultOpacity }
            updatePanel(items[index])
        }
        if previous != settings { persist() }
    }

    func setClickThrough(_ id: UUID, enabled: Bool) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        items[index].isClickThrough = enabled
        updatePanel(items[index])
        persist()
    }

    func setAlwaysOnTop(_ id: UUID, enabled: Bool) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        items[index].isAlwaysOnTop = enabled
        updatePanel(items[index])
        persist()
    }

    func setOpacity(_ id: UUID, value: Double) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        items[index].opacity = min(1, max(0.1, value))
        updatePanel(items[index])
        schedulePersist()
    }

    func updatePosition(_ id: UUID, frame: CGRect) {
        commitInteractiveZoom(id, persistNow: false)
        guard let index = items.firstIndex(where: { $0.id == id }), items[index].frame != frame else { return }
        let screen = NSScreen.screens.first { $0.visibleFrame.intersects(frame) }
        let adjusted = pinSettings.snapToEdges && screen != nil
            ? Self.snapped(frame, to: screen!.visibleFrame) : frame
        items[index].frame = adjusted
        if panels[id]?.frame != adjusted { panels[id]?.setFrame(adjusted, display: true) }
        updatePanel(items[index])
        persist()
    }

    static func snapped(_ frame: CGRect, to screen: CGRect, distance: CGFloat = 12) -> CGRect {
        var result = frame
        if abs(frame.minX - screen.minX) <= distance { result.origin.x = screen.minX }
        else if abs(frame.maxX - screen.maxX) <= distance { result.origin.x = screen.maxX - frame.width }
        if abs(frame.minY - screen.minY) <= distance { result.origin.y = screen.minY }
        else if abs(frame.maxY - screen.maxY) <= distance { result.origin.y = screen.maxY - frame.height }
        return result
    }

    static func visibleFrame(_ frame: CGRect, screens: [CGRect]) -> CGRect {
        guard !screens.contains(where: { $0.intersects(frame) }), let screen = screens.first else { return frame }
        var result = frame
        let factor = min(1, screen.width / frame.width, screen.height / frame.height)
        result.size = CGSize(width: frame.width * factor, height: frame.height * factor)
        result.origin = CGPoint(x: screen.midX - result.width / 2, y: screen.midY - result.height / 2)
        return result
    }

    func close(_ id: UUID) {
        commitInteractiveZoom(id, persistNow: false)
        if let item = items.first(where: { $0.id == id }) { closedStack.append(item) }
        panels.removeValue(forKey: id)?.orderOut(nil)
        ambientPalettes.removeValue(forKey: id)
        items.removeAll { $0.id == id }
        enforceLimits()
        persist()
    }

    func restoreLastClosed() {
        guard var item = closedStack.popLast() else { return }
        item.frame = Self.visibleFrame(item.frame, screens: NSScreen.screens.map(\.visibleFrame))
        item.scale = CGFloat(item.image.width) / item.frame.width
        add(item)
    }

    var canRestoreLastClosed: Bool { !closedStack.isEmpty }

    func clearClosedHistory() {
        closedStack.removeAll()
        persist()
        archive.flush()
    }

    func closeAll() {
        commitAllInteractiveZooms(persistNow: false)
        closedStack.append(contentsOf: items)
        panels.values.forEach { $0.orderOut(nil) }
        panels.removeAll()
        ambientPalettes.removeAll()
        items.removeAll()
        enforceLimits()
        persist()
    }

    func toggleVisibility() {
        isHidden.toggle()
        refreshVisibility()
        persist()
    }

    func reveal(_ id: UUID) {
        guard let item = items.first(where: { $0.id == id }) else { return }
        isHidden = false
        hiddenGroups.remove(item.group ?? "")
        refreshVisibility()
        panels[id]?.orderFrontRegardless()
        persist()
    }

    private func refreshVisibility() {
        for item in items {
            let visible = !isHidden && !hiddenGroups.contains(item.group ?? "")
                && !(hidesForFullScreen && isOtherAppFullScreen)
            guard let panel = panels[item.id], panel.isVisible != visible else { continue }
            if visible { panel.orderFrontRegardless() } else { panel.orderOut(nil) }
        }
    }

    private func enforceLimits() {
        if closedStack.count > Self.maximumClosedPins { closedStack.removeFirst(closedStack.count - Self.maximumClosedPins) }
        var bytes = (items + closedStack).reduce(0) { $0 + $1.image.bytesPerRow * $1.image.height }
        while bytes > byteLimit, let removed = closedStack.first {
            bytes -= removed.image.bytesPerRow * removed.image.height
            closedStack.removeFirst()
        }
        while items.count > Self.maximumActivePins || (bytes > byteLimit && items.count > 1) {
            let removed = items.removeFirst()
            bytes -= removed.image.bytesPerRow * removed.image.height
            panels.removeValue(forKey: removed.id)?.orderOut(nil)
        }
    }

    private func schedulePersist() {
        persistPending = true
        persistTimer?.invalidate()
        let timer = Timer(timeInterval: 0.35, repeats: false) { [weak self] _ in
            self?.persist()
        }
        RunLoop.main.add(timer, forMode: .common)
        persistTimer = timer
    }

    private func persist() {
        persistTimer?.invalidate()
        persistTimer = nil
        persistPending = false
        let all = items + closedStack
        // 过大的单张贴图可继续显示，但不把无上限的大文件写入历史。
        let storable = Set(all.filter { $0.image.bytesPerRow * $0.image.height <= byteLimit }.map(\.id))
        var images: [UUID: CGImage] = [:]
        for item in all where storable.contains(item.id) { images[item.imageID] = item.image }
        archive.save(Manifest(active: items.filter { storable.contains($0.id) }.map(SavedPin.init),
                              closed: closedStack.filter { storable.contains($0.id) }.map(SavedPin.init),
                              groups: groupNames, hiddenGroups: Array(hiddenGroups), isHidden: isHidden,
                              hideForFullScreen: hidesForFullScreen), images: images)
    }
    func copyToPasteboard(_ id: UUID, to pasteboard: NSPasteboard = .general) {
        guard let pin = items.first(where: { $0.id == id }) else { return }
        if let text = pin.sourceText {
            pasteboard.clearContents()
            pasteboard.setString(text, forType: .string)
            return
        }
        copyImageToPasteboard(id, to: pasteboard)
    }

    func copyImageToPasteboard(_ id: UUID, to pasteboard: NSPasteboard = .general) {
        guard let pin = items.first(where: { $0.id == id }),
              let item = PinTransfer.pasteboardItem(for: pin.image, metadata: pin.clipMeta) else { return }
        pasteboard.clearContents()
        pasteboard.writeObjects([item])
    }

    /// 右键「另存为…」。
    func save(_ id: UUID) {
        guard let item = items.first(where: { $0.id == id }) else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.png]
        panel.nameFieldStringValue = "\(ImageCodec.defaultFileName()).png"
        panel.canCreateDirectories = true
        NSApp.activate(ignoringOtherApps: true)

        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let data = try ImageCodec.encode(item.image, as: .png)
            try data.write(to: url, options: .atomic)
        } catch {
            let alert = NSAlert()
            alert.messageText = "保存失败"
            alert.informativeText = "\(error)"
            alert.runModal()
        }
    }

    func rotate(_ id: UUID, clockwise: Bool) {
        commitInteractiveZoom(id, persistNow: false)
        guard let index = items.firstIndex(where: { $0.id == id }),
              let image = items[index].image.rotated(clockwise: clockwise) else { return }
        items[index].image = image
        items[index].imageID = UUID()
        items[index].frame.size = CGSize(width: CGFloat(image.width) / items[index].scale,
                                         height: CGFloat(image.height) / items[index].scale)
        panels[id]?.applyZoomFrame(items[index].frame, interactive: false)
        updatePanel(items[index])
        persist()
    }

    func flip(_ id: UUID, horizontal: Bool) {
        commitInteractiveZoom(id, persistNow: false)
        guard let index = items.firstIndex(where: { $0.id == id }),
              let image = items[index].image.flipped(horizontally: horizontal) else { return }
        items[index].image = image
        items[index].imageID = UUID()
        updatePanel(items[index])
        persist()
    }

    func rescale(_ id: UUID, to scale: CGFloat) {
        commitInteractiveZoom(id, persistNow: false)
        guard let index = items.firstIndex(where: { $0.id == id }), scale.isFinite, scale > 0 else { return }
        let scale = min(8, max(0.1, scale))
        items[index].scale = scale
        items[index].frame.size = CGSize(width: CGFloat(items[index].image.width) / scale,
                                         height: CGFloat(items[index].image.height) / scale)
        if let panel = panels[id] {
            panel.applyZoomFrame(items[index].frame, interactive: false)
            (panel.contentView as? PinImageView)?.item = items[index]
        }
        persist()
    }

    static func anchoredZoomFrame(imageSize: CGSize, scale: CGFloat, anchor: CGPoint,
                                  ratioX: CGFloat, ratioY: CGFloat) -> CGRect {
        let clamped = min(8, max(0.1, scale))
        let width = imageSize.width / clamped
        let height = imageSize.height / clamped
        return CGRect(x: anchor.x - width * ratioX, y: anchor.y - height * ratioY, width: width, height: height)
    }

    /// 交互式滚轮/触控板缩放：以光标为中心，缩放期间跳过 CPU 阴影重绘与磁盘写入，停止后再提交清晰阴影与持久化。
    func zoomInteractively(_ id: UUID, deltaY: CGFloat, precise: Bool, anchor: CGPoint) {
        guard let index = items.firstIndex(where: { $0.id == id }), deltaY.isFinite, deltaY != 0 else { return }
        let imageSize = CGSize(width: CGFloat(items[index].image.width), height: CGFloat(items[index].image.height))
        let now = ProcessInfo.processInfo.systemUptime
        let session: ZoomSession
        if let existing = zoomSessions[id] {
            session = existing
        } else {
            let baseFrame = panels[id]?.frame ?? items[index].frame
            let ratioX = min(1, max(0, (anchor.x - baseFrame.minX) / max(1, baseFrame.width)))
            let ratioY = min(1, max(0, (anchor.y - baseFrame.minY) / max(1, baseFrame.height)))
            session = ZoomSession(scale: items[index].scale, frame: baseFrame, anchor: anchor,
                                  ratioX: ratioX, ratioY: ratioY, now: now)
            zoomSessions[id] = session
        }

        let ratioX = min(1, max(0, (anchor.x - session.currentFrame.minX) / max(1, session.currentFrame.width)))
        let ratioY = min(1, max(0, (anchor.y - session.currentFrame.minY) / max(1, session.currentFrame.height)))
        session.anchorScreen = anchor
        session.anchorRatioX = ratioX
        session.anchorRatioY = ratioY

        let clampedDelta = Double(min(max(deltaY, precise ? -80 : -6), precise ? 80 : 6))
        let factor = CGFloat(precise ? exp(clampedDelta / 200.0) : pow(1.10, clampedDelta))
        session.targetScale = min(8, max(0.1, session.targetScale * factor))

        if precise {
            session.animationTimer?.invalidate()
            session.animationTimer = nil
            session.currentScale = session.targetScale
            let newFrame = Self.anchoredZoomFrame(imageSize: imageSize, scale: session.currentScale,
                                                  anchor: anchor, ratioX: ratioX, ratioY: ratioY)
            session.currentFrame = newFrame
            panels[id]?.applyZoomFrame(newFrame, interactive: true)
            scheduleZoomSettle(for: id, session: session, delay: 0.14)
        } else {
            session.settleTimer?.invalidate()
            session.settleTimer = nil
            if session.animationTimer == nil {
                session.lastTimestamp = now
                let timer = Timer(timeInterval: 1.0 / 120.0, repeats: true) { [weak self] _ in
                    self?.stepInteractiveZoom(id)
                }
                RunLoop.main.add(timer, forMode: .common)
                session.animationTimer = timer
            }
        }
    }

    private func stepInteractiveZoom(_ id: UUID) {
        guard let session = zoomSessions[id],
              let index = items.firstIndex(where: { $0.id == id }) else {
            zoomSessions.removeValue(forKey: id)?.invalidate()
            return
        }
        let now = ProcessInfo.processInfo.systemUptime
        let dt = min(0.05, max(0.001, now - session.lastTimestamp))
        session.lastTimestamp = now

        let alpha = CGFloat(1 - exp(-dt * 24))
        let currentLog = log(session.currentScale)
        let targetLog = log(session.targetScale)
        let nextScale = exp(currentLog + (targetLog - currentLog) * alpha)
        let settled = abs(session.targetScale - nextScale) / max(0.1, session.targetScale) < 0.002
        session.currentScale = settled ? session.targetScale : nextScale

        let imageSize = CGSize(width: CGFloat(items[index].image.width), height: CGFloat(items[index].image.height))
        let newFrame = Self.anchoredZoomFrame(imageSize: imageSize, scale: session.currentScale,
                                              anchor: session.anchorScreen,
                                              ratioX: session.anchorRatioX, ratioY: session.anchorRatioY)
        session.currentFrame = newFrame
        panels[id]?.applyZoomFrame(newFrame, interactive: true)

        if settled {
            session.animationTimer?.invalidate()
            session.animationTimer = nil
            scheduleZoomSettle(for: id, session: session, delay: 0.12)
        }
    }

    private func scheduleZoomSettle(for id: UUID, session: ZoomSession, delay: TimeInterval) {
        session.settleTimer?.invalidate()
        let timer = Timer(timeInterval: delay, repeats: false) { [weak self] _ in
            self?.commitInteractiveZoom(id, persistNow: false)
        }
        RunLoop.main.add(timer, forMode: .common)
        session.settleTimer = timer
    }

    private func commitInteractiveZoom(_ id: UUID, persistNow: Bool) {
        guard let session = zoomSessions.removeValue(forKey: id) else { return }
        session.invalidate()
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        let finalFrame = panels[id]?.frame ?? session.currentFrame
        items[index].frame = finalFrame
        items[index].scale = min(8, max(0.1, CGFloat(items[index].image.width) / max(1, finalFrame.width)))
        if let panel = panels[id] {
            (panel.contentView as? PinImageView)?.item = items[index]
            panel.finishInteractiveZoom()
        }
        if persistNow { persist() } else { schedulePersist() }
    }

    private func commitAllInteractiveZooms(persistNow: Bool) {
        for id in Array(zoomSessions.keys) {
            commitInteractiveZoom(id, persistNow: persistNow)
        }
    }

    deinit {
        persistTimer?.invalidate()
        zoomSessions.values.forEach { $0.invalidate() }
        fullScreenMonitor.stop()
        archive.flush()
    }
}
