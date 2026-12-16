import CryptoKit
import Foundation

/// Pure value-layer helpers for the dev-gated Tacit V2 STARFISH & Swarm Node preview.
/// Reuses `ShieldedAmount`; strictly zero-disk, zero-signing, and zero-network.
public enum TacitAsset: String, Codable, CaseIterable, Identifiable, Sendable {
    case eth = "ETH"
    case tac = "TAC"
    case dai = "DAI"
    case wstETH = "wstETH"

    public var id: Self { self }

    public var alphaCapLabel: String {
        switch self {
        case .eth: "10 ETH"
        case .tac: "100,000 TAC"
        case .dai: "25,000 DAI"
        case .wstETH: "10 wstETH"
        }
    }
}

/// Offline format-only draft preview for Tacit Pay reusing `ShieldedAmount`.
public struct TacitPayDraft: Equatable, Sendable {
    public let asset: TacitAsset
    public let baseUnits: UInt128
    public let formattedAmount: String
    public let memo: String
    public let previewLine: String

    public enum ValidationError: LocalizedError, Equatable, Sendable {
        case emptyAmount
        case forbiddenCharacters
        case invalidNumber
        case tooPrecise
        case zeroAmount
        case memoTooLong

        public var errorDescription: String? {
            switch self {
            case .emptyAmount:
                "Enter an amount to format a local draft."
            case .forbiddenCharacters:
                "Remove hidden control or bidirectional override characters."
            case .invalidNumber:
                "Enter a positive decimal number (for example, 0.25)."
            case .tooPrecise:
                "Use up to 18 decimal places."
            case .zeroAmount:
                "Amount must be greater than zero."
            case .memoTooLong:
                "Keep the local review note under 120 characters."
            }
        }
    }

    private static func hasForbiddenChars(_ text: String) -> Bool {
        text.unicodeScalars.contains { scalar in
            let v = scalar.value
            return (0x202A...0x202E).contains(v)
                || (0x2066...0x2069).contains(v)
                || (v < 0x20 && v != 0x09 && v != 0x0A && v != 0x0D)
                || v == 0x7F
        }
    }

    public static func build(
        asset: TacitAsset,
        amountText: String,
        memo: String = ""
    ) throws(ValidationError) -> Self {
        if hasForbiddenChars(amountText) || hasForbiddenChars(memo) {
            throw .forbiddenCharacters
        }
        let cleaned = amountText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { throw .emptyAmount }

        let units: ShieldedUnits
        switch ShieldedAmount.parse(cleaned, decimals: 18) {
        case .amount(let parsed):
            units = parsed
        case .tooPrecise:
            throw .tooPrecise
        case .invalid:
            throw .invalidNumber
        }
        guard !units.isZero else { throw .zeroAmount }

        let cleanMemo = memo.trimmingCharacters(in: .whitespacesAndNewlines)
        guard cleanMemo.count <= 120 else { throw .memoTooLong }

        let shown = ShieldedAmount(units: units, decimals: 18, symbol: asset.rawValue).formatted
        let suffix = cleanMemo.isEmpty ? "" : " · \(cleanMemo)"
        return Self(
            asset: asset,
            baseUnits: units.value,
            formattedAmount: shown,
            memo: cleanMemo,
            previewLine: "PREVIEW (local format only, unbroadcast) · \(shown)\(suffix)"
        )
    }
}

/// Pre-flight safety checker for BLS12-381 Phase-1 ceremony & Swarm prover binaries.
public struct TacitCeremonyPreFlight: Codable, Equatable, Sendable {
    public static let requiredFreeBytes: Int64 = 22_000_000_000
    public static let requiredCores: Int = 4
    public static let pinnedDarwinArm64Sha256 =
        "773f9513be4d195e31d1ff07ced00a7c4e83d3142c5240469be1f26f956dc626"
    public static let erc8810RegistryAddress = "0x0000000000002128fD14004c9f5EA831e93f2022"

    public let freeBytes: Int64
    public let cpuCores: Int
    public let qosPauseReason: String?
    public let transportOptIn: Bool

