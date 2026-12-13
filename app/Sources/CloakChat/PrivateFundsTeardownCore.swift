import Foundation
import Observation

/// Unified teardown reasons shared across all Private Funds rails
/// (EVM RAILGUN + Privacy Pools v2, Zcash Orchard, dev-gated Tacit/STARFISH, and future Multi-Chain / Aztec slots).
public enum PrivateFundsTeardownReason: String, CaseIterable, Sendable {
    case windowClosed, windowHidden, windowMiniaturized, systemSleep, screenSleep, appQuit
    case sphereChanged, sphereHidden, railSwitched
    case securityProfileChanged, projectProfileSwitched, offlineEnforced, emergencyLockdown

    public var lockMessage: String {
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

    public var locksWalletsHard: Bool {
        switch self {
        case .systemSleep, .screenSleep, .emergencyLockdown, .offlineEnforced, .projectProfileSwitched: true
        default: false
        }
    }
}

/// Extensible `@MainActor` teardown registry shared by `RegentsCloak` and `CloakTests`.
@MainActor @Observable
public final class PrivateFundsTeardownCoordinator {
    public struct RailAdapter {
        public let id: String
        public let deactivate: @MainActor (PrivateFundsTeardownReason) -> Void
        public let profileChanged: @MainActor (PrivateFundsTeardownReason) -> Void
        public let stopForQuit: @MainActor () -> Void

        public init(
            id: String,
            deactivate: @escaping @MainActor (PrivateFundsTeardownReason) -> Void,
            profileChanged: @escaping @MainActor (PrivateFundsTeardownReason) -> Void,
            stopForQuit: @escaping @MainActor () -> Void
        ) {
            self.id = id
            self.deactivate = deactivate
            self.profileChanged = profileChanged
            self.stopForQuit = stopForQuit
        }
    }

    public private(set) var sessionGeneration: UInt64 = 0
    public private(set) var activeRailID: String?
    @ObservationIgnored private var adapters: [RailAdapter] = []
    @ObservationIgnored private let clearClipboard: @MainActor () -> Void

    public init(
        adapters: [RailAdapter] = [],
        clearClipboard: @escaping @MainActor () -> Void = { ShieldedWalletClipboard.shared.clearNowIfOwned() }
    ) {
        self.adapters = adapters
        self.clearClipboard = clearClipboard
    }

    public func registerAdapter(_ adapter: RailAdapter) {
        if let idx = adapters.firstIndex(where: { $0.id == adapter.id }) {
            adapters[idx] = adapter
        } else {
            adapters.append(adapter)
        }
    }

    public func deactivateAll(reason: PrivateFundsTeardownReason, resetSelection: (() -> Void)? = nil) {
        activeRailID = nil
        sessionGeneration &+= 1
        for adapter in adapters { adapter.deactivate(reason) }
        clearClipboard()
        resetSelection?()
    }

    public func activateRail(_ railID: String?, reason: PrivateFundsTeardownReason = .railSwitched) {
        guard activeRailID != railID else { return }
        activeRailID = railID
        let inactive = adapters.filter { $0.id != railID }
        guard !inactive.isEmpty else { return }
        sessionGeneration &+= 1
        for adapter in inactive { adapter.deactivate(reason) }
        clearClipboard()
    }

    public func handleSecurityOrProfileChange(
        reason: PrivateFundsTeardownReason,
        lockedOut: Bool,
        resetSelection: (() -> Void)? = nil
    ) {
        sessionGeneration &+= 1
        if lockedOut {
            activeRailID = nil
            for adapter in adapters { adapter.deactivate(reason) }
            clearClipboard()
            resetSelection?()
            return
        }
        for adapter in adapters { adapter.profileChanged(reason) }
    }

    public func stopAllForQuit() {
        activeRailID = nil
        sessionGeneration &+= 1
        for adapter in adapters { adapter.stopForQuit() }
        clearClipboard()
    }
}
