import AppKit
import Combine
import TapSnapIcons
import TapSnapTheme
import TapSnapUI
import SwiftUI

/// 录制控制条的状态。
@MainActor
final class RecordControlBarModel: ObservableObject {
    @Published var isPaused = false
    @Published var elapsed: TimeInterval = 0
    @Published var isBusy = true
    @Published var isFinishing = false
    @Published var busyText = "正在开始…"
    @Published private(set) var isCompact = false {
        didSet { panel?.ignoresMouseEvents = isCompact }
    }
    static let compactSize = CGSize(width: 88, height: 30)

    var onPauseToggle: (() -> Void)?
    var onRestart: (() -> Void)?
    var onFinish: (() -> Void)?
    var onCancel: (() -> Void)?

    private var timer: Timer?
    weak var panel: NSPanel?
    private var lastInteraction: TimeInterval = 0
    private var hoverBegan: TimeInterval?
    private var restingPointer: CGPoint?

    func startTimer(elapsed: @escaping @MainActor () -> TimeInterval) {
        stopTimer()
        let timer = Timer(timeInterval: 0.2, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.elapsed = elapsed()
                self?.updateVisibility(pointer: NSEvent.mouseLocation, mouseDown: NSEvent.pressedMouseButtons != 0)
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func stopTimer() {
        timer?.invalidate()
        timer = nil
        showControls()
    }

    func showControls() {
        lastInteraction = elapsed
        hoverBegan = nil
        restingPointer = NSEvent.mouseLocation
        isCompact = false
    }

    func updateVisibility(pointer: CGPoint, mouseDown: Bool) {
        guard let panel else { return }
        // 点击开始或继续后，停在原处的指针不应让控制条一直显示。
        if pointer != restingPointer { restingPointer = nil }
        let frame = panel.frame
        let target = isCompact ? CGRect(x: frame.midX - Self.compactSize.width / 2,
                                        y: frame.midY - Self.compactSize.height / 2,
                                        width: Self.compactSize.width, height: Self.compactSize.height) : frame
        let near = restingPointer == nil && target.insetBy(dx: -8, dy: -8).contains(pointer)
        if !near || mouseDown { hoverBegan = nil }
        else if hoverBegan == nil { hoverBegan = elapsed }
        // 短暂经过和拖动穿过计时条时，让鼠标继续操作下方应用。
        let hovering = hoverBegan.map { elapsed - $0 >= 0.2 } ?? false
        if isPaused || isBusy || (near && (!isCompact || hovering)) {
            lastInteraction = elapsed
        }
        let compact = elapsed - lastInteraction >= 1.5
        if isCompact != compact { isCompact = compact }
    }

    var elapsedText: String {
        let total = Int(elapsed)
        return String(format: "%02d:%02d", total / 60, total % 60)
    }
}

/// 录制中的悬浮控制条。
struct RecordControlBarView: View {
    @ObservedObject var model: RecordControlBarModel
    var theme: Theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: theme.metrics.radiusLG, style: .continuous)
        HStack(spacing: 10) {
            Circle()
                .fill(theme.token(.destructive))
                .frame(width: 8, height: 8)
                .overlay(
                    Circle()
                        .stroke(theme.token(.destructive).opacity(0.35), lineWidth: 3)
                        .scaleEffect(model.isPaused ? 1 : 1.9)
                )
                .opacity(model.isPaused ? 0.4 : 1)
                .animation(Interaction.toggle, value: model.isPaused)

            Text(model.isBusy ? model.busyText : model.elapsedText)
                .font(.system(size: 13, weight: .medium).monospacedDigit())
                .foregroundStyle(theme.token(.foreground))

            if !model.isCompact {
                Rectangle()
                    .fill(theme.token(.border))
                    .frame(width: 1, height: 16)

                IconButton(icon: model.isPaused ? .confirm : .record, theme: theme, isEnabled: !model.isBusy) {
                    model.onPauseToggle?()
                }
                .help(model.isPaused ? "继续录制" : "暂停录制")
                IconButton(icon: .restart, theme: theme, isEnabled: !model.isBusy) {
                    model.onRestart?()
                }
                .help("重新录制 · 清空本次录制，从当前选区重新开始")
                IconButton(icon: .close, theme: theme, isEnabled: !model.isFinishing) { model.onCancel?() }
                    .help("取消录制")

                SnapButton("完成", theme: theme, variant: .primary, size: .sm) {
                    model.onFinish?()
                }
                .disabled(model.isBusy)
            }
        }
        .padding(.horizontal, 10)
        .frame(width: model.isCompact ? RecordControlBarModel.compactSize.width : nil,
               height: model.isCompact ? RecordControlBarModel.compactSize.height : 44)
        .background(theme.token(.popover), in: shape)
        .clipShape(shape)
        .overlay {
            shape.strokeBorder(theme.token(.border), lineWidth: 1)
        }
    }
}
