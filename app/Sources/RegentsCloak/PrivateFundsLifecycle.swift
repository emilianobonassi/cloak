import CloakChat
import CloakControl
import Foundation
import Observation

enum PrivateFundsRail: String, CaseIterable, Identifiable, Sendable {
    #if CLOAK_DEV_PRIVATE_FUNDS
    case overview = "Overview", evm = "EVM Shielded", zcash = "Zcash (ZEC)", tacit = "Tacit & STARFISH"
    static let defaultRail: Self = .overview
    #else
    case evm = "EVM Shielded", zcash = "Zcash (ZEC)"
    static let defaultRail: Self = .evm
    #endif
    var id: Self { self }
}

/// App-level `@MainActor` lifecycle facade for all Private Funds rails, backed by `PrivateFundsTeardownCoordinator`.
@MainActor @Observable
final class PrivateFundsLifecycle {
    static let shared = PrivateFundsLifecycle()

    typealias TeardownReason = PrivateFundsTeardownReason
    typealias RailAdapter = PrivateFundsTeardownCoordinator.RailAdapter

    let coordinator = PrivateFundsTeardownCoordinator()
    var sessionGeneration: UInt64 { coordinator.sessionGeneration }

    private init() {
        registerDefaultAdapters()
    }

    func registerAdapter(_ adapter: RailAdapter) {
        coordinator.registerAdapter(adapter)
    }

    private func registerDefaultAdapters() {
        registerAdapter(RailAdapter(
            id: "evm",
            deactivate: { reason in
                ShieldedWallet.shared.setPaneVisible(false)
                if reason.locksWalletsHard {
                    ShieldedWallet.shared.forceTeardown(reason: reason.lockMessage)
                }
            },
            profileChanged: { reason in
                if AppSettings.standard.securityProfile == .localOnly || AppSettings.standard.offlineSessionEnforced {
                    ShieldedWallet.shared.forceTeardown(reason: reason.lockMessage)
                } else {
                    ShieldedWallet.shared.securityProfileChanged()
                }
            },
            stopForQuit: { ShieldedWallet.shared.stopForQuit() }
        ))
        registerAdapter(RailAdapter(
            id: "zcash",
            deactivate: { _ in ZcashWallet.shared.lock() },
            profileChanged: { _ in ZcashWallet.shared.securityProfileChanged() },
            stopForQuit: { ZcashWallet.shared.stopForQuit() }
        ))
    }

    func handleSphereChange(sphere: CloakSphere, activeRail: PrivateFundsRail, termsAccepted: Bool) {
        let blocked = AppSettings.standard.offlineSessionEnforced || AppSettings.standard.securityProfile == .localOnly
        guard sphere == .privateFunds, termsAccepted, !blocked else {
            deactivateAll(reason: blocked ? .offlineEnforced : .sphereChanged)
            return
        }
        switch activeRail {
        case .evm:
            coordinator.activateRail("evm", reason: .railSwitched)
            ShieldedWallet.shared.setPaneVisible(true)
        case .zcash:
            coordinator.activateRail("zcash", reason: .railSwitched)
        #if CLOAK_DEV_PRIVATE_FUNDS
        case .overview:
            coordinator.activateRail(nil, reason: .railSwitched)
        case .tacit:
            coordinator.activateRail("tacit", reason: .railSwitched)
        #endif
        }
    }

    func deactivateAll(reason: TeardownReason, resetSelection: (() -> Void)? = nil) {
        coordinator.deactivateAll(reason: reason, resetSelection: resetSelection)
    }

    func handleSecurityOrProfileChange(reason: TeardownReason, resetSelection: (() -> Void)? = nil) {
        let lockedOut = AppSettings.standard.securityProfile == .localOnly || AppSettings.standard.offlineSessionEnforced
        coordinator.handleSecurityOrProfileChange(reason: reason, lockedOut: lockedOut, resetSelection: resetSelection)
    }

    func stopAllForQuit() {
        coordinator.stopAllForQuit()
    }
}
