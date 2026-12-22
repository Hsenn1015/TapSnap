import AppKit
import Foundation
import ApplicationServices

/// 监测前台应用全屏状态；只读 AX/窗口几何，不要求新的辅助功能授权。
public final class WindowLayerMonitor {
    public struct Change: Sendable {
        public var applicationBundleID: String?
        public var isFullScreen: Bool
        public var timestamp: Date
    }

    public private(set) var isRunning = false
    public var onChange: ((Change) -> Void)?
    private var timer: Timer?
    private var observers: [NSObjectProtocol] = []
    private var previousApplication: String?
    private var previousFullScreen: Bool?

    public init() {}

    public func start() {
        guard !isRunning else { return }
        isRunning = true
        let center = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.didActivateApplicationNotification, NSWorkspace.activeSpaceDidChangeNotification] {
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in self?.refresh() })
        }
        let timer = Timer(timeInterval: 0.8, repeats: true) { [weak self] _ in self?.refresh() }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
        refresh()
    }

    public func stop() {
        timer?.invalidate()
        timer = nil
        observers.forEach(NSWorkspace.shared.notificationCenter.removeObserver)
        observers.removeAll()
        previousFullScreen = nil
        previousApplication = nil
        isRunning = false
    }

    public var isOtherAppFullScreen: Bool {
        guard let app = NSWorkspace.shared.frontmostApplication,
              app.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return false }
        if AXIsProcessTrusted() {
            let application = AXUIElementCreateApplication(app.processIdentifier)
            AXUIElementSetMessagingTimeout(application, 0.1)
            var focused: CFTypeRef?
            if AXUIElementCopyAttributeValue(application, kAXFocusedWindowAttribute as CFString, &focused) == .success,
               let focused, CFGetTypeID(focused) == AXUIElementGetTypeID() {
                var value: CFTypeRef?
                let window = unsafeBitCast(focused, to: AXUIElement.self)
                if AXUIElementCopyAttributeValue(window, "AXFullScreen" as CFString, &value) == .success,
                   let fullScreen = value as? Bool { return fullScreen }
            }
        }
        guard let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else { return false }
        let screens = NSScreen.screens.compactMap { screen -> CGRect? in
            guard let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { return nil }
            return CGDisplayBounds(id.uint32Value)
        }
        return windows.contains { window in
            guard (window[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == app.processIdentifier,
                  (window[kCGWindowLayer as String] as? NSNumber)?.intValue == 0,
                  ((window[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1) > 0,
                  let raw = window[kCGWindowBounds as String] as? [String: Any],
                  let bounds = CGRect(dictionaryRepresentation: raw as CFDictionary) else { return false }
            return Self.coversScreen(bounds, screens: screens)
        }
    }

    public static func coversScreen(_ bounds: CGRect, screens: [CGRect]) -> Bool {
        screens.contains { screen in
            abs(bounds.minX - screen.minX) <= 2 && abs(bounds.minY - screen.minY) <= 2
                && abs(bounds.width - screen.width) <= 2 && abs(bounds.height - screen.height) <= 2
        }
    }

    private func refresh() {
        guard isRunning else { return }
        let app = NSWorkspace.shared.frontmostApplication?.bundleIdentifier
        let fullScreen = isOtherAppFullScreen
        guard app != previousApplication || fullScreen != previousFullScreen else { return }
        previousApplication = app
        previousFullScreen = fullScreen
        onChange?(Change(applicationBundleID: app, isFullScreen: fullScreen, timestamp: Date()))
    }

    deinit { stop() }
}

/// 通过 `NSWindow.sharingType` 控制窗口是否允许被截屏或录屏捕获。
public enum ScreenCaptureProtection {
    @MainActor private static let trackedWindows = NSHashTable<NSWindow>.weakObjects()
    @MainActor private static let sharedSelectionControls = NSHashTable<NSWindow>.weakObjects()
    @MainActor private static let pinWindows = NSHashTable<NSWindow>.weakObjects()
    /// 记录曾经被设为 `.none` 的窗口：macOS WindowServer 会单向锁定此类窗口，
    /// 即使后续把 `sharingType` 改回 `.readOnly`，也需要重建窗口才能重新被截屏捕获。
    @MainActor private static let everProtectedWindows = NSHashTable<NSWindow>.weakObjects()
    @MainActor private static var pinSnapshotCount = 0
    @MainActor public private(set) static var allowsWindowCapture = false

    public static func protect(_ window: NSWindow) {
        window.sharingType = .none
        if Thread.isMainThread {
            MainActor.assumeIsolated { everProtectedWindows.add(window) }
        }
    }

    public static func unprotect(_ window: NSWindow) {
        window.sharingType = .readOnly
    }

    /// 远控可见的选区控件不随演示模式切换，TapSnap 自己抓屏时仍要排除。
    @MainActor public static func shareSelectionControls(_ window: NSWindow) {
        sharedSelectionControls.add(window)
        window.sharingType = .readOnly
    }

    /// 登记受保护窗口并按当前演示模式应用共享策略（须在主线程调用）。
    public static func apply(to window: NSWindow, isPin: Bool = false) {
        MainActor.assumeIsolated {
            trackedWindows.add(window)
            if isPin { pinWindows.add(window) }
            let capturable = allowsWindowCapture || (isPin && pinSnapshotCount > 0)
            window.sharingType = capturable ? .readOnly : .none
            if !capturable { everProtectedWindows.add(window) }
        }
    }

    /// 窗口是否曾被禁止截屏（因而需要在允许捕获前重建新窗口实例）。
    @MainActor public static func needsRebuildForCapture(_ window: NSWindow) -> Bool {
        window.sharingType == .none || everProtectedWindows.contains(window)
    }

    /// ScreenCaptureKit filters window IDs independently of the legacy sharing type.
    @MainActor public static func excludedWindowIDs(includingPins: Bool) -> [CGWindowID] {
        (trackedWindows.allObjects + sharedSelectionControls.allObjects).compactMap { window in
            guard window.isVisible, window.windowNumber > 0,
                  !includingPins || !pinWindows.contains(window) else { return nil }
            return CGWindowID(window.windowNumber)
        }
    }

    @MainActor public static func withCapturablePins<T>(_ capture: () async throws -> T) async rethrows -> T {
        pinSnapshotCount += 1
        if pinSnapshotCount == 1 {
            for window in pinWindows.allObjects { window.sharingType = .readOnly }
        }
        defer {
            pinSnapshotCount -= 1
            if pinSnapshotCount == 0 && !allowsWindowCapture {
                for window in pinWindows.allObjects {
                    window.sharingType = .none
                    everProtectedWindows.add(window)
                }
            }
        }
        return try await capture()
    }

    @MainActor public static var visiblePinWindowIDs: [CGWindowID] {
        pinWindows.allObjects.compactMap { $0.isVisible && $0.windowNumber > 0 ? CGWindowID($0.windowNumber) : nil }
    }

    /// 切换演示模式并实时刷新所有已打开的受保护窗口。
    @MainActor public static func setAllowsWindowCapture(_ allowed: Bool) {
        allowsWindowCapture = allowed
        for window in trackedWindows.allObjects {
            let capturable = allowed || (pinSnapshotCount > 0 && pinWindows.contains(window))
            window.sharingType = capturable ? .readOnly : .none
            if !capturable { everProtectedWindows.add(window) }
        }
    }
}
