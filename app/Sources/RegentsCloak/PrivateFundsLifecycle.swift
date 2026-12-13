import CloakChat
import CloakControl
import Foundation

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

/// App-level singleton for `PrivateFundsTeardownCoordinator` with EVM & Zcash default adapters.
enum PrivateFundsLifecycle {
    @MainActor static let shared: PrivateFundsTeardownCoordinator = {
        let coordinator = PrivateFundsTeardownCoordinator()
        coordinator.registerAdapter(.init(
            id: "evm",
            deactivate: { reason in
                ShieldedWallet.shared.setPaneVisible(false)
                if reason.locksWalletsHard || AppSettings.standard.securityProfile == .localOnly || AppSettings.standard.offlineSessionEnforced {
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
        coordinator.registerAdapter(.init(
            id: "zcash",
            deactivate: { _ in ZcashWallet.shared.lock() },
            profileChanged: { _ in ZcashWallet.shared.securityProfileChanged() },
            stopForQuit: { ZcashWallet.shared.stopForQuit() }
        ))
        return coordinator
    }()
}

extension PrivateFundsTeardownCoordinator {
    func handleSphereChange(sphere: CloakSphere, activeRail: PrivateFundsRail, termsAccepted: Bool) {
        let blocked = AppSettings.standard.offlineSessionEnforced || AppSettings.standard.securityProfile == .localOnly
        guard sphere == .privateFunds, termsAccepted, !blocked else {
            deactivateAll(reason: blocked ? .offlineEnforced : .sphereChanged)
            return
        }
        switch activeRail {
        case .evm:
            activateRail("evm", reason: .railSwitched)
            ShieldedWallet.shared.setPaneVisible(true)
        case .zcash:
            activateRail("zcash", reason: .railSwitched)
        #if CLOAK_DEV_PRIVATE_FUNDS
        case .overview: activateRail(nil, reason: .railSwitched)
        case .tacit: activateRail("tacit", reason: .railSwitched)
        #endif
        }
    }

    func handleSecurityOrProfileChange(reason: PrivateFundsTeardownReason, resetSelection: (() -> Void)? = nil) {
        let lockedOut = AppSettings.standard.securityProfile == .localOnly || AppSettings.standard.offlineSessionEnforced
        handleSecurityOrProfileChange(reason: reason, lockedOut: lockedOut, resetSelection: resetSelection)
    }
}
