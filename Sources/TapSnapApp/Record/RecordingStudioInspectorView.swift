import SwiftUI
import TapSnapCore
import TapSnapMedia
import TapSnapTheme

enum RecordingStudioInspectorTab: Int, CaseIterable, Identifiable {
    case frame = 0
    case zoom = 1
    case annotate = 2
    case audio = 3

    var id: Int { rawValue }

    var title: String {
        switch self {
        case .frame: return "画框"
        case .zoom: return "缩放"
        case .annotate: return "标注"
        case .audio: return "音频"
        }
    }

    var symbol: String {
        switch self {
        case .frame: return "rectangle.inset.filled"
        case .zoom: return "plus.magnifyingglass"
        case .annotate: return "scribble.variable"
        case .audio: return "waveform"
        }
    }
}

@MainActor
final class RecordingStudioInspectorModel: ObservableObject {
    @Published var selectedTab: RecordingStudioInspectorTab = .frame
    @Published var settings: RecordingStudioSettings = .raw
    @Published var selectedZoomID: UUID?
    @Published var selectedZoomIDs: Set<UUID> = []
    @Published var annotations: [RecordingAnnotation] = []
    @Published var selectedAnnotationID: UUID?
    @Published var hasAudioTrack: Bool = false
    @Published var isScanningPrivacy: Bool = false
    @Published var privacyScanStatus: String = ""
    @Published var duration: TimeInterval = 0

    var onSettingsChanged: ((RecordingStudioSettings) -> Void)?
    var onAddZoomAtPlayhead: (() -> Void)?
    var onSelectZoom: ((UUID, Bool, Bool) -> Void)?
    var onSelectAllZooms: (() -> Void)?
    var onClearZoomSelection: (() -> Void)?
    var onDeleteZoom: ((UUID) -> Void)?
    var onDeleteSelectedZooms: (() -> Void)?
    var onClearAllZooms: (() -> Void)?
    var onApplyScaleToAllZooms: ((Double) -> Void)?
    var onApplyScaleToSelectedZooms: ((Double) -> Void)?
    var onRunSmartPrivacy: (() -> Void)?
    var onSelectAnnotation: ((UUID) -> Void)?
    var onDeleteAnnotation: ((UUID) -> Void)?

    func mutateSettings(_ change: (inout RecordingStudioSettings) -> Void) {
        var copy = settings
        change(&copy)
        guard copy != settings else { return }
        settings = copy
        onSettingsChanged?(copy)
    }
}

struct RecordingStudioInspectorView: View {
    @ObservedObject var model: RecordingStudioInspectorModel
    let isDark: Bool

    var body: some View {
        VStack(spacing: 0) {
            tabBar
                .padding(.horizontal, 10)
                .padding(.top, 10)
                .padding(.bottom, 8)

            Divider()
                .opacity(isDark ? 0.14 : 0.10)

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 14) {
                    switch model.selectedTab {
                    case .frame: frameSection
                    case .zoom: zoomSection
                    case .annotate: annotateSection
                    case .audio: audioSection
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            }
            .frame(maxHeight: .infinity, alignment: .top)
        }
        .frame(minWidth: 256, maxWidth: 256, maxHeight: .infinity, alignment: .top)
    }

    // MARK: - 顶部 4 标签切换条

