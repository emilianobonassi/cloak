import Foundation
import Observation

public struct ShieldedUnits: Codable, Hashable, Sendable {
    public let value: UInt128
    public init(_ value: UInt128) { self.value = value }
    public init(from decoder: any Decoder) throws {
        let text = try decoder.singleValueContainer().decode(String.self)
        guard !text.isEmpty, text.utf8.allSatisfy({ (48...57).contains($0) }), let value = UInt128(text) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Not a base-unit amount."))
        }
        self.value = value
    }
    public func encode(to encoder: any Encoder) throws { var c = encoder.singleValueContainer(); try c.encode(String(value)) }
    public var isZero: Bool { value == 0 }
}

public struct ShieldedAmount: Sendable {
    public let units: ShieldedUnits; public let decimals: Int; public let symbol: String
    public enum Entry: Equatable, Sendable { case amount(ShieldedUnits), invalid, tooPrecise }

    public init(units: ShieldedUnits, decimals: Int, symbol: String) {
        self.units = units; self.decimals = decimals; self.symbol = symbol
    }

    public var formatted: String {
        let shown = number(places: 6, grouped: true)
        return (!units.isZero && shown == "0") ? "<0\(Self.decimalSeparator)000001 \(symbol)" : "\(shown) \(symbol)"
    }
    public var isSubMicroDust: Bool { !units.isZero && number(places: 6, grouped: false) == "0" }
    public var formattedCeiling: String {
        guard decimals > 6 else { return formatted }
        let digits = String(units.value), cut = decimals - 6
        let kept = UInt128(digits.dropLast(cut)) ?? 0, more = digits.suffix(cut).contains { $0 != "0" }
        return ShieldedAmount(units: ShieldedUnits(kept + (more ? 1 : 0)), decimals: 6, symbol: symbol).formatted
    }
    public var entry: String { number(places: decimals, grouped: false) }
    public var posixEntry: String { number(places: decimals, grouped: false, decimalSep: ".") }

    public static func parse(_ text: String, decimals: Int) -> Entry {
        let grouping = Locale.current.groupingSeparator ?? ","
        var cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        var decSep = decimalSeparator
        if decSep != ".", !cleaned.contains(decSep), cleaned.contains(".") {
            let dotParts = cleaned.components(separatedBy: ".")
            let isStrictGrouping = dotParts.count >= 2 && (1...3).contains(dotParts[0].count) && dotParts[0] != "0" && dotParts.dropFirst().allSatisfy { $0.count == 3 }
            if !isStrictGrouping { decSep = "." }
        }
        if grouping != decSep, !grouping.isEmpty, cleaned.contains(grouping) {
            let gParts = cleaned.components(separatedBy: decSep)[0].components(separatedBy: grouping)
            let isStrictGrouping = gParts.count >= 2 && (1...3).contains(gParts[0].count) && gParts[0] != "0" && gParts.dropFirst().allSatisfy { $0.count == 3 }
            if isStrictGrouping { cleaned = cleaned.replacingOccurrences(of: grouping, with: "") }
        }
        guard !cleaned.isEmpty, cleaned.count <= 78 else { return .invalid }
        let parts = cleaned.components(separatedBy: decSep)
        guard parts.count <= 2, let whole = parts.first else { return .invalid }
        let frac = parts.count == 2 ? parts[1] : ""
        guard !(whole.isEmpty && frac.isEmpty), (whole + frac).utf8.allSatisfy({ (48...57).contains($0) }) else { return .invalid }
        guard frac.count <= decimals else { return .tooPrecise }
        guard let v = UInt128(whole + frac + String(repeating: "0", count: decimals - frac.count)) else { return .invalid }
        return .amount(ShieldedUnits(v))
    }

    private func number(places: Int, grouped: Bool, decimalSep: String? = nil) -> String {
        let digits = String(units.value), padded = String(repeating: "0", count: max(0, decimals + 1 - digits.count)) + digits
        let whole = String(padded.dropLast(decimals))
        var frac = padded.suffix(decimals).prefix(places)
        while frac.last == "0" { frac.removeLast() }
        let shown = grouped ? Self.group(whole) : whole
        return frac.isEmpty ? shown : shown + (decimalSep ?? Self.decimalSeparator) + String(frac)
    }
    private static var decimalSeparator: String { Locale.current.decimalSeparator ?? "." }
    private static func group(_ digits: String) -> String {
        var groups: [Substring] = [], end = digits.endIndex
        while end > digits.startIndex {
            let start = digits.index(end, offsetBy: -3, limitedBy: digits.startIndex) ?? digits.startIndex
            groups.insert(digits[start..<end], at: 0); end = start
        }
        return groups.joined(separator: Locale.current.groupingSeparator ?? ",")
    }
}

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
            self.id = id; self.deactivate = deactivate; self.profileChanged = profileChanged; self.stopForQuit = stopForQuit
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
        self.adapters = adapters; self.clearClipboard = clearClipboard
    }

    public func registerAdapter(_ adapter: RailAdapter) {
        if let idx = adapters.firstIndex(where: { $0.id == adapter.id }) { adapters[idx] = adapter } else { adapters.append(adapter) }
    }

    public func deactivateAll(reason: PrivateFundsTeardownReason, resetSelection: (() -> Void)? = nil) {
        activeRailID = nil; sessionGeneration &+= 1
        for adapter in adapters { adapter.deactivate(reason) }
        clearClipboard(); resetSelection?()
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
            // Downgrading into Local only / Offline MUST always deliver a hard-lock reason.
            let hardReason: PrivateFundsTeardownReason = reason.locksWalletsHard ? reason : .offlineEnforced
            for adapter in adapters { adapter.deactivate(hardReason) }
            clearClipboard(); resetSelection?()
            return
        }
        for adapter in adapters { adapter.profileChanged(reason) }
    }

    public func stopAllForQuit() {
        activeRailID = nil; sessionGeneration &+= 1
        for adapter in adapters { adapter.stopForQuit() }
        clearClipboard()
    }
}
