import AppKit
import CloakChat
import CloakControl
import Foundation

enum PrivateFundsRail: String, CaseIterable, Identifiable, Sendable {
    #if CLOAK_DEV_PRIVATE_FUNDS
    case overview = "Overview"
    case evm = "EVM Shielded"
    case zcash = "Zcash (ZEC)"
    case tacit = "Tacit & STARFISH"
    static let defaultRail: Self = .overview
    #else
    case evm = "EVM Shielded"
    case zcash = "Zcash (ZEC)"
    static let defaultRail: Self = .evm
    #endif

    var id: Self { self }

    var adapterID: String? {
        switch self {
        case .evm: "evm"
        case .zcash: "zcash"
        #if CLOAK_DEV_PRIVATE_FUNDS
        case .overview: nil
        case .tacit: "tacit"
        #endif
        }
    }
}

/// App-level singleton for `PrivateFundsTeardownCoordinator` with EVM & Zcash default adapters.
enum PrivateFundsLifecycle {
    @MainActor static let shared: PrivateFundsTeardownCoordinator = {
        let coordinator = PrivateFundsTeardownCoordinator()
        coordinator.registerAdapter(.init(
            id: "evm",
            deactivate: { reason in
                guard let wallet = ShieldedWallet.ifInitialized else { return }
                wallet.setPaneVisible(false)
                let locked = reason.locksWalletsHard
                    || AppSettings.standard.securityProfile == .localOnly
                    || AppSettings.standard.offlineSessionEnforced
                if locked {
                    wallet.forceTeardown(reason: reason.lockMessage)
                }
            },
            profileChanged: { reason in
                guard let wallet = ShieldedWallet.ifInitialized else { return }
                let locked = AppSettings.standard.securityProfile == .localOnly
                    || AppSettings.standard.offlineSessionEnforced
                if locked {
                    wallet.forceTeardown(reason: reason.lockMessage)
                } else {
                    wallet.securityProfileChanged()
                }
            },
            stopForQuit: {
                ShieldedWallet.ifInitialized?.stopForQuit()
            }
        ))
        coordinator.registerAdapter(.init(
            id: "zcash",
            deactivate: { _ in
                ZcashWallet.ifInitialized?.lock()
            },
            profileChanged: { _ in
                ZcashWallet.ifInitialized?.securityProfileChanged()
            },
            stopForQuit: {
                ZcashWallet.ifInitialized?.stopForQuit()
            }
        ))
        return coordinator
    }()
}

extension PrivateFundsTeardownCoordinator {
    private var currentBlockedReason: PrivateFundsTeardownReason? {
        if AppSettings.standard.offlineSessionEnforced {
            return .offlineEnforced
        }
        if AppSettings.standard.securityProfile == .localOnly {
            return .localOnlyProfile
        }
        return nil
    }

    func handleSphereChange(
        sphere: CloakSphere,
        activeRail: PrivateFundsRail,
        termsAccepted: Bool
    ) {
        guard sphere == .privateFunds else {
            if surfaceState != .inactive {
                deactivateAll(reason: .sphereChanged)
            }
            return
        }
        let entered = enterSurface(
            railID: activeRail.adapterID,
            termsAccepted: termsAccepted,
            blockedReason: currentBlockedReason
        )
        if entered, activeRail == .evm {
            ShieldedWallet.shared.setPaneVisible(true)
        }
    }

    func handleRailPickerChange(to rail: PrivateFundsRail, termsAccepted: Bool) {
        let selected = selectRail(
            rail.adapterID,
            termsAccepted: termsAccepted,
            blockedReason: currentBlockedReason
        )
        if selected, rail == .evm {
            ShieldedWallet.shared.setPaneVisible(true)
        }
    }

    func handleSecurityOrProfileChange(
        reason: PrivateFundsTeardownReason,
        resetSelection: (() -> Void)? = nil
    ) {
        let blocked = currentBlockedReason
        handleSecurityOrProfileChange(
            reason: blocked ?? reason,
            lockedOut: blocked != nil,
            resetSelection: resetSelection
        )
        if blocked == nil,
           !NSApp.isHidden,
           let app = AppDelegate.current,
           app.mainSelection.sphere == .privateFunds,
           app.mainWindow.isVisible {
            handleSphereChange(
                sphere: .privateFunds,
                activeRail: app.mainSelection.privateRail,
                termsAccepted: AppSettings.standard.anonFundsTermsAccepted
            )
        }
    }
}
