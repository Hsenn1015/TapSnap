import AppKit
import SwiftUI
import TapSnapConfig
import TapSnapCore
import TapSnapSystem
import TapSnapTheme

/// 剪贴板历史面板（方案 A：经典分栏主从视图，支持自由缩放、搜索、收藏、预览与快捷操作）。
final class ClipboardHistoryPanel: NSObject, NSWindowDelegate {
    private let history: ClipboardHistory
    private let config: ConfigStore?
    private let theme: () -> Theme
    private let editImage: (CGImage) -> Void
    private let pinImage: (CGImage) -> Void
    private let pinText: (String) -> Void
    private let recognizeImage: (CGImage) -> Void
    private let openGallery: () -> Void
    private let notify: (String) -> Void

    private var window: KeyablePanel?
    private var keyMonitor: Any?
    private let controller = ClipboardHistoryViewModel()

    init(
        history: ClipboardHistory,
        config: ConfigStore? = nil,
        theme: @escaping () -> Theme,
        editImage: @escaping (CGImage) -> Void,
        pinImage: @escaping (CGImage) -> Void = { _ in },
        pinText: @escaping (String) -> Void = { _ in },
        recognizeImage: @escaping (CGImage) -> Void = { _ in },
        openGallery: @escaping () -> Void = {},
        notify: @escaping (String) -> Void = { _ in }
    ) {
        self.history = history
        self.config = config
        self.theme = theme
        self.editImage = editImage
        self.pinImage = pinImage
        self.pinText = pinText
        self.recognizeImage = recognizeImage
        self.openGallery = openGallery
        self.notify = notify
        super.init()
    }

    var isVisible: Bool { window != nil }

    func toggle() {
        window == nil ? show() : close()
    }

    func show() {
        guard window == nil else {
            window?.makeKeyAndOrderFront(nil)
            return
        }

        let currentTheme = theme()
        let savedWidth = config?.settings.clipboard.windowWidth ?? Double(ClipboardHistoryView.defaultSize.width)
        let savedHeight = config?.settings.clipboard.windowHeight ?? Double(ClipboardHistoryView.defaultSize.height)
        let initialSize = CGSize(
            width: max(ClipboardHistoryView.minimumSize.width, min(1280, savedWidth)),
            height: max(ClipboardHistoryView.minimumSize.height, min(1000, savedHeight))
        )

        controller.resetForOpen(entries: history.filteredEntries(filter: controller.filter, pinnedOnly: controller.pinnedOnly, query: controller.query))

        let view = ClipboardHistoryView(
            history: history,
            model: controller,
            theme: currentTheme,
            onCopy: { [weak self] entry in
                self?.copyAndMaybeClose(entry)
            },
            onEdit: { [weak self] image in
                self?.close()
                self?.editImage(image)
            },
            onPinImage: { [weak self] image in
                self?.close()
                self?.pinImage(image)
            },
            onPinText: { [weak self] text in
                self?.close()
                self?.pinText(text)
            },
            onRecognize: { [weak self] image in
                self?.close()
                self?.recognizeImage(image)
            },
            onOpenGallery: { [weak self] in
                self?.close()
                self?.openGallery()
            },
            onClear: { [weak self] in
                guard let self else { return }
                let removed = self.history.clear(keepingPinned: true)
                let kept = self.history.entries.filter(\.isPinned).count
                if removed == 0 && kept > 0 {
                    self.notify("全部 \(kept) 条记录均已钉住，未清空")
                } else if kept > 0 {
                    self.notify("已清空 \(removed) 条记录，保留 \(kept) 条已钉住内容")
                } else if removed > 0 {
                    self.notify("已清空 \(removed) 条记录")
                }
            },
            onClose: { [weak self] in self?.close() }
        )

        let panel = KeyablePanel(
            contentRect: CGRect(origin: .zero, size: initialSize),
            styleMask: [.borderless, .resizable, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        let hosting = NSHostingController(rootView: view)
        hosting.view.wantsLayer = true
        hosting.view.layer?.backgroundColor = NSColor.clear.cgColor
        panel.contentViewController = hosting
        panel.title = "剪贴板历史"
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.isMovable = true
        panel.isMovableByWindowBackground = false
        panel.appearance = NSAppearance(named: currentTheme.isDark ? .darkAqua : .aqua)
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isReleasedWhenClosed = false
        panel.hidesOnDeactivate = false
        panel.minSize = ClipboardHistoryView.minimumSize
        panel.maxSize = CGSize(width: 1280, height: 1000)
        panel.delegate = self
        panel.setContentSize(initialSize)
        ScreenCaptureProtection.apply(to: panel)
        position(panel)
        panel.orderFrontRegardless()
        panel.makeKey()

        window = panel
        installKeyMonitor(for: panel)
    }

    func close() {
        removeKeyMonitor()
        if let panel = window {
            saveWindowSize(panel.frame.size)
            panel.delegate = nil
            panel.orderOut(nil)
        }
        window = nil
    }

    /// 开启演示模式时重建已打开的剪贴板历史窗口，绕过 macOS 对 `.none` 的单向锁定。
    @MainActor
    func refreshCaptureProtection() {
        guard let old = window, ScreenCaptureProtection.needsRebuildForCapture(old) else { return }
        let frame = old.frame
        close()
        show()
        window?.setFrame(frame, display: true)
    }

    func windowDidEndLiveResize(_ notification: Notification) {
        if let panel = window {
            saveWindowSize(panel.frame.size)
        }
    }

    func windowDidResignKey(_ notification: Notification) {
        guard !controller.isWindowPinned else { return }
        close()
    }

    private func saveWindowSize(_ size: CGSize) {
        guard let config else { return }
        let width = Double(max(ClipboardHistoryView.minimumSize.width, min(1280, size.width.rounded())))
        let height = Double(max(ClipboardHistoryView.minimumSize.height, min(1000, size.height.rounded())))
        if abs(config.settings.clipboard.windowWidth - width) >= 1 || abs(config.settings.clipboard.windowHeight - height) >= 1 {
            config.update { settings in
                settings.clipboard.windowWidth = width
                settings.clipboard.windowHeight = height
            }
        }
    }

    private func copyAndMaybeClose(_ entry: ClipboardHistory.Entry) {
        history.activate(entry)
        notify("已复制到剪贴板")
        if !controller.isWindowPinned {
            close()
        }
    }

    private func installKeyMonitor(for panel: NSWindow) {
        removeKeyMonitor()
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self, weak panel] event in
            guard let self, let panel, event.window === panel else { return event }
            return self.handleKeyEvent(event, in: panel)
        }
    }

