import AppKit
import Foundation

/// 双击单个修饰键（⌘ / ⌥ / ⌃ / ⇧）的纯状态机判定，便于单元测试。
public final class DoubleTapModifierDetector {
    public enum Modifier: String, CaseIterable, Codable, Hashable, Sendable {
        case command, option, control, shift

        public var flag: NSEvent.ModifierFlags {
            switch self {
            case .command: return .command
            case .option: return .option
            case .control: return .control
            case .shift: return .shift
            }
        }
    }

    public static let maxPressDuration: TimeInterval = 0.32
    public static let maxTapInterval: TimeInterval = 0.40
    private static let relevantMask: NSEvent.ModifierFlags = [.command, .option, .control, .shift]

    public var target: Modifier? {
        didSet {
            if target != oldValue { reset() }
        }
    }

    private var isDown = false
    private var cleanPress = false
    private var pressDownTime: TimeInterval = 0
    private var lastTapUpTime: TimeInterval = -.infinity

    public init(target: Modifier? = nil) {
        self.target = target
    }

    public func reset() {
        isDown = false
        cleanPress = false
        pressDownTime = 0
        lastTapUpTime = -.infinity
    }

    /// 任何普通按键按下都会打断当前双击序列，防止 ⌘C/⌘V 等组合键误触发。
    public func handleKeyDown() {
        cleanPress = false
        lastTapUpTime = -.infinity
    }

    /// 处理修饰键标志位变化；完成一次干净的双击时返回 true。
    public func handleFlagsChanged(_ rawFlags: NSEvent.ModifierFlags, timestamp: TimeInterval) -> Bool {
        guard let target else { return false }
        let active = rawFlags.intersection(Self.relevantMask)
        let targetFlag = target.flag
        let targetPressed = active.contains(targetFlag)
        let otherPressed = !active.subtracting(targetFlag).isEmpty

        if otherPressed {
            if targetPressed { isDown = true }
            else { isDown = false }
            cleanPress = false
            lastTapUpTime = -.infinity
            return false
        }

        if targetPressed {
            guard !isDown else { return false }
            isDown = true
            cleanPress = true
            pressDownTime = timestamp
            return false
        }

        // target released with no other modifiers held
        guard isDown else { return false }
        isDown = false
        let wasClean = cleanPress && timestamp >= pressDownTime && (timestamp - pressDownTime) <= Self.maxPressDuration
        cleanPress = false

        guard wasClean else {
            lastTapUpTime = -.infinity
            return false
        }

        if lastTapUpTime.isFinite, timestamp >= lastTapUpTime, (timestamp - lastTapUpTime) <= Self.maxTapInterval {
            lastTapUpTime = -.infinity
            return true
        }

        lastTapUpTime = timestamp
        return false
    }
}

/// 监听全局与本地的修饰键双击事件（不阻断正常按键）。
public final class DoubleTapModifierMonitor {
    private let detector = DoubleTapModifierDetector()
    private var globalMonitor: Any?
    private var localMonitor: Any?
    private var onTrigger: (() -> Void)?

    public init() {}

    deinit { stop() }

    public func start(modifier: DoubleTapModifierDetector.Modifier, onTrigger: @escaping () -> Void) {
        stop()
        detector.target = modifier
        self.onTrigger = onTrigger
        let mask: NSEvent.EventTypeMask = [.flagsChanged, .keyDown]
        globalMonitor = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] event in
            self?.process(event)
        }
        localMonitor = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            self?.process(event)
            return event
        }
    }

    public func stop() {
        if let globalMonitor { NSEvent.removeMonitor(globalMonitor) }
        if let localMonitor { NSEvent.removeMonitor(localMonitor) }
        globalMonitor = nil
        localMonitor = nil
        onTrigger = nil
        detector.target = nil
        detector.reset()
    }

    private func process(_ event: NSEvent) {
        switch event.type {
        case .keyDown:
            detector.handleKeyDown()
        case .flagsChanged:
            if detector.handleFlagsChanged(event.modifierFlags, timestamp: event.timestamp) {
                let trigger = onTrigger
                DispatchQueue.main.async { trigger?() }
            }
        default:
            break
        }
    }
}
