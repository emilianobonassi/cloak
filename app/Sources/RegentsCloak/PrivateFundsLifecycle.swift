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

/// Centralized `@MainActor` lifecycle coordinator for all Private Funds rails
/// (EVM RAILGUN + Privacy Pools v2, Zcash, dev-gated Tacit/STARFISH, and future Multi-Chain / Aztec slots).
@MainActor @Observable
final class PrivateFundsLifecycle {
    static let shared = PrivateFundsLifecycle()

    enum TeardownReason: String, CaseIterable, Sendable {
        case windowClosed, windowHidden, windowMiniaturized, systemSleep, screenSleep, appQuit
        case sphereChanged, sphereHidden, railSwitched
        case securityProfileChanged, projectProfileSwitched, offlineEnforced, emergencyLockdown

        var lockMessage: String {
            switch self {
            case .systemSleep, .screenSleep: "Locked when Mac went to sleep"
            case .emergencyLockdown: "Locked by Emergency Lockdown"
            case .offlineEnforced: "Locked because Offline Session is enforced"
            case .projectProfileSwitched: "Locked after switching project profile"
            case .securityProfileChanged: "Locked after security profile change"
            case .windowHidden, .windowMiniaturized, .windowClosed: "Locked when window closed or hid"
            case .sphereChanged, .sphereHidden, .railSwitched, .appQuit: "Locked when leaving Private Funds"
            }
        }

        var locksWalletsHard: Bool {
            switch self {
            case .systemSleep, .screenSleep, .emergencyLockdown, .offlineEnforced, .projectProfileSwitched: true
            default: false
            }
        }
    }

    struct RailAdapter {
        let id: String
        let deactivate: @MainActor (TeardownReason) -> Void
        let profileChanged: @MainActor (TeardownReason) -> Void
        let stopForQuit: @MainActor () -> Void
    }

    private(set) var sessionGeneration: UInt64 = 0
    @ObservationIgnored private var adapters: [RailAdapter] = []

    private init() {
        registerDefaultAdapters()
    }

    init(adapters: [RailAdapter]) {
        self.adapters = adapters
    }

    func registerAdapter(_ adapter: RailAdapter) {
        if let idx = adapters.firstIndex(where: { $0.id == adapter.id }) {
            adapters[idx] = adapter
        } else {
            adapters.append(adapter)
        }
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
            ZcashWallet.shared.lock()
            ShieldedWallet.shared.setPaneVisible(true)
        case .zcash:
            ShieldedWallet.shared.setPaneVisible(false)
        #if CLOAK_DEV_PRIVATE_FUNDS
        case .overview, .tacit:
            ShieldedWallet.shared.setPaneVisible(false)
            ZcashWallet.shared.lock()
        #endif
        }
    }

    func deactivateAll(reason: TeardownReason, resetSelection: (() -> Void)? = nil) {
        sessionGeneration &+= 1
        for adapter in adapters { adapter.deactivate(reason) }
        ShieldedWalletClipboard.shared.clearNowIfOwned()
        resetSelection?()
    }

    func handleSecurityOrProfileChange(reason: TeardownReason, resetSelection: (() -> Void)? = nil) {
        sessionGeneration &+= 1
        let lockedOut = AppSettings.standard.securityProfile == .localOnly || AppSettings.standard.offlineSessionEnforced
        if lockedOut {
            for adapter in adapters { adapter.deactivate(reason) }
            ShieldedWalletClipboard.shared.clearNowIfOwned()
            resetSelection?()
            return
        }
        for adapter in adapters { adapter.profileChanged(reason) }
    }

    func stopAllForQuit() {
        sessionGeneration &+= 1
        for adapter in adapters { adapter.stopForQuit() }
        ShieldedWalletClipboard.shared.clearNowIfOwned()
    }
}