    private var tabBar: some View {
        HStack(spacing: 4) {
            ForEach(RecordingStudioInspectorTab.allCases) { tab in
                let active = model.selectedTab == tab
                Button {
                    model.selectedTab = tab
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: tab.symbol)
                            .font(.system(size: 10.5, weight: .semibold))
                        Text(tab.title)
                            .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                    }
                    .foregroundColor(active ? .white : (isDark ? Color.white.opacity(0.75) : Color.primary.opacity(0.75)))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(active
                                  ? Color(red: 0.14, green: 0.45, blue: 0.96)
                                  : Color.clear)
                    )
                }
                .buttonStyle(.plain)
            }
        }
        .padding(3)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(isDark ? Color.white.opacity(0.06) : Color.black.opacity(0.05))
        )
    }

    // MARK: - Tab 1: 画框

    private var frameSection: some View {
        VStack(alignment: .leading, spacing: 14) {
            sectionHeader("一键成片预设")
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 6), GridItem(.flexible(), spacing: 6)], spacing: 6) {
                ForEach(RecordingStudioPreset.allCases, id: \.self) { preset in
                    Button {
                        model.mutateSettings { $0.apply(preset: preset) }
                    } label: {
                        Text(preset.title)
                            .font(.system(size: 11.5, weight: .medium))
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 6)
                            .background(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .fill(isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.05))
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .stroke(isDark ? Color.white.opacity(0.12) : Color.black.opacity(0.08), lineWidth: 0.8)
                            )
                    }
                    .buttonStyle(.plain)
                }
            }

            sectionHeader("背景材质")
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 8) {
                ForEach(RecordingStudioBackdrop.allCases, id: \.self) { backdrop in
                    let selected = model.settings.backdrop == backdrop && !model.settings.isVideoIdentity
                    Button {
                        model.mutateSettings { s in
                            s.backdrop = backdrop
                            if s.padding < 0.01 { s.padding = 0.08 }
                            if s.cornerRadius < 1 { s.cornerRadius = 14 }
                            if s.shadowIntensity < 0.05 { s.shadowIntensity = 0.55 }
                        }
                    } label: {
                        VStack(spacing: 4) {
                            ZStack {
                                RoundedRectangle(cornerRadius: 9, style: .continuous)
                                    .fill(backdropGradient(backdrop))
                                    .frame(height: 32)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 9, style: .continuous)
                                            .stroke(selected ? Color.accentColor : Color.white.opacity(0.20), lineWidth: selected ? 2 : 0.8)
                                    )
                                if backdrop == .blurSelf {
                                    Image(systemName: "aqi.medium")
                                        .font(.system(size: 12, weight: .semibold))
                                        .foregroundColor(.white.opacity(0.9))
                                } else if selected {
                                    Image(systemName: "checkmark")
                                        .font(.system(size: 11, weight: .bold))
                                        .foregroundColor(backdrop == .paper ? .black : .white)
                                }
                            }
                            Text(backdrop.title)
                                .font(.system(size: 10))
                                .foregroundColor(.secondary)
                                .lineLimit(1)
                        }
                    }
                    .buttonStyle(.plain)
                }
            }

            sectionHeader("画框细节")
            sliderRow(
                title: "留白边距",
                valueText: "\(Int((model.settings.padding * 100).rounded()))%",
                value: Binding(
                    get: { model.settings.padding },
                    set: { val in model.mutateSettings { $0.padding = val } }
                ),
                range: 0...0.22
            )
            sliderRow(
                title: "画面圆角",
                valueText: "\(Int(model.settings.cornerRadius.rounded())) px",
                value: Binding(
                    get: { model.settings.cornerRadius },
                    set: { val in model.mutateSettings { $0.cornerRadius = val } }
                ),
                range: 0...32
            )
            sliderRow(
                title: "柔和阴影",
                valueText: "\(Int((model.settings.shadowIntensity * 100).rounded()))%",
                value: Binding(
                    get: { model.settings.shadowIntensity },
                    set: { val in model.mutateSettings { $0.shadowIntensity = val } }
                ),
                range: 0...1
            )
        }
    }

    // MARK: - Tab 2: 缩放

    private var zoomSection: some View {
        let allSelected = !model.settings.zoomSegments.isEmpty
            && model.selectedZoomIDs.count == model.settings.zoomSegments.count
        let selectedSegments = model.settings.zoomSegments.filter { model.selectedZoomIDs.contains($0.id) }
        let indigo = Color(red: 0.39, green: 0.40, blue: 0.95)

        return VStack(alignment: .leading, spacing: 11) {
            toggleCard(
                title: "自动缩放镜头",
                subtitle: "跟随点击关键帧平滑推拉",
                isOn: Binding(
                    get: { model.settings.autoZoomEnabled },
                    set: { val in model.mutateSettings { $0.autoZoomEnabled = val } }
                )
            )
            toggleCard(
                title: "过渡动态模糊",
                subtitle: "镜头推拉过程叠加轻度动感模糊",
                isOn: Binding(
                    get: { model.settings.motionBlurEnabled },
                    set: { val in model.mutateSettings { $0.motionBlurEnabled = val } }
                )
            )

            // 全局缩放样式卡片（一键调整全部镜头倍率、推镜风格与过渡速度）
            VStack(alignment: .leading, spacing: 9) {
                HStack {
                    Text("全局缩放样式")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(.secondary)
                    Spacer()
                    if !model.settings.zoomSegments.isEmpty {
                        Button {
                            model.onApplyScaleToAllZooms?(model.settings.defaultZoomScale)
                        } label: {
                            Text("应用到全部")
                                .font(.system(size: 10, weight: .semibold))
                                .padding(.horizontal, 7)
                                .padding(.vertical, 3)
                                .foregroundColor(.white)
                                .background(Capsule().fill(indigo))
                        }
                        .buttonStyle(.plain)
                        .help("将当前全局倍率一次性应用到全部 \(model.settings.zoomSegments.count) 个缩放段")
                    }
                }

                sliderRow(
                    title: "全局倍率",
                    valueText: String(format: "%.2f×", model.settings.defaultZoomScale),
                    value: Binding(
                        get: { model.settings.defaultZoomScale },
                        set: { val in
                            model.mutateSettings { s in
                                s.defaultZoomScale = val
                                // 若已全选，拖动全局倍率同步实时更新全部镜头
                                if !s.zoomSegments.isEmpty && model.selectedZoomIDs.count == s.zoomSegments.count {
                                    for i in s.zoomSegments.indices {
                                        s.zoomSegments[i].scale = val
                                    }
                                    s.autoZoomEnabled = true
                                }
                            }
                        }
                    ),
                    range: 1.2...2.6
                )

                VStack(alignment: .leading, spacing: 4) {
                    Text("推镜风格")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundColor(.secondary)
                    HStack(spacing: 4) {
                        ForEach(RecordingZoomEasing.allCases, id: \.self) { style in
                            let active = model.settings.zoomEasing == style
                            Button {
                                model.mutateSettings { $0.zoomEasing = style }
                            } label: {
                                Text(style.title)
                                    .font(.system(size: 10.5, weight: active ? .semibold : .medium))
                                    .frame(maxWidth: .infinity)
                                    .padding(.vertical, 5)
                                    .foregroundColor(active ? .white : .primary)
                                    .background(
                                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                                            .fill(active ? indigo : (isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.05)))
                                    )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    Text("过渡速度")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundColor(.secondary)
                    let speeds: [(String, TimeInterval)] = [("干脆", 0.22), ("标准", 0.38), ("电影", 0.56)]
                    HStack(spacing: 4) {
                        ForEach(speeds, id: \.0) { label, dur in
                            let active = abs(model.settings.zoomRampDuration - dur) < 0.05
                            Button {
                                model.mutateSettings { $0.zoomRampDuration = dur }
                            } label: {
                                Text(label)
                                    .font(.system(size: 10.5, weight: active ? .semibold : .medium))
                                    .frame(maxWidth: .infinity)
                                    .padding(.vertical, 5)
                                    .foregroundColor(active ? .white : .primary)
                                    .background(
                                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                                            .fill(active ? indigo : (isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.05)))
                                    )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .padding(9)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(isDark ? Color.white.opacity(0.05) : Color.black.opacity(0.035))
            )

            Button {
                model.onAddZoomAtPlayhead?()
            } label: {
                Label("在当前时刻加缩放点", systemImage: "plus.magnifyingglass")
                    .font(.system(size: 11.5, weight: .semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 7)
                    .foregroundColor(.white)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(indigo)
                    )
            }
            .buttonStyle(.plain)

            // 批量选中（>=2 段）或单选详情卡片
            if selectedSegments.count > 1 {
                let avgScale = selectedSegments.map(\.scale).reduce(0, +) / Double(selectedSegments.count)
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("已选中 \(selectedSegments.count) 个镜头")
                            .font(.system(size: 11, weight: .semibold))
                        Spacer()
                        Button {
                            model.onDeleteSelectedZooms?()
                        } label: {
                            HStack(spacing: 3) {
                                Image(systemName: "trash")
                                    .font(.system(size: 10))
                                Text("删除所选")
                                    .font(.system(size: 10.5, weight: .semibold))
                            }
                            .foregroundColor(.red)
                        }
                        .buttonStyle(.plain)
                        .help("删除全部所选缩放段（⌫）")
                    }

                    sliderRow(
                        title: "批量放大倍率",
                        valueText: String(format: "%.2f×", avgScale),
                        value: Binding(
                            get: { avgScale },
                            set: { val in model.onApplyScaleToSelectedZooms?(val) }
                        ),
                        range: 1.2...2.6
                    )

                    Text("按 ⌫ / Delete 可直接删除所选缩放段，⌘Z 撤销")
                        .font(.system(size: 10))
                        .foregroundColor(.secondary.opacity(0.85))
                }
                .padding(9)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(indigo.opacity(isDark ? 0.18 : 0.10))
                )
            } else if let seg = selectedSegments.first ?? model.selectedZoomID.flatMap({ id in model.settings.zoomSegments.first(where: { $0.id == id }) }) {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("当前选中镜头")
                            .font(.system(size: 11, weight: .semibold))
                        Spacer()
                        Button {
                            model.onDeleteZoom?(seg.id)
                        } label: {
                            Image(systemName: "trash")
                                .font(.system(size: 11))
                                .foregroundColor(.red)
                        }
                        .buttonStyle(.plain)
                        .help("删除该缩放段（⌫）")
                    }

                    sliderRow(
                        title: "放大倍率",
                        valueText: String(format: "%.2f×", seg.scale),
                        value: Binding(
                            get: { seg.scale },
                            set: { val in
                                model.mutateSettings { s in
                                    if let i = s.zoomSegments.firstIndex(where: { $0.id == seg.id }) {
                                        s.zoomSegments[i].scale = val
                                        s.autoZoomEnabled = true
                                    }
                                }
                            }
                        ),
                        range: 1.2...2.6
                    )

                    HStack {
                        Label(
                            String(format: "焦点 %.0f%%, %.0f%%", seg.focusX * 100, seg.focusY * 100),
                            systemImage: "scope"
                        )
                        .font(.system(size: 10.5))
                        .foregroundColor(.secondary)
                        Spacer()
                        Text(String(format: "%.1fs–%.1fs", seg.start, seg.end))
                            .font(.system(size: 10.5).monospacedDigit())
                            .foregroundColor(.secondary)
                    }
                    Text("点击画面重设焦点 · ⌫ 删除 · ⌘A 全选")
                        .font(.system(size: 10))
                        .foregroundColor(.secondary.opacity(0.85))
                }
                .padding(9)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(indigo.opacity(isDark ? 0.16 : 0.09))
                )
            }

            if !model.settings.zoomSegments.isEmpty {
                HStack(spacing: 6) {
                    sectionHeader("镜头关键帧 (\(model.settings.zoomSegments.count))")
                    Spacer()
                    Button {
                        if allSelected { model.onClearZoomSelection?() }
                        else { model.onSelectAllZooms?() }
                    } label: {
                        Text(allSelected ? "取消全选" : "全选")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundColor(indigo)
                    }
                    .buttonStyle(.plain)

                    Button {
                        model.onClearAllZooms?()
                    } label: {
                        Text("清空")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundColor(.red.opacity(0.85))
                    }
                    .buttonStyle(.plain)
                }

                VStack(spacing: 5) {
                    ForEach(model.settings.zoomSegments) { seg in
                        let active = model.selectedZoomIDs.contains(seg.id) || model.selectedZoomID == seg.id
                        HStack(spacing: 6) {
                            Image(systemName: active ? "checkmark.circle.fill" : "viewfinder")
                                .font(.system(size: 10.5))
                                .foregroundColor(indigo)
                            Text(String(format: "%.1f× · %@", seg.scale, seg.label))
                                .font(.system(size: 11, weight: active ? .semibold : .regular))
                                .lineLimit(1)
                            Spacer()
                            Text(String(format: "%.1fs", seg.start))
                                .font(.system(size: 10).monospacedDigit())
                                .foregroundColor(.secondary)
                            Button {
                                model.onDeleteZoom?(seg.id)
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .font(.system(size: 11))
                                    .foregroundColor(.secondary.opacity(0.75))
                            }
                            .buttonStyle(.plain)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .background(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .fill(active
                                      ? indigo.opacity(0.22)
                                      : (isDark ? Color.white.opacity(0.05) : Color.black.opacity(0.035)))
                        )
                        .contentShape(Rectangle())
                        .onTapGesture {
                            let flags = NSEvent.modifierFlags
                            model.onSelectZoom?(seg.id, flags.contains(.command), flags.contains(.shift))
                        }
                    }
                }
            }
        }
    }

    // MARK: - Tab 3: 标注与智能脱敏

    private var annotateSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Image(systemName: "shield.lefthalf.filled")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(.orange)
                    Text("本地智能隐私脱敏")
                        .font(.system(size: 12, weight: .semibold))
                }
                Text("本地抽帧识别手机号、邮箱、Token、密钥与人脸，自动生成按时段遮罩。")
                    .font(.system(size: 10.5))
                    .foregroundColor(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                Button {
                    model.onRunSmartPrivacy?()
                } label: {
                    HStack(spacing: 6) {
                        if model.isScanningPrivacy {
                            ProgressView()
                                .controlSize(.small)
                        } else {
                            Image(systemName: "sparkles")
                                .font(.system(size: 11.5, weight: .semibold))
                        }
                        Text(model.isScanningPrivacy ? "正在本地扫描…" : "一键扫描敏感信息")
                            .font(.system(size: 11.5, weight: .semibold))
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 7)
                    .foregroundColor(.white)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(Color.orange)
                    )
                }
                .buttonStyle(.plain)
                .disabled(model.isScanningPrivacy)

                if !model.privacyScanStatus.isEmpty {
                    Text(model.privacyScanStatus)
                        .font(.system(size: 10.5))
                        .foregroundColor(.secondary)
                }
            }
            .padding(10)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(isDark ? Color.white.opacity(0.05) : Color.black.opacity(0.035))
            )

            sectionHeader("时间轴标注 (\(model.annotations.count))")
            if model.annotations.isEmpty {
                Text("在顶部工具条选择箭头、方框、文字或打码，在画面上拖动即可添加时段标注。")
                    .font(.system(size: 10.5))
                    .foregroundColor(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                VStack(spacing: 5) {
                    ForEach(model.annotations) { item in
                        let active = model.selectedAnnotationID == item.id
                        HStack(spacing: 6) {
                            Image(systemName: item.kind == .mask ? "shield.fill" : "pencil.tip")
                                .font(.system(size: 10.5))
                                .foregroundColor(item.kind == .mask ? .orange : .accentColor)
                            Text(item.text.isEmpty ? item.kind.title : "\(item.kind.title) · \(item.text)")
                                .font(.system(size: 11, weight: active ? .semibold : .regular))
                                .lineLimit(1)
                            Spacer()
                            Text(String(format: "%.1f–%.1fs", item.range.start, item.range.end))
                                .font(.system(size: 10).monospacedDigit())
                                .foregroundColor(.secondary)
                            Button {
                                model.onDeleteAnnotation?(item.id)
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .font(.system(size: 11))
                                    .foregroundColor(.secondary)
                            }
                            .buttonStyle(.plain)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .background(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .fill(active
                                      ? Color.accentColor.opacity(0.20)
                                      : (isDark ? Color.white.opacity(0.05) : Color.black.opacity(0.035)))
                        )
                        .contentShape(Rectangle())
                        .onTapGesture { model.onSelectAnnotation?(item.id) }
                    }
                }
            }
        }
    }

    // MARK: - Tab 4: 音频后期

    private var audioSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 6) {
                Circle()
                    .fill(model.hasAudioTrack ? Color.green : Color.secondary.opacity(0.5))
                    .frame(width: 7, height: 7)
                Text(model.hasAudioTrack ? "已检测到录屏音轨" : "此录屏无音频轨道")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundColor(.secondary)
            }

            toggleCard(
                title: "导出静音",
                subtitle: "导出 MP4 时移除全部音轨",
                isOn: Binding(
                    get: { model.settings.audio.isMuted },
                    set: { val in model.mutateSettings { $0.audio.isMuted = val } }
                )
            )
            .disabled(!model.hasAudioTrack)
            .opacity(model.hasAudioTrack ? 1 : 0.55)

            sliderRow(
                title: "主音量增益",
                valueText: "\(model.settings.audio.volumePercent)%",
                value: Binding(
                    get: { Double(model.settings.audio.volumePercent) },
                    set: { val in model.mutateSettings { $0.audio.volumePercent = Int(val.rounded()) } }
                ),
                range: 0...200
            )
            .disabled(!model.hasAudioTrack || model.settings.audio.isMuted)
            .opacity((model.hasAudioTrack && !model.settings.audio.isMuted) ? 1 : 0.45)

            toggleCard(
                title: "立体声转单声道",
                subtitle: "修复单侧麦克风偏声道问题",
                isOn: Binding(
                    get: { model.settings.audio.convertToMono },
                    set: { val in model.mutateSettings { $0.audio.convertToMono = val } }
                )
            )
            .disabled(!model.hasAudioTrack || model.settings.audio.isMuted)
            .opacity((model.hasAudioTrack && !model.settings.audio.isMuted) ? 1 : 0.45)
        }
    }

    // MARK: - 辅助组件

    private func sectionHeader(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 11, weight: .semibold))
            .foregroundColor(.secondary)
    }

    private func sliderRow(title: String, valueText: String, value: Binding<Double>, range: ClosedRange<Double>) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title)
                    .font(.system(size: 11.5, weight: .medium))
                Spacer()
                Text(valueText)
                    .font(.system(size: 11).monospacedDigit())
                    .foregroundColor(.secondary)
            }
            Slider(value: value, in: range)
                .controlSize(.small)
        }
    }

    private func toggleCard(title: String, subtitle: String, isOn: Binding<Bool>) -> some View {
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 11.5, weight: .medium))
                Text(subtitle)
                    .font(.system(size: 10))
                    .foregroundColor(.secondary)
            }
            Spacer()
            Toggle("", isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .background(
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(isDark ? Color.white.opacity(0.05) : Color.black.opacity(0.035))
        )
    }

    private func backdropGradient(_ backdrop: RecordingStudioBackdrop) -> LinearGradient {
        let stops = backdrop.gradientColors.map {
            Color(red: $0.red, green: $0.green, blue: $0.blue)
        }
        return LinearGradient(colors: stops, startPoint: .topLeading, endPoint: .bottomTrailing)
    }
}
