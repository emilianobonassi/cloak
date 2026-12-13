import Foundation
import Observation

public struct ShieldedUnits: Codable, Hashable, Sendable {
    public let value: UInt128

    public init(_ value: UInt128) {
        self.value = value
    }

    public init(from decoder: any Decoder) throws {
        let text = try decoder.singleValueContainer().decode(String.self)
        guard !text.isEmpty,
              text.utf8.allSatisfy({ (48...57).contains($0) }),
              let value = UInt128(text) else {
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Not a base-unit amount.")
            )
        }
        self.value = value
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(String(value))
    }

    public var isZero: Bool { value == 0 }
}

public struct ShieldedAmount: Sendable {
    public let units: ShieldedUnits
    public let decimals: Int
    public let symbol: String

    public enum Entry: Equatable, Sendable {
        case amount(ShieldedUnits)
        case invalid
        case tooPrecise
    }

    public init(units: ShieldedUnits, decimals: Int, symbol: String) {
        self.units = units
        self.decimals = decimals
        self.symbol = symbol
    }

    public var formatted: String {
        let shown = number(places: 6, grouped: true)
        if !units.isZero && shown == "0" {
            return "<0\(Self.decimalSeparator)000001 \(symbol)"
        }
        return "\(shown) \(symbol)"
    }

    public var isSubMicroDust: Bool {
        !units.isZero && number(places: 6, grouped: false) == "0"
    }

    public var formattedCeiling: String {
        guard decimals > 6 else { return formatted }
        let digits = String(units.value)
        let cut = decimals - 6
        let kept = UInt128(digits.dropLast(cut)) ?? 0
        let more = digits.suffix(cut).contains { $0 != "0" }
        return ShieldedAmount(
            units: ShieldedUnits(kept + (more ? 1 : 0)),
            decimals: 6,
            symbol: symbol
        ).formatted
    }

    public var entry: String {
        number(places: decimals, grouped: false)
    }

    public var posixEntry: String {
        number(places: decimals, grouped: false, decimalSep: ".")
    }

    public static func parse(_ text: String, decimals: Int) -> Entry {
        let grouping = Locale.current.groupingSeparator ?? ","
        var cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        var decSep = decimalSeparator
        if decSep != ".", !cleaned.contains(decSep), cleaned.contains(".") {
            let dotParts = cleaned.components(separatedBy: ".")
            let isStrictGrouping = dotParts.count >= 2
                && (1...3).contains(dotParts[0].count)
                && dotParts[0] != "0"
                && dotParts.dropFirst().allSatisfy { $0.count == 3 }
            if !isStrictGrouping {
                decSep = "."
            }
        }
        if grouping != decSep, !grouping.isEmpty, cleaned.contains(grouping) {
            let gParts = cleaned
                .components(separatedBy: decSep)[0]
                .components(separatedBy: grouping)
            let isStrictGrouping = gParts.count >= 2
                && (1...3).contains(gParts[0].count)
                && gParts[0] != "0"
                && gParts.dropFirst().allSatisfy { $0.count == 3 }
            if isStrictGrouping {
                cleaned = cleaned.replacingOccurrences(of: grouping, with: "")
            }
        }
        guard !cleaned.isEmpty, cleaned.count <= 78 else { return .invalid }
        let parts = cleaned.components(separatedBy: decSep)
        guard parts.count <= 2, let whole = parts.first else { return .invalid }
        let frac = parts.count == 2 ? parts[1] : ""
        guard !(whole.isEmpty && frac.isEmpty),
              (whole + frac).utf8.allSatisfy({ (48...57).contains($0) }) else {
            return .invalid
        }
        guard frac.count <= decimals else { return .tooPrecise }
        let padded = whole + frac + String(repeating: "0", count: decimals - frac.count)
        guard let value = UInt128(padded) else { return .invalid }
        return .amount(ShieldedUnits(value))
    }

    private func number(places: Int, grouped: Bool, decimalSep: String? = nil) -> String {
        let digits = String(units.value)
        let padCount = max(0, decimals + 1 - digits.count)
        let padded = String(repeating: "0", count: padCount) + digits
        let whole = String(padded.dropLast(decimals))
        var frac = padded.suffix(decimals).prefix(places)
        while frac.last == "0" {
            frac.removeLast()
        }
        let shown = grouped ? Self.group(whole) : whole
        return frac.isEmpty ? shown : shown + (decimalSep ?? Self.decimalSeparator) + String(frac)
    }

    private static var decimalSeparator: String {
        Locale.current.decimalSeparator ?? "."
    }

    private static func group(_ digits: String) -> String {
        var groups: [Substring] = []
        var end = digits.endIndex
        while end > digits.startIndex {
            let start = digits.index(end, offsetBy: -3, limitedBy: digits.startIndex)
                ?? digits.startIndex
            groups.insert(digits[start..<end], at: 0)
            end = start
        }
        return groups.joined(separator: Locale.current.groupingSeparator ?? ",")
    }
}