    public init(
        freeBytes: Int64,
        cpuCores: Int,
        qosPauseReason: String?,
        transportOptIn: Bool
    ) {
        self.freeBytes = freeBytes
        self.cpuCores = cpuCores
        self.qosPauseReason = qosPauseReason
        self.transportOptIn = transportOptIn
    }

    public var diskReady: Bool { freeBytes >= Self.requiredFreeBytes }
    public var cpuReady: Bool { cpuCores >= Self.requiredCores }
    public var qosReady: Bool { qosPauseReason == nil }
    public var readyToRun: Bool { diskReady && cpuReady && qosReady && transportOptIn }

    public static func verifySHA256(
        data: Data,
        expectedHex: String = pinnedDarwinArm64Sha256
    ) -> Bool {
        let actual = SHA256.hash(data: data)
            .map { String(format: "%02x", $0) }
            .joined()
        let expected = expectedHex
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        return actual == expected
    }
}

/// Pure action-graph blocker checklists and validation helpers shared by UI and tests.
public enum TacitActionBlockers {
    public static func isValidNonZeroBytes32Hex(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("0x"), trimmed.count == 66 else { return false }
        let hex = trimmed.dropFirst(2)
        guard hex.allSatisfy(\.isHexDigit) else { return false }
        return hex.contains { $0 != "0" }
    }

    public static func groupedDecimalString(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        guard let whole = parts.first,
              !whole.isEmpty,
              whole.allSatisfy(\.isWholeNumber),
              let wholeVal = UInt64(whole) else {
            return trimmed
        }
        let grouped = wholeVal.formatted()
        return parts.count == 2 ? "\(grouped).\(parts[1])" : grouped
    }

    public static func proverBlockers(
        hasVerifiedBinary: Bool,
        networkBlocked: Bool,
        clearnetAllowed: Bool,
        poolMiningOptIn: Bool,
        payoutAddressValid: Bool,
        qosPauseReason: String?
    ) -> [String] {
        var reasons: [String] = []
        if !hasVerifiedBinary {
            reasons.append("Verify & stage tacit-prover-v0.7.1 tar.gz above.")
        }
        if networkBlocked {
            reasons.append("Switch out of Local only / Offline mode to start managed proving.")
        }
        if poolMiningOptIn && !clearnetAllowed {
            reasons.append("Remote pool mining requires All modes — switch Security Profile or uncheck pool mining for loopback-only.")
        } else if poolMiningOptIn && !payoutAddressValid {
            reasons.append("Enter a valid non-zero EIP-55 payout address for remote pool mining.")
        }
        if let qos = qosPauseReason {
            reasons.append(qos)
        }
        return reasons
    }

    public static func ceremonyBlockers(
        preFlight: TacitCeremonyPreFlight,
        hasVerifiedBinary: Bool,
        clearnetAllowed: Bool
    ) -> [String] {
        var reasons: [String] = []
        if !clearnetAllowed {
            reasons.append("Switch Security Profile to All modes (raw HTTP 18518 is blocked in Anon only and Local only).")
        }
        if !hasVerifiedBinary {
            reasons.append("Verify your local tacit-p1ceremony-darwin-arm64 binary.")
        }
        if !preFlight.diskReady {
            reasons.append("Free at least 22 GB of disk space for ~20 GB ceremony streaming.")
        }
        if !preFlight.cpuReady {
            reasons.append("Requires at least 4 active CPU cores (detected \(preFlight.cpuCores)).")
        }
        if let qos = preFlight.qosPauseReason {
            reasons.append(qos)
        }
        if !preFlight.transportOptIn {
            reasons.append("Confirm the ~20 GB raw HTTP transport disclosure checkbox above.")
        }
        return reasons
    }

    public static func pqCheckBlockers(
        networkBlocked: Bool,
        addressTrimmed: String,
        addressValid: Bool
    ) -> [String] {
        var reasons: [String] = []
        if networkBlocked {
            reasons.append("Switch out of Local only / Offline mode to query 4 chains over Tor.")
        }
        if addressTrimmed.isEmpty {
            reasons.append("Enter a 42-character 0x Ethereum address to audit.")
        } else if !addressValid {
            reasons.append("Fix the Ethereum address format or EIP-55 mixed-case checksum (non-zero 0x + 40 hex).")
        }
        return reasons
    }
}
