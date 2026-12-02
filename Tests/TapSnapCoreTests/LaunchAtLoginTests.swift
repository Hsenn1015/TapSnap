import ServiceManagement
import XCTest
@testable import TapSnapSystem

@MainActor
final class LaunchAtLoginTests: XCTestCase {
    private final class MockBackend: LaunchAtLoginBackend {
        var status: LaunchAtLoginStatus
        var registerResult: LaunchAtLoginStatus = .enabled
        var unregisterResult: LaunchAtLoginStatus = .notRegistered
        var registerError: Error?
        var unregisterError: Error?
        var registerCalls = 0
        var unregisterCalls = 0
        var openSettingsCalls = 0

        init(status: LaunchAtLoginStatus) {
            self.status = status
        }

        func register() throws {
            registerCalls += 1
            if let registerError { throw registerError }
            status = registerResult
        }

        func unregister() throws {
            unregisterCalls += 1
            if let unregisterError { throw unregisterError }
            status = unregisterResult
        }

        func openSystemSettingsLoginItems() {
            openSettingsCalls += 1
        }
    }

    private struct StubError: LocalizedError {
        var errorDescription: String? { "system rejected registration" }
    }

    func testEnableAndDisableFlowUpdatesSystemBackedStatus() {
        let backend = MockBackend(status: .notRegistered)
        let controller = LaunchAtLogin(backend: backend)

        XCTAssertFalse(controller.isEnabled)
        XCTAssertTrue(controller.isAvailable)
        XCTAssertFalse(controller.requiresApproval)

        let enabled = controller.setEnabled(true)
        XCTAssertEqual(try? enabled.get(), .enabled)
        XCTAssertEqual(backend.registerCalls, 1)
        XCTAssertTrue(controller.isEnabled)
        XCTAssertEqual(controller.status, .enabled)

        let disabled = controller.setEnabled(false)
        XCTAssertEqual(try? disabled.get(), .notRegistered)
        XCTAssertEqual(backend.unregisterCalls, 1)
        XCTAssertFalse(controller.isEnabled)
        XCTAssertEqual(controller.status, .notRegistered)
    }

    func testRequiresApprovalStaysEnabledUntilApprovedOrTurnedOffAndOpensSystemSettings() {
        let backend = MockBackend(status: .notRegistered)
        backend.registerResult = .requiresApproval
        let controller = LaunchAtLogin(backend: backend)

        let result = controller.setEnabled(true)
        XCTAssertEqual(try? result.get(), .requiresApproval)
        XCTAssertTrue(controller.isEnabled)
        XCTAssertTrue(controller.requiresApproval)

        controller.openSystemSettings()
        XCTAssertEqual(backend.openSettingsCalls, 1)

        // 用户在系统设置中批准后，回到应用刷新状态应立即变为 .enabled。
        backend.status = .enabled
        controller.refresh()
        XCTAssertEqual(controller.status, .enabled)
        XCTAssertFalse(controller.requiresApproval)

        // 用户在系统设置中手动关闭后，刷新状态应同步回 .notRegistered。
        backend.status = .notRegistered
        controller.refresh()
        XCTAssertEqual(controller.status, .notRegistered)
        XCTAssertFalse(controller.isEnabled)
    }

    func testRegistrationErrorPreservesActualSystemStatus() {
        let backend = MockBackend(status: .notRegistered)
        backend.registerError = StubError()
        let controller = LaunchAtLogin(backend: backend)

        let result = controller.setEnabled(true)
        if case .success = result {
            XCTFail("Expected registration failure")
        }
        XCTAssertEqual(controller.status, .notRegistered)
        XCTAssertFalse(controller.isEnabled)
    }

    func testUnbundledProcessReportsUnavailableAndThrowsOnRegister() {
        let backend = SystemLaunchAtLoginBackend(isBundledApp: { false })
        let controller = LaunchAtLogin(backend: backend)

        XCTAssertEqual(controller.status, .unavailable)
        XCTAssertFalse(controller.isAvailable)
        XCTAssertFalse(controller.isEnabled)

        let result = controller.setEnabled(true)
        switch result {
        case .success:
            XCTFail("Expected .unavailable error for non-.app bundle")
        case .failure(let error):
            XCTAssertEqual(error as? LaunchAtLoginError, .unavailable)
        }
        XCTAssertEqual(controller.status, .unavailable)
    }

    func testSMAppServiceStatusMapping() {
        XCTAssertEqual(SystemLaunchAtLoginBackend.map(.enabled), .enabled)
        XCTAssertEqual(SystemLaunchAtLoginBackend.map(.notRegistered), .notRegistered)
        XCTAssertEqual(SystemLaunchAtLoginBackend.map(.requiresApproval), .requiresApproval)
        XCTAssertEqual(SystemLaunchAtLoginBackend.map(.notFound), .unavailable)
    }
}
