import SwiftUI
import TapSnapActionsBar
import TapSnapConfig
import TapSnapIcons
import TapSnapTheme
import TapSnapUI

struct SelectionToolbarSettings: View {
    let theme: Theme
    let style: ActionsBarStyle
    let save: ([String]?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var pinned: [ActionKind]?

    init(
        theme: Theme,
        style: ActionsBarStyle = .liquidGlass,
        identifiers: [String]?,
        save: @escaping ([String]?) -> Void
    ) {
        self.theme = theme
        self.style = style
        self.save = save
        _pinned = State(initialValue: SelectionToolbar.pinnedActions(from: identifiers))
    }

    var body: some View {
        let preview = SelectionToolbar.layout(
            availableWidth: 428,
            pinned: pinned,
            style: style,
            isExpanded: false
        )
        let actions = pinned ?? (preview.annotationTools + preview.outputActions)
        let available = SelectionToolbar.availableActions.filter { !actions.contains($0) }

        VStack(alignment: .leading, spacing: 14) {
            Text("自定义框选工具栏").font(.headline)
            ActionsBarView(
                theme: theme,
                style: style,
                presentation: .floating,
                resolvedLayout: preview,
                showsHistory: false,
                showsToolTips: false,
                confirmationTitle: "复制 ⏎",
                onSelect: { _ in }
            )
            .frame(maxWidth: .infinity)
            .padding(.vertical, 6)
            .allowsHitTesting(false)
            .accessibilityHidden(true)

            HStack {
                Text("常用按钮").font(.subheadline.weight(.semibold))
                Spacer()
                Menu("添加按钮") {
                    ForEach(available, id: \.self) { action in
                        Button { pinned = [action] + actions } label: {
                            Label(action.title, systemImage: action.icon.systemName)
                        }
                    }
                }
                .fixedSize()
                .disabled(available.isEmpty)
            }
            ScrollView {
                VStack(spacing: 0) {
                    if actions.isEmpty {
                        Text("常用按钮已全部收起")
                            .foregroundStyle(theme.token(.mutedForeground))
                            .padding(12)
                    }
                    ForEach(Array(actions.enumerated()), id: \.element) { index, action in
                        if index > 0 { SnapRowDivider(theme: theme) }
                        HStack(spacing: 10) {
                            IconView(icon: action.icon, size: 14, color: theme.token(.mutedForeground))
                                .accessibilityHidden(true)
                            Text(action.title)
                            Spacer()
                            Button { move(actions, from: index, by: -1) } label: {
                                Label("向上移动\(action.title)", systemImage: "chevron.up")
                            }
                            .disabled(index == 0)
                            .help("往左移")
                            Button { move(actions, from: index, by: 1) } label: {
                                Label("向下移动\(action.title)", systemImage: "chevron.down")
                            }
                            .disabled(index == actions.count - 1)
                            .help("往右移")
                            Button { pinned = actions.filter { $0 != action } } label: {
                                Label("将\(action.title)移入更多", systemImage: "minus.circle")
                            }
                            .help("移入更多")
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .padding(.horizontal, 12)
                        .frame(height: theme.metrics.rowHeight)
                    }
                }
                .frame(maxWidth: .infinity)
            }
            .frame(height: 185)
            .senCardStyle(theme: theme)

            HStack {
                SnapButton("恢复默认布局", theme: theme, variant: .ghost, size: .sm, isEnabled: pinned != nil) {
                    pinned = nil
                }
                Spacer()
                SnapButton("取消", theme: theme, variant: .outline, size: .sm) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                SnapButton("保存", theme: theme, variant: .primary, size: .sm) {
                    save(pinned?.map(\.rawValue))
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 468)
        .foregroundStyle(theme.token(.foreground))
        .background(theme.token(.background))
    }

    private func move(_ actions: [ActionKind], from index: Int, by offset: Int) {
        var reordered = actions
        reordered.swapAt(index, index + offset)
        pinned = reordered
    }
}