    private func removeKeyMonitor() {
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
    }

    private func handleKeyEvent(_ event: NSEvent, in panel: NSWindow) -> NSEvent? {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let visible = history.filteredEntries(filter: controller.filter, pinnedOnly: controller.pinnedOnly, query: controller.query)

        // ⌘1..⌘9 快速复制
        if flags == .command, let chars = event.charactersIgnoringModifiers, let digit = Int(chars), (1...9).contains(digit) {
            let idx = digit - 1
            if visible.indices.contains(idx) {
                copyAndMaybeClose(visible[idx])
                return nil
            }
        }

        switch event.keyCode {
        case 53: // Esc
            if !controller.query.isEmpty {
                controller.query = ""
            } else {
                close()
            }
            return nil
        case 126: // Up
            controller.moveSelection(by: -1, in: visible)
            return nil
        case 125: // Down
            controller.moveSelection(by: 1, in: visible)
            return nil
        case 36, 76: // Return / Enter
            if let selected = controller.selectedEntry(in: visible) {
                copyAndMaybeClose(selected)
                return nil
            }
        case 51, 117: // Delete / Forward Delete
            let editingText = panel.firstResponder is NSTextView
            if flags.contains(.command) || !editingText {
                if let selected = controller.selectedEntry(in: visible) {
                    let currentIdx = visible.firstIndex(where: { $0.id == selected.id }) ?? 0
                    history.remove(selected.id)
                    let remaining = history.filteredEntries(filter: controller.filter, pinnedOnly: controller.pinnedOnly, query: controller.query)
                    if !remaining.isEmpty {
                        controller.selectedID = remaining[min(currentIdx, remaining.count - 1)].id
                    } else {
                        controller.selectedID = nil
                    }
                    return nil
                }
            }
        default:
            break
        }
        return event
    }

    private func position(_ window: NSWindow) {
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(mouse) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let size = window.frame.size
        let x = min(max(visible.minX + 10, mouse.x - size.width / 2), visible.maxX - size.width - 10)
        let y = min(max(visible.minY + 10, mouse.y - size.height * 0.55), visible.maxY - size.height - 10)
        window.setFrameOrigin(CGPoint(x: x, y: y))
    }

    deinit {
        removeKeyMonitor()
    }
}

/// 无边框面板默认不能成为 key window，那样 Esc 与搜索输入都无法工作。
private final class KeyablePanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

final class ClipboardHistoryViewModel: ObservableObject {
    @Published var filter: ClipboardHistory.Filter = .all
    @Published var pinnedOnly = false
    @Published var query = ""
    @Published var selectedID: UUID?
    @Published var isWindowPinned = false
    @Published var confirmClear = false
    @Published var focusToken = UUID()

    func resetForOpen(entries: [ClipboardHistory.Entry]) {
        confirmClear = false
        if selectedID == nil || !entries.contains(where: { $0.id == selectedID }) {
            selectedID = entries.first?.id
        }
        focusToken = UUID()
    }

    func selectedEntry(in entries: [ClipboardHistory.Entry]) -> ClipboardHistory.Entry? {
        if let selectedID, let found = entries.first(where: { $0.id == selectedID }) {
            return found
        }
        return entries.first
    }

    func moveSelection(by delta: Int, in entries: [ClipboardHistory.Entry]) {
        guard !entries.isEmpty else { selectedID = nil; return }
        if let selectedID, let idx = entries.firstIndex(where: { $0.id == selectedID }) {
            let next = max(0, min(entries.count - 1, idx + delta))
            self.selectedID = entries[next].id
        } else {
            self.selectedID = entries.first?.id
        }
    }
}