/// Unified teardown reasons shared across all Private Funds rails
/// (EVM RAILGUN + Privacy Pools v2, Zcash Orchard, dev-gated Tacit/STARFISH, and future Multi-Chain / Aztec slots).
public enum PrivateFundsTeardownReason: String, CaseIterable, Sendable {
    case windowClosed
    case windowHidden
    case windowMiniaturized
    case systemSleep
    case screenSleep
    case appQuit
    case sphereChanged
    case sphereHidden
    case railSwitched
    case securityProfileChanged
    case localOnlyProfile
    case projectProfileSwitched
    case offlineEnforced
    case emergencyLockdown

    public var lockMessage: String {
        switch self {
        case .systemSleep, .screenSleep:
            "Locked when Mac went to sleep"
        case .emergencyLockdown:
            "Locked by Emergency Lockdown"
        case .offlineEnforced:
            "Locked because Offline Session is enforced"
        case .localOnlyProfile:
            "Locked in Local only security profile"
        case .projectProfileSwitched:
            "Locked after switching project profile"
        case .securityProfileChanged:
            "Locked after security profile change"
        case .windowHidden, .windowMiniaturized, .windowClosed:
            "Locked when window closed or hid"
        case .sphereChanged, .sphereHidden, .railSwitched, .appQuit:
            "Locked when leaving Private Funds"
        }
    }

    public var locksWalletsHard: Bool {
        switch self {
        case .systemSleep,
             .screenSleep,
             .emergencyLockdown,
             .offlineEnforced,
             .localOnlyProfile,
             .projectProfileSwitched:
            true
        default:
            false
        }
    }
}

/// Explicit `@MainActor` surface & teardown FSM shared by `RegentsCloak` and `CloakTests`.
@MainActor @Observable
public final class PrivateFundsTeardownCoordinator {
    public enum SurfaceState: Equatable, Sendable {
        case inactive
        case active(railID: String?)
    }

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
    public private(set) var surfaceState: SurfaceState = .inactive

    public var activeRailID: String? {
        if case .active(let id) = surfaceState {
            return id
        }
        return nil
    }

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
        // Transition to .inactive BEFORE resetSelection so mounted SwiftUI .onChange(of: rail)
        // triggered by resetting privateRail to .defaultRail is strictly ignored (SM-1).
        surfaceState = .inactive
        sessionGeneration &+= 1
        for adapter in adapters {
            adapter.deactivate(reason)
        }
        clearClipboard()
        resetSelection?()
    }

    /// Enters or updates the active Private Funds surface (visibility entry points only).
    /// Returns `true` when the caller should activate the target rail's visible pane.
    @discardableResult
    public func enterSurface(
        railID: String?,
        termsAccepted: Bool,
        blockedReason: PrivateFundsTeardownReason? = nil
    ) -> Bool {
        if let blocked = blockedReason {
            if surfaceState != .inactive || blocked.locksWalletsHard {
                deactivateAll(reason: blocked)
            }
            return false
        }
        guard termsAccepted else {
            if surfaceState != .inactive {
                deactivateAll(reason: .sphereChanged)
            }
            return false
        }
        if surfaceState == .active(railID: railID) {
            return true
        }
        let wasActive = surfaceState != .inactive
        surfaceState = .active(railID: railID)
        let inactive = adapters.filter { $0.id != railID }
        if !inactive.isEmpty {
            sessionGeneration &+= 1
            for adapter in inactive {
                adapter.deactivate(.railSwitched)
            }
            if wasActive {
                clearClipboard()
            }
        }
        return true
    }

    /// Handles a SwiftUI rail picker change strictly while the surface is `.active` (prevents zombie re-open on teardown).
    @discardableResult
    public func selectRail(
        _ railID: String?,
        termsAccepted: Bool,
        blockedReason: PrivateFundsTeardownReason? = nil
    ) -> Bool {
        guard case .active = surfaceState else { return false }
        return enterSurface(
            railID: railID,
            termsAccepted: termsAccepted,
            blockedReason: blockedReason
        )
    }

    public func handleSecurityOrProfileChange(
        reason: PrivateFundsTeardownReason,
        lockedOut: Bool,
        resetSelection: (() -> Void)? = nil
    ) {
        sessionGeneration &+= 1
        if lockedOut {
            surfaceState = .inactive
            let hardReason: PrivateFundsTeardownReason = reason.locksWalletsHard ? reason : .localOnlyProfile
            for adapter in adapters {
                adapter.deactivate(hardReason)
            }
            clearClipboard()
            resetSelection?()
            return
        }
        for adapter in adapters {
            adapter.profileChanged(reason)
        }
    }

    public func stopAllForQuit() {
        surfaceState = .inactive
        sessionGeneration &+= 1
        for adapter in adapters {
            adapter.stopForQuit()
        }
        clearClipboard()
    }
}
