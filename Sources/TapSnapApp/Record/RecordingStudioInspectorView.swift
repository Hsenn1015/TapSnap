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
    @Published var annotations: [RecordingAnnotation] = []
    @Published var selectedAnnotationID: UUID?
    @Published var hasAudioTrack: Bool = false
    @Published var isScanningPrivacy: Bool = false
    @Published var privacyScanStatus: String = ""
    @Published var duration: TimeInterval = 0

    var onSettingsChanged: ((RecordingStudioSettings) -> Void)?
    var onAddZoomAtPlayhead: (() -> Void)?
    var onSelectZoom: ((UUID) -> Void)?
    var onDeleteZoom: ((UUID) -> Void)?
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
            }
        }
        .frame(width: 256)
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
        VStack(alignment: .leading, spacing: 12) {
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

            sectionHeader("推镜风格")
            HStack(spacing: 4) {
                ForEach(RecordingZoomEasing.allCases, id: \.self) { style in
                    let active = model.settings.zoomEasing == style
                    Button {
                        model.mutateSettings { $0.zoomEasing = style }
                    } label: {
                        Text(style.title)
                            .font(.system(size: 11, weight: active ? .semibold : .medium))
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 6)
                            .foregroundColor(active ? .white : .primary)
                            .background(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .fill(active ? Color(red: 0.39, green: 0.40, blue: 0.95) : (isDark ? Color.white.opacity(0.08) : Color.black.opacity(0.05)))
                            )
                    }
                    .buttonStyle(.plain)
                }
            }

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
                            .fill(Color(red: 0.39, green: 0.40, blue: 0.95))
                    )
            }
            .buttonStyle(.plain)

            if let selectedID = model.selectedZoomID,
               let idx = model.settings.zoomSegments.firstIndex(where: { $0.id == selectedID }) {
                let seg = model.settings.zoomSegments[idx]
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
                        .help("删除该缩放段")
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
                    Text("提示：直接点击左侧画面可实时重设放大中心")
                        .font(.system(size: 10))
                        .foregroundColor(.secondary.opacity(0.85))
                }
                .padding(9)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Color(red: 0.39, green: 0.40, blue: 0.95).opacity(isDark ? 0.16 : 0.09))
                )
            }

            if !model.settings.zoomSegments.isEmpty {
                sectionHeader("镜头关键帧 (\(model.settings.zoomSegments.count))")
                VStack(spacing: 5) {
                    ForEach(model.settings.zoomSegments) { seg in
                        let active = model.selectedZoomID == seg.id
                        HStack(spacing: 6) {
                            Image(systemName: "viewfinder")
                                .font(.system(size: 10.5))
                                .foregroundColor(Color(red: 0.39, green: 0.40, blue: 0.95))
                            Text(String(format: "%.1f× · %@", seg.scale, seg.label))
                                .font(.system(size: 11, weight: active ? .semibold : .regular))
                                .lineLimit(1)
                            Spacer()
                            Text(String(format: "%.1fs", seg.start))
                                .font(.system(size: 10).monospacedDigit())
                                .foregroundColor(.secondary)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .background(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .fill(active
                                      ? Color(red: 0.39, green: 0.40, blue: 0.95).opacity(0.22)
                                      : (isDark ? Color.white.opacity(0.05) : Color.black.opacity(0.035)))
                        )
                        .contentShape(Rectangle())
                        .onTapGesture { model.onSelectZoom?(seg.id) }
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