struct ClipboardHistoryView: View {
    static let defaultSize = CGSize(width: 690, height: 480)
    static let minimumSize = CGSize(width: 360, height: 400)
    static let splitThreshold: CGFloat = 520

    @ObservedObject var history: ClipboardHistory
    @ObservedObject var model: ClipboardHistoryViewModel
    let theme: Theme
    let onCopy: (ClipboardHistory.Entry) -> Void
    let onEdit: (CGImage) -> Void
    let onPinImage: (CGImage) -> Void
    let onPinText: (String) -> Void
    let onRecognize: (CGImage) -> Void
    let onOpenGallery: () -> Void
    let onClear: () -> Void
    let onClose: () -> Void

    @FocusState private var searchFocused: Bool

    private static let timeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "HH:mm:ss"
        return formatter
    }()

    private static let fullTimeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "MM-dd HH:mm:ss"
        return formatter
    }()

    private var accentColor: Color {
        theme.isDark ? Color(red: 0.49, green: 0.56, blue: 1.0) : Color(red: 0.30, green: 0.37, blue: 0.85)
    }

    var body: some View {
        let frame = RoundedRectangle(cornerRadius: 15, style: .continuous)
        let entries = history.filteredEntries(filter: model.filter, pinnedOnly: model.pinnedOnly, query: model.query)
        let selected = model.selectedEntry(in: entries)

        GeometryReader { proxy in
            let isSplit = proxy.size.width >= Self.splitThreshold
            let listWidth = isSplit ? max(238, min(292, proxy.size.width * 0.42)) : proxy.size.width

            VStack(spacing: 0) {
                header(totalCount: entries.count)
                Rectangle()
                    .fill(theme.token(.border).opacity(0.8))
                    .frame(height: 1)

                toolbar
                Rectangle()
                    .fill(theme.token(.border).opacity(0.65))
                    .frame(height: 1)

                HStack(spacing: 0) {
                    listPane(entries: entries, selected: selected, isSplit: isSplit)
                        .frame(width: listWidth)
                        .frame(maxHeight: .infinity)

                    if isSplit {
                        Rectangle()
                            .fill(theme.token(.border).opacity(0.75))
                            .frame(width: 1)
                            .frame(maxHeight: .infinity)

                        detailPane(entry: selected)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                Rectangle()
                    .fill(theme.token(.border).opacity(0.75))
                    .frame(height: 1)
                footer(isSplit: isSplit)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .foregroundStyle(theme.token(.foreground))
            .background(theme.token(.popover))
            .clipShape(frame)
            .overlay {
                frame.strokeBorder(theme.token(.foreground).opacity(theme.isDark ? 0.14 : 0.12), lineWidth: 1)
                    .allowsHitTesting(false)
            }
        }
        .frame(minWidth: Self.minimumSize.width, minHeight: Self.minimumSize.height)
        .onAppear {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.04) {
                searchFocused = true
            }
        }
        .onChange(of: model.focusToken) { _, _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.04) {
                searchFocused = true
            }
        }
        .onChange(of: entries.map(\.id)) { _, ids in
            if let current = model.selectedID, ids.contains(current) { return }
            model.selectedID = ids.first
        }
        .onExitCommand(perform: onClose)
    }

    private func header(totalCount: Int) -> some View {
        HStack(spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: "doc.on.clipboard")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(accentColor)
                    .frame(width: 24, height: 24)
                    .background(accentColor.opacity(0.14), in: .rect(cornerRadius: 7))

                Text("剪贴板历史")
                    .font(.system(size: 13.5, weight: .semibold))
                    .lineLimit(1)

                Text("\(totalCount)")
                    .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                    .foregroundStyle(theme.token(.mutedForeground))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(theme.token(.secondary), in: .capsule)
                    .accessibilityLabel("\(totalCount) 条记录")

                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlay { WindowDragArea().accessibilityHidden(true) }
            .help("拖动标题栏移动窗口 · 拖曳窗口边缘可调整大小")

            Button(action: onOpenGallery) {
                HStack(spacing: 4) {
                    Image(systemName: "film")
                        .font(.system(size: 11, weight: .medium))
                    Text("侧边画廊")
                        .font(.system(size: 11, weight: .medium))
                }
                .foregroundStyle(theme.token(.foreground).opacity(0.88))
                .padding(.horizontal, 8)
                .frame(height: 26)
                .background(theme.token(.card), in: .rect(cornerRadius: 7))
                .overlay {
                    RoundedRectangle(cornerRadius: 7)
                        .strokeBorder(theme.token(.border), lineWidth: 1)
                }
            }
            .buttonStyle(SnapPressStyle(scale: 0.96))
            .help("呼出屏幕侧边垂落图片画廊")

            headerIconButton(
                title: model.isWindowPinned ? "取消固定（失焦自动收起）" : "固定窗口（不随失焦关闭）",
                icon: model.isWindowPinned ? "pin.fill" : "pin",
                active: model.isWindowPinned
            ) {
                model.isWindowPinned.toggle()
            }

            if model.confirmClear {
                Button {
                    model.confirmClear = false
                    onClear()
                } label: {
                    Text("确认清空?")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 8)
                        .frame(height: 26)
                        .background(Color.red.opacity(0.88), in: .rect(cornerRadius: 7))
                }
                .buttonStyle(SnapPressStyle(scale: 0.95))
            } else {
                headerIconButton(title: "清空未钉住记录（已钉住的内容会保留）", icon: "trash", active: false) {
                    model.confirmClear = true
                    DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) {
                        if model.confirmClear { model.confirmClear = false }
                    }
                }
                .disabled(history.entries.isEmpty)
            }

            headerIconButton(title: "关闭", icon: "xmark", active: false, action: onClose)
        }
        .padding(.horizontal, 12)
        .frame(height: 46)
        .background(theme.token(.popover))
    }

    private var toolbar: some View {
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(theme.token(.mutedForeground))
                TextField("搜索文字、图片尺寸…", text: $model.query)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12))
                    .focused($searchFocused)
                if !model.query.isEmpty {
                    Button {
                        model.query = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 11))
                            .foregroundStyle(theme.token(.mutedForeground))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 8)
            .frame(height: 28)
            .background(theme.token(.card), in: .rect(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(theme.token(.border), lineWidth: 1)
            }

            HStack(spacing: 2) {
                ForEach(ClipboardHistory.Filter.allCases, id: \.self) { kind in
                    let active = model.filter == kind
                    Button {
                        model.filter = kind
                    } label: {
                        Text(kind.rawValue)
                            .font(.system(size: 11, weight: active ? .semibold : .regular))
                            .foregroundStyle(active ? theme.token(.foreground) : theme.token(.mutedForeground))
                            .padding(.horizontal, 9)
                            .frame(height: 24)
                            .background(active ? theme.token(.card) : .clear, in: .rect(cornerRadius: 6))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(2)
            .background(theme.token(.secondary), in: .rect(cornerRadius: 8))

            Button {
                model.pinnedOnly.toggle()
            } label: {
                Image(systemName: model.pinnedOnly ? "pin.fill" : "pin")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(model.pinnedOnly ? Color.orange : theme.token(.mutedForeground))
                    .frame(width: 28, height: 28)
                    .background(model.pinnedOnly ? Color.orange.opacity(0.14) : theme.token(.card), in: .rect(cornerRadius: 8))
                    .overlay {
                        RoundedRectangle(cornerRadius: 8)
                            .strokeBorder(model.pinnedOnly ? Color.orange.opacity(0.42) : theme.token(.border), lineWidth: 1)
                    }
            }
            .buttonStyle(SnapPressStyle(scale: 0.94))
            .help(model.pinnedOnly ? "显示全部记录" : "仅看已钉住记录（清空时保留）")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(theme.token(.muted).opacity(0.55))
    }

    private func listPane(entries: [ClipboardHistory.Entry], selected: ClipboardHistory.Entry?, isSplit: Bool) -> some View {
        Group {
            if entries.isEmpty {
                emptyState
            } else {
                ScrollViewReader { scroll in
                    ScrollView {
                        LazyVStack(spacing: 4) {
                            ForEach(Array(entries.enumerated()), id: \.element.id) { index, entry in
                                HistoryListRow(
                                    entry: entry,
                                    index: index,
                                    isSelected: entry.id == selected?.id,
                                    isSplit: isSplit,
                                    theme: theme,
                                    accent: accentColor,
                                    timeString: Self.timeFormatter.string(from: entry.date),
                                    onSelect: { model.selectedID = entry.id },
                                    onCopy: { onCopy(entry) },
                                    onTogglePin: { history.togglePin(entry.id) },
                                    onDelete: { history.remove(entry.id) },
                                    onEdit: { if let img = entry.imageValue { onEdit(img) } }
                                )
                                .id(entry.id)
                            }
                        }
                        .padding(8)
                    }
                    .onChange(of: model.selectedID) { _, id in
                        guard let id else { return }
                        withAnimation(.easeOut(duration: 0.12)) {
                            scroll.scrollTo(id, anchor: .center)
                        }
                    }
                }
                .accessibilityLabel("剪贴板记录")
            }
        }
        .background(theme.token(.muted).opacity(0.32))
    }

    @ViewBuilder
    private func detailPane(entry: ClipboardHistory.Entry?) -> some View {
        if let entry {
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    switch entry.content {
                    case .image(let img):
                        Label("图片", systemImage: "photo")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(accentColor)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(accentColor.opacity(0.14), in: .capsule)
                        Text("\(img.width) × \(img.height)")
                            .font(.system(size: 11).monospacedDigit())
                            .foregroundStyle(theme.token(.mutedForeground))
                    case .text(let text):
                        let lines = text.split(separator: "\n", omittingEmptySubsequences: false).count
                        Label("纯文本", systemImage: "doc.text")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(accentColor)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(accentColor.opacity(0.14), in: .capsule)
                        Text("\(text.count) 字 · \(lines) 行")
                            .font(.system(size: 11).monospacedDigit())
                            .foregroundStyle(theme.token(.mutedForeground))
                    }
                    Spacer(minLength: 4)
                    Text(Self.fullTimeFormatter.string(from: entry.date))
                        .font(.system(size: 10.5).monospacedDigit())
                        .foregroundStyle(theme.token(.mutedForeground))

                    detailSmallIconButton(
                        icon: entry.isPinned ? "pin.fill" : "pin",
                        tint: entry.isPinned ? .orange : theme.token(.mutedForeground),
                        help: entry.isPinned ? "取消钉住" : "钉住（置顶且清空时保留）"
                    ) {
                        history.togglePin(entry.id)
                    }

                    detailSmallIconButton(
                        icon: "trash",
                        tint: theme.token(.mutedForeground),
                        help: "删除此条记录"
                    ) {
                        history.remove(entry.id)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)

                Group {
                    switch entry.content {
                    case .image(let img):
                        ZoomableImagePreview(
                            entryID: entry.id,
                            image: img,
                            theme: theme,
                            accent: accentColor
                        )
                    case .text(let text):
                        ScrollView {
                            Text(text)
                                .font(.system(size: 12.5))
                                .lineSpacing(4)
                                .foregroundStyle(theme.token(.foreground))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(12)
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(theme.token(.card), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay {
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(theme.token(.border), lineWidth: 1)
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 12)

                HStack(spacing: 8) {
                    Button {
                        onCopy(entry)
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "doc.on.doc")
                                .font(.system(size: 11.5, weight: .semibold))
                            Text("复制")
                                .font(.system(size: 12, weight: .semibold))
                            Text("↵")
                                .font(.system(size: 10.5))
                                .opacity(0.75)
                        }
                        .foregroundStyle(.white)
                        .padding(.horizontal, 13)
                        .frame(height: 30)
                        .background(accentColor, in: .rect(cornerRadius: 8))
                    }
                    .buttonStyle(SnapPressStyle(scale: 0.96))

                    switch entry.content {
                    case .image(let img):
                        secondaryActionButton("贴图", icon: "pin") { onPinImage(img) }
                        secondaryActionButton("编辑", icon: "pencil") { onEdit(img) }
                        secondaryActionButton("取字", icon: "text.viewfinder") { onRecognize(img) }
                    case .text(let text):
                        secondaryActionButton("贴出文字", icon: "pin") { onPinText(text) }
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 12)
            }
            .background(theme.token(.popover))
        } else {
            VStack(spacing: 8) {
                Image(systemName: "rectangle.and.text.magnifyingglass")
                    .font(.system(size: 24, weight: .light))
                    .foregroundStyle(theme.token(.mutedForeground).opacity(0.65))
                Text("选择左侧记录查看完整内容")
                    .font(.system(size: 12))
                    .foregroundStyle(theme.token(.mutedForeground))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(theme.token(.popover))
        }
    }

    private func footer(isSplit: Bool) -> some View {
        HStack(spacing: 8) {
            Label("仅保存在本机 · 最多 \(ClipboardHistory.capacity) 条", systemImage: "lock")
                .lineLimit(1)
            Spacer(minLength: 8)
            if isSplit {
                Text("↑↓ 选择 · ↵ 复制 · ⌘1-9 速贴 · Esc 关闭")
                    .lineLimit(1)
            } else {
                Text("拉宽窗口可开启右侧预览")
                    .lineLimit(1)
            }
        }
        .font(.system(size: 10.5))
        .foregroundStyle(theme.token(.mutedForeground))
        .padding(.horizontal, 12)
        .frame(height: 28)
        .background(theme.token(.popover))
    }

    private var emptyState: some View {
        VStack(spacing: 8) {
            Image(systemName: model.pinnedOnly ? "pin" : "doc.on.clipboard")
                .font(.system(size: 22, weight: .light))
                .foregroundStyle(theme.token(.mutedForeground))
                .frame(width: 44, height: 44)
                .background(theme.token(.secondary), in: .rect(cornerRadius: 12))
            Text(emptyTitle)
                .font(.system(size: 13, weight: .semibold))
            Text(emptySubtitle)
                .font(.system(size: 11.5))
                .foregroundStyle(theme.token(.mutedForeground))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var emptyTitle: String {
        if !model.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "没有匹配的记录" }
        if model.pinnedOnly { return "还没有钉住的记录" }
        return model.filter == .all ? "还没有记录" : "还没有\(model.filter.rawValue)记录"
    }

    private var emptySubtitle: String {
        if !model.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "试试更换搜索关键词" }
        if model.pinnedOnly { return "点击图钉可钉住常用内容，清空时自动保留" }
        return "复制的文字和截图会自动出现在这里"
    }

    private func headerIconButton(title: String, icon: String, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(active ? accentColor : theme.token(.mutedForeground))
                .frame(width: 26, height: 26)
                .background(active ? accentColor.opacity(0.15) : theme.token(.card), in: .rect(cornerRadius: 7))
                .overlay {
                    RoundedRectangle(cornerRadius: 7)
                        .strokeBorder(active ? accentColor.opacity(0.45) : theme.token(.border), lineWidth: 1)
                        .allowsHitTesting(false)
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(SnapPressStyle(scale: 0.94))
        .help(title)
        .accessibilityLabel(title)
    }

    private func detailSmallIconButton(icon: String, tint: Color, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(tint)
                .frame(width: 24, height: 24)
                .background(theme.token(.card), in: .rect(cornerRadius: 6))
                .overlay {
                    RoundedRectangle(cornerRadius: 6).strokeBorder(theme.token(.border), lineWidth: 1)
                }
        }
        .buttonStyle(SnapPressStyle(scale: 0.93))
        .help(help)
    }

    private func secondaryActionButton(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Image(systemName: icon)
                    .font(.system(size: 11, weight: .medium))
                Text(title)
                    .font(.system(size: 11.5, weight: .medium))
            }
            .foregroundStyle(theme.token(.foreground))
            .padding(.horizontal, 10)
            .frame(height: 30)
            .background(theme.token(.card), in: .rect(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(theme.token(.border), lineWidth: 1)
            }
        }
        .buttonStyle(SnapPressStyle(scale: 0.96))
    }
}

private struct HistoryListRow: View {
    let entry: ClipboardHistory.Entry
    let index: Int
    let isSelected: Bool
    let isSplit: Bool
    let theme: Theme
    let accent: Color
    let timeString: String
    let onSelect: () -> Void
    let onCopy: () -> Void
    let onTogglePin: () -> Void
    let onDelete: () -> Void
    let onEdit: () -> Void

    @State private var isHovering = false

    private static func collapsedPreview(_ raw: String) -> String {
        raw.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        HStack(alignment: .center, spacing: 8) {
            switch entry.content {
            case .text(let text):
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 4) {
                        if entry.isPinned {
                            Image(systemName: "pin.fill")
                                .font(.system(size: 9))
                                .foregroundStyle(.orange)
                        }
                        Text(Self.collapsedPreview(text))
                            .font(.system(size: 12))
                            .foregroundStyle(theme.token(.foreground))
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                    }
                    HStack(spacing: 6) {
                        Text("\(text.count) 字")
                        Text("·")
                        Text(timeString)
                        if index < 9 {
                            Text("⌘\(index + 1)")
                                .padding(.horizontal, 4)
                                .padding(.vertical, 0.5)
                                .background(theme.token(.secondary), in: .rect(cornerRadius: 4))
                        }
                    }
                    .font(.system(size: 10).monospacedDigit())
                    .foregroundStyle(theme.token(.mutedForeground))
                }
                .frame(maxWidth: .infinity, alignment: .leading)

            case .image(let image):
                ZStack {
                    CheckerboardBackdrop(isDark: theme.isDark, tile: 6)
                    Image(decorative: image, scale: 1)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                }
                .frame(width: 78, height: 48)
                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                .overlay {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(theme.token(.border), lineWidth: 1)
                }

                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 4) {
                        if entry.isPinned {
                            Image(systemName: "pin.fill")
                                .font(.system(size: 9))
                                .foregroundStyle(.orange)
                        }
                        Text("图片 \(image.width)×\(image.height)")
                            .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(theme.token(.foreground))
                            .lineLimit(1)
                    }
                    HStack(spacing: 6) {
                        Text(timeString)
                        if index < 9 {
                            Text("⌘\(index + 1)")
                                .padding(.horizontal, 4)
                                .padding(.vertical, 0.5)
                                .background(theme.token(.secondary), in: .rect(cornerRadius: 4))
                        }
                    }
                    .font(.system(size: 10).monospacedDigit())
                    .foregroundStyle(theme.token(.mutedForeground))
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if isHovering || (!isSplit && isSelected) {
                HStack(spacing: 3) {
                    if !isSplit && entry.isImage {
                        rowMiniButton("pencil", help: "编辑图片", action: onEdit)
                    }
                    rowMiniButton(entry.isPinned ? "pin.fill" : "pin",
                                  tint: entry.isPinned ? .orange : theme.token(.mutedForeground),
                                  help: entry.isPinned ? "取消钉住" : "钉住（清空时保留）",
                                  action: onTogglePin)
                    rowMiniButton("doc.on.doc", help: "复制", action: onCopy)
                    rowMiniButton("trash", help: "删除", action: onDelete)
                }
            }
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .background {
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(backgroundColor)
        }
        .overlay {
            if isSelected {
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .strokeBorder(accent.opacity(theme.isDark ? 0.55 : 0.42), lineWidth: 1)
            }
        }
        .contentShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
        .onTapGesture(count: 2) {
            onSelect()
            onCopy()
        }
        .onTapGesture(count: 1) {
            if isSplit {
                onSelect()
            } else {
                onCopy()
            }
        }
        .onHover { isHovering = $0 }
    }

    private var backgroundColor: Color {
        if isSelected {
            return accent.opacity(theme.isDark ? 0.17 : 0.11)
        }
        if isHovering {
            return theme.token(.card)
        }
        return .clear
    }

    private func rowMiniButton(_ icon: String, tint: Color? = nil, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 10.5, weight: .medium))
                .foregroundStyle(tint ?? theme.token(.mutedForeground))
                .frame(width: 22, height: 22)
                .background(theme.token(.popover).opacity(0.9), in: .rect(cornerRadius: 5))
                .overlay {
                    RoundedRectangle(cornerRadius: 5).strokeBorder(theme.token(.border), lineWidth: 0.8)
                }
        }
        .buttonStyle(.plain)
        .help(help)
    }
}

