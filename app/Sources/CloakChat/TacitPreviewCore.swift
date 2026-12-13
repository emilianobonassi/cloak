#if CLOAK_DEV_PRIVATE_FUNDS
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
#endif
