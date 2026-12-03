import Combine
import Foundation
import ServiceManagement
import TapSnapCore

/// 开机自动启动状态（以 macOS 系统登录项状态为准）。
public enum LaunchAtLoginStatus: Equatable, Sendable {
    /// 已在系统中启用。
    case enabled
    /// 未注册。
    case notRegistered
    /// 已注册，但需用户在「系统设置 › 通用 › 登录项」中手动允许。
    case requiresApproval
    /// 当前以非 `.app` 形态运行（例如 `swift run`）或系统不可用。
    case unavailable
}

public enum LaunchAtLoginError: LocalizedError, Equatable {
    case unavailable

    public var errorDescription: String? {
        switch self {
        case .unavailable:
            return "请从 TapSnap.app 启动后再开启开机自动启动"
        }
    }
}

/// 便于单元测试替换的系统登录项后端。
public protocol LaunchAtLoginBackend {
    var status: LaunchAtLoginStatus { get }
    func register() throws
    func unregister() throws
    func openSystemSettingsLoginItems()
}

/// 基于 macOS 13+ `SMAppService.mainApp` 的原生实现。
public struct SystemLaunchAtLoginBackend: LaunchAtLoginBackend {
    private let isBundledApp: () -> Bool

    public init(isBundledApp: @escaping () -> Bool = {
        Bundle.main.bundleURL.pathExtension.lowercased() == "app"
    }) {
        self.isBundledApp = isBundledApp
    }

    public var status: LaunchAtLoginStatus {
        guard isBundledApp() else { return .unavailable }
        return Self.map(SMAppService.mainApp.status)
    }

    public func register() throws {
        guard isBundledApp() else { throw LaunchAtLoginError.unavailable }
        try SMAppService.mainApp.register()
    }

    public func unregister() throws {
        guard isBundledApp() else { throw LaunchAtLoginError.unavailable }
        try SMAppService.mainApp.unregister()
    }

    public func openSystemSettingsLoginItems() {
        SMAppService.openSystemSettingsLoginItems()
    }

    public static func map(_ status: SMAppService.Status) -> LaunchAtLoginStatus {
        switch status {
        case .enabled:
            return .enabled
        case .notRegistered:
            return .notRegistered
        case .requiresApproval:
            return .requiresApproval
        case .notFound:
            return .unavailable
        @unknown default:
            return .notRegistered
        }
    }
}

/// macOS 开机自动启动控制器。
///
/// 始终以系统 `SMAppService.mainApp.status` 为真实来源，用户在「系统设置 › 登录项」
/// 手动关闭后，应用内开关与菜单栏勾选状态会自动同步。
@MainActor
public final class LaunchAtLogin: ObservableObject {
    public static let shared = LaunchAtLogin()

    private let backend: LaunchAtLoginBackend
    @Published public private(set) var status: LaunchAtLoginStatus

    public init(backend: LaunchAtLoginBackend = SystemLaunchAtLoginBackend()) {
        self.backend = backend
        self.status = backend.status
    }

    /// 开关显示状态：`.requiresApproval` 期间仍保持开启态，方便用户继续前往授权或主动关闭。
    public var isEnabled: Bool {
        status == .enabled || status == .requiresApproval
    }

    public var requiresApproval: Bool {
        status == .requiresApproval
    }

    public var isAvailable: Bool {
        status != .unavailable
    }

    /// 从系统重新同步登录项状态。
    public func refresh() {
        let latest = backend.status
        if latest != status {
            status = latest
        }
    }

    /// 开启或关闭开机自动启动，并返回最新的系统状态。
    @discardableResult
    public func setEnabled(_ enabled: Bool) -> Result<LaunchAtLoginStatus, Error> {
        do {
            if enabled {
                try backend.register()
            } else {
                try backend.unregister()
            }
            let updated = backend.status
            status = updated
            Log.shared.info("开机自动启动已更新：requested=\(enabled), status=\(updated)")
            return .success(updated)
        } catch {
            status = backend.status
            Log.shared.warn("更新开机自动启动失败（requested=\(enabled)）：\(error)")
            return .failure(error)
        }
    }

    /// 跳转到「系统设置 › 通用 › 登录项」。
    public func openSystemSettings() {
        backend.openSystemSettingsLoginItems()
    }
}