/// 剪贴板历史右侧支持滚轮/双指缩放、拖拽平移与双击复位的图片预览组件。
private struct ZoomableImagePreview: View {
    let entryID: UUID
    let image: CGImage
    let theme: Theme
    let accent: Color

    @State private var zoom: CGFloat = 1.0
    @State private var pan: CGSize = .zero

    private static let minZoom: CGFloat = 0.5
    private static let maxZoom: CGFloat = 10.0

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            CheckerboardBackdrop(isDark: theme.isDark)

            ZoomableImageCanvas(image: image, zoom: $zoom, pan: $pan)
                .frame(maxWidth: .infinity, maxHeight: .infinity)

            zoomHUD
                .padding(8)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(theme.token(.border), lineWidth: 1)
                .allowsHitTesting(false)
        }
        .onChange(of: entryID) { _, _ in
            zoom = 1.0
            pan = .zero
        }
    }

    private var zoomHUD: some View {
        let isZoomed = abs(zoom - 1.0) > 0.01
        let percent = Int((zoom * 100).rounded())
        return HStack(spacing: 2) {
            hudButton(icon: "minus", help: "缩小") {
                stepZoom(by: 1.0 / 1.25)
            }
            .disabled(zoom <= Self.minZoom + 0.005)

            Button {
                zoom = 1.0
                pan = .zero
            } label: {
                Text("\(percent)%")
                    .font(.system(size: 10.5, weight: .semibold).monospacedDigit())
                    .foregroundStyle(isZoomed ? accent : theme.token(.foreground).opacity(0.9))
                    .frame(minWidth: 40, minHeight: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("点击复位为适配大小 · 滚轮/双指缩放 · 拖动平移 · 双击放大/复位")

            hudButton(icon: "plus", help: "放大") {
                stepZoom(by: 1.25)
            }
            .disabled(zoom >= Self.maxZoom - 0.005)
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 2)
        .background(
            theme.token(.popover).opacity(theme.isDark ? 0.88 : 0.92),
            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(theme.token(.border), lineWidth: 1)
                .allowsHitTesting(false)
        }
        .shadow(color: .black.opacity(theme.isDark ? 0.35 : 0.12), radius: 6, y: 2)
    }

    private func hudButton(icon: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(theme.token(.foreground).opacity(0.86))
                .frame(width: 22, height: 22)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
    }

    private func stepZoom(by factor: CGFloat) {
        let next = min(Self.maxZoom, max(Self.minZoom, zoom * factor))
        if abs(next - 1.0) < 0.06 {
            zoom = 1.0
            pan = .zero
        } else {
            let ratio = next / max(0.01, zoom)
            zoom = next
            pan = CGSize(width: pan.width * ratio, height: pan.height * ratio)
        }
    }
}

private struct ZoomableImageCanvas: NSViewRepresentable {
    let image: CGImage
    @Binding var zoom: CGFloat
    @Binding var pan: CGSize

    func makeNSView(context: Context) -> ZoomablePreviewNSView {
        let view = ZoomablePreviewNSView(image: image)
        view.onTransformChange = { nextZoom, nextPan in
            if abs(zoom - nextZoom) > 0.0005 { zoom = nextZoom }
            if abs(pan.width - nextPan.width) > 0.25 || abs(pan.height - nextPan.height) > 0.25 {
                pan = nextPan
            }
        }
        return view
    }

    func updateNSView(_ nsView: ZoomablePreviewNSView, context: Context) {
        nsView.update(image: image, zoom: zoom, pan: pan)
    }
}

private final class ZoomablePreviewNSView: NSView {
    private static let minZoom: CGFloat = 0.5
    private static let maxZoom: CGFloat = 10.0

    var onTransformChange: ((CGFloat, CGSize) -> Void)?

    private var image: CGImage
    private var zoom: CGFloat = 1.0
    private var pan: CGSize = .zero
    private var isPanning = false
    private var dragStartPoint: CGPoint = .zero
    private var dragStartPan: CGSize = .zero
    private var trackingArea: NSTrackingArea?

    override var isFlipped: Bool { true }

    init(image: CGImage) {
        self.image = image
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor
    }

    required init?(coder: NSCoder) { fatalError() }

    func update(image: CGImage, zoom: CGFloat, pan: CGSize) {
        let imageChanged = self.image !== image
        self.image = image
        self.zoom = min(Self.maxZoom, max(Self.minZoom, zoom))
        self.pan = pan
        clampPan()
        if imageChanged {
            needsDisplay = true
        } else {
            needsDisplay = true
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.activeAlways, .mouseMoved, .mouseEnteredAndExited, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        clampPan()
    }

    private func baseFittedSize() -> CGSize {
        let pad: CGFloat = 20
        let availW = max(1, bounds.width - pad)
        let availH = max(1, bounds.height - pad)
        let imgW = CGFloat(max(1, image.width))
        let imgH = CGFloat(max(1, image.height))
        let fit = min(availW / imgW, availH / imgH)
        return CGSize(width: imgW * fit, height: imgH * fit)
    }

    private func clampPan() {
        let base = baseFittedSize()
        let scaledW = base.width * zoom
        let scaledH = base.height * zoom
        let maxX = max(0, (scaledW - bounds.width + 20) / 2)
        let maxY = max(0, (scaledH - bounds.height + 20) / 2)
        pan.width = min(maxX, max(-maxX, pan.width))
        pan.height = min(maxY, max(-maxY, pan.height))
    }

    private func applyZoom(to candidate: CGFloat, anchoredAt point: CGPoint) {
        let oldZoom = zoom
        let nextZoom = min(Self.maxZoom, max(Self.minZoom, candidate))
        guard abs(nextZoom - oldZoom) > 0.0005 else { return }
        let ratio = nextZoom / oldZoom
        pan.width = (point.x - bounds.midX) * (1 - ratio) + pan.width * ratio
        pan.height = (point.y - bounds.midY) * (1 - ratio) + pan.height * ratio
        zoom = nextZoom
        clampPan()
        needsDisplay = true
        onTransformChange?(zoom, pan)
        updateCursor()
    }

    private func updateCursor() {
        if isPanning {
            NSCursor.closedHand.set()
        } else if zoom > 1.01 {
            NSCursor.openHand.set()
        } else {
            NSCursor.arrow.set()
        }
    }

    override func scrollWheel(with event: NSEvent) {
        let deltaY = event.scrollingDeltaY
        guard deltaY != 0 else { return }
        let step = event.hasPreciseScrollingDeltas ? deltaY * 0.012 : deltaY * 0.09
        let factor = exp(min(0.45, max(-0.45, step)))
        let p = convert(event.locationInWindow, from: nil)
        applyZoom(to: zoom * factor, anchoredAt: p)
    }

    override func magnify(with event: NSEvent) {
        let factor = max(0.5, 1.0 + event.magnification)
        let p = convert(event.locationInWindow, from: nil)
        applyZoom(to: zoom * factor, anchoredAt: p)
    }

    override func mouseMoved(with event: NSEvent) {
        updateCursor()
    }

    override func mouseExited(with event: NSEvent) {
        if !isPanning {
            NSCursor.arrow.set()
        }
    }

    override func mouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        if event.clickCount >= 2 {
            if zoom <= 1.05 {
                applyZoom(to: 2.0, anchoredAt: p)
            } else {
                zoom = 1.0
                pan = .zero
                needsDisplay = true
                onTransformChange?(zoom, pan)
                updateCursor()
            }
            return
        }
        if zoom > 1.01 {
            isPanning = true
            dragStartPoint = p
            dragStartPan = pan
            updateCursor()
        }
    }

    override func mouseDragged(with event: NSEvent) {
        guard isPanning else { return }
        let p = convert(event.locationInWindow, from: nil)
        pan = CGSize(
            width: dragStartPan.width + (p.x - dragStartPoint.x),
            height: dragStartPan.height + (p.y - dragStartPoint.y)
        )
        clampPan()
        needsDisplay = true
        onTransformChange?(zoom, pan)
    }

    override func mouseUp(with event: NSEvent) {
        guard isPanning else { return }
        isPanning = false
        updateCursor()
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext, bounds.width > 2, bounds.height > 2 else { return }
        let base = baseFittedSize()
        let drawW = base.width * zoom
        let drawH = base.height * zoom
        let drawRect = CGRect(
            x: bounds.midX + pan.width - drawW / 2,
            y: bounds.midY + pan.height - drawH / 2,
            width: drawW,
            height: drawH
        )
        ctx.saveGState()
        ctx.clip(to: bounds)
        ctx.translateBy(x: 0, y: drawRect.minY + drawRect.maxY)
        ctx.scaleBy(x: 1, y: -1)
        ctx.interpolationQuality = zoom > 4.0 ? .none : .high
        ctx.draw(image, in: drawRect)
        ctx.restoreGState()
    }
}

/// 透明底图片的轻量棋盘格背景。
private struct CheckerboardBackdrop: View {
    let isDark: Bool
    var tile: CGFloat = 10

    var body: some View {
        Canvas { context, size in
            let light = isDark ? Color(white: 0.16) : Color(white: 0.96)
            let dark = isDark ? Color(white: 0.21) : Color(white: 0.89)
            context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(light))
            let cols = Int(ceil(size.width / tile))
            let rows = Int(ceil(size.height / tile))
            var path = Path()
            for r in 0..<rows {
                for c in 0..<cols where (r + c).isMultiple(of: 2) {
                    path.addRect(CGRect(x: CGFloat(c) * tile, y: CGFloat(r) * tile, width: tile, height: tile))
                }
            }
            context.fill(path, with: .color(dark))
        }
    }
}
