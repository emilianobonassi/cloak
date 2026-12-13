#if CLOAK_DEV_PRIVATE_FUNDS
import CryptoKit
import Foundation

/// Pure value-layer helpers for the dev-gated Tacit V2 STARFISH, Swarm Prover,
/// and ERC-8810 PQ Recovery workspace. Strictly zero-disk, zero-signing, and zero-network.
public enum TacitInputSanitizer {
    public static func containsForbiddenControlOrBidi(_ text: String) -> Bool {
        text.unicodeScalars.contains { s in
            let v = s.value
            if (0x202A...0x202E).contains(v) || (0x2066...0x2069).contains(v) { return true }
            return (v < 0x20 && v != 0x09 && v != 0x0A && v != 0x0D) || v == 0x7F
        }
    }
}

public enum TacitAsset: String, CaseIterable, Identifiable, Sendable {
    case eth = "ETH", tac = "TAC", dai = "DAI", wstETH = "wstETH"
    public var id: Self { self }
    public var assetID: UInt8 {
        switch self { case .eth: 1; case .tac: 2; case .dai: 3; case .wstETH: 4 }
    }
    public var alphaCapLabel: String {
        switch self { case .eth: "10 ETH"; case .tac: "100,000 TAC"; case .dai: "25,000 DAI"; case .wstETH: "10 wstETH" }
    }
    public var virtualUnits: UInt64 {
        switch self { case .eth, .wstETH: 100_000; case .tac, .dai: 100_000_000 }
    }
}

/// Offline format-only draft preview for Tacit Pay (never broadcasts or holds keys).
public struct TacitPayDraft: Equatable, Sendable {
    public let asset: TacitAsset
    public let baseUnits: UInt128
    public let formattedAmount: String
    public let memo: String
    public let previewLine: String

    public enum ValidationError: LocalizedError, Equatable, Sendable {
        case emptyAmount, forbiddenCharacters, invalidNumber, tooPrecise, zeroAmount, memoTooLong
        public var errorDescription: String? {
            switch self {
            case .emptyAmount: "Enter an amount to format a local draft."
            case .forbiddenCharacters: "Remove hidden control or bidirectional override characters."
            case .invalidNumber: "Enter a positive decimal number (for example, 0.25)."
            case .tooPrecise: "Use up to 18 decimal places."
            case .zeroAmount: "Amount must be greater than zero."
            case .memoTooLong: "Keep the local review note under 120 characters."
            }
        }
    }

    public static func build(asset: TacitAsset, amountText: String, memo: String = "") throws(ValidationError) -> Self {
        if TacitInputSanitizer.containsForbiddenControlOrBidi(amountText) || TacitInputSanitizer.containsForbiddenControlOrBidi(memo) {
            throw .forbiddenCharacters
        }
        let cleaned = amountText.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: ",", with: "")
        guard !cleaned.isEmpty else { throw .emptyAmount }
        guard cleaned.count <= 40 else { throw .invalidNumber }
        let parts = cleaned.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count <= 2 else { throw .invalidNumber }
        let whole = String(parts[0]), frac = parts.count == 2 ? String(parts[1]) : ""
        guard !(whole.isEmpty && frac.isEmpty), (whole + frac).utf8.allSatisfy({ (48...57).contains($0) }) else { throw .invalidNumber }
        guard frac.count <= 18 else { throw .tooPrecise }
        let padded = (whole.isEmpty ? "0" : whole) + frac + String(repeating: "0", count: 18 - frac.count)
        guard let units = UInt128(padded) else { throw .invalidNumber }
        guard units > 0 else { throw .zeroAmount }
        let cleanMemo = memo.trimmingCharacters(in: .whitespacesAndNewlines)
        guard cleanMemo.count <= 120 else { throw .memoTooLong }
        let shown = formatWei(units, symbol: asset.rawValue)
        let suffix = cleanMemo.isEmpty ? "" : " · \(cleanMemo)"
        return Self(
            asset: asset,
            baseUnits: units,
            formattedAmount: shown,
            memo: cleanMemo,
            previewLine: "PREVIEW (local format only, unbroadcast) · \(shown)\(suffix)"
        )
    }

    public static func formatWei(_ wei: UInt128, symbol: String, maxFractionDigits: Int = 6) -> String {
        let digits = String(wei)
        let padded = String(repeating: "0", count: max(0, 19 - digits.count)) + digits
        let wholeRaw = String(padded.dropLast(18))
        var frac = String(padded.suffix(18).prefix(maxFractionDigits))
        while frac.last == "0" { frac.removeLast() }
        let whole = UInt64(wholeRaw)?.formatted(.number) ?? wholeRaw
        if frac.isEmpty {
            return wei > 0 && wholeRaw == "0" ? "<0.000001 \(symbol)" : "\(whole) \(symbol)"
        }
        return "\(whole).\(frac) \(symbol)"
    }
}

/// Verified read-only ABI codecs for `TacitBlocksV2` (`0x0000000000000c9e1d42cbd694a1dd3715e22d83`).
public enum TacitStarfishABI {
    public static let chainAddress = "0x0000000000000c9e1d42cbd694a1dd3715e22d83"
    /// `TacitBlocksV2.UNIT = 10^10` wei (1 full 18-decimal token = `10^8` STARFISH units).
    public static let unitWei: UInt128 = 10_000_000_000

    public enum Selector {
        public static let height = "0x0ef26743"
        public static let lastLanded = "0x2fb9bbfd"
        public static let queued = "0x16049ddf"
        public static let queueDone = "0x67e41467"
        public static let disabled = "0xee070805"
        public static let frozen = "0x054f7d9c"
        public static let caps = "0x18e22d98"
        public static let inChain = "0x72245946"
        public static let pools = "0xb5217bb4"
    }

    public static func callWithAsset(_ selector: String, assetID: UInt8) -> String {
        selector + String(format: "%064x", assetID)
    }

    public static func decodeUInt64Word(_ hex: String) -> UInt64? {
        let s = stripHex(hex)
        guard !s.isEmpty, s.count <= 64 else { return nil }
        return UInt64(s.suffix(16), radix: 16)
    }

    /// Unpacks `caps()` (`4 x uint64` packed top-to-bottom for ETH, TAC, DAI, wstETH).
    public static func decodeCaps(_ hex: String) -> [UInt64]? {
        let s = stripHex(hex)
        guard s.count == 64 else { return nil }
        var out: [UInt64] = []
        for idx in 0..<4 {
            let start = s.index(s.startIndex, offsetBy: idx * 16)
            let end = s.index(start, offsetBy: 16)
            guard let v = UInt64(s[start..<end], radix: 16) else { return nil }
            out.append(v)
        }
        return out
    }

    /// Decodes `pools(uint8)` returning `(poolUnits, shareUnits)`.
    public static func decodePoolAndShares(_ hex: String) -> (pool: UInt64, shares: UInt64)? {
        let s = stripHex(hex)
        guard s.count == 128 else { return nil }
        let pHex = String(s.prefix(64).suffix(16)), shHex = String(s.suffix(64).suffix(16))
        guard let p = UInt64(pHex, radix: 16), let sh = UInt64(shHex, radix: 16) else { return nil }
        return (p, sh)
    }

    public static func sharePrice(pool: UInt64, shares: UInt64, asset: TacitAsset) -> Double {
        let v = Double(asset.virtualUnits)
        return (Double(pool) + v) / max(1.0, Double(shares) + v)
    }

    public static func formatUnits(_ units: UInt64, symbol: String) -> String {
        if units == UInt64.max { return "No cap" }
        return TacitPayDraft.formatWei(UInt128(units) * unitWei, symbol: symbol, maxFractionDigits: 4)
    }

    public static func legsStatus(disabledMask: UInt64) -> [(name: String, active: Bool)] {
        [
            ("Ziren (Hash / WHIR)", (disabledMask & 1) == 0),
            ("SP1 (Groth16 BN254)", (disabledMask & 2) == 0),
        ]
    }

    private static func stripHex(_ raw: String) -> String {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return (t.hasPrefix("0x") || t.hasPrefix("0X")) ? String(t.dropFirst(2)) : t
    }
}

/// Verified read-only ABI codecs for ERC-8810 `PQRecoveryRegistry` (`0x0000000000002128fD14004c9f5EA831e93f2022`).
public enum TacitERC8810 {
    public static let registryAddress = "0x0000000000002128fD14004c9f5EA831e93f2022"

    public struct ChainTarget: Identifiable, Equatable, Sendable {
        public let id: UInt64
        public let name: String
        public let rpcURL: URL
    }

    public static let supportedChains: [ChainTarget] = [
        .init(id: 1, name: "Ethereum", rpcURL: URL(string: "https://ethereum-rpc.publicnode.com")!),
        .init(id: 8453, name: "Base", rpcURL: URL(string: "https://mainnet.base.org")!),
        .init(id: 42161, name: "Arbitrum", rpcURL: URL(string: "https://arb1.arbitrum.io/rpc")!),
        .init(id: 10, name: "OP Mainnet", rpcURL: URL(string: "https://mainnet.optimism.io")!),
    ]

    public struct Entry: Equatable, Sendable {
        public let commitment: String
        public let rotationHash: String
        public let registeredAt: UInt64
        public let updatedAt: UInt64
        public let nonce: UInt64
        public let alg: UInt64
        public let keyAuthorized: Bool
        public let contestedAt: UInt64
        public var registered: Bool { registeredAt != 0 }
        public var permanent: Bool { registered && rotationHash == "0x" + String(repeating: "0", count: 64) }
    }

    public static var entryOfSelectorHex: String {
        ShieldedEIP55.keccak256(Data("entryOf(address)".utf8))
            .prefix(4)
            .map { String(format: "%02x", $0) }
            .joined()
    }

    public static func encodeEntryOf(address: String) -> String? {
        guard case .valid(let checksummed) = ShieldedEIP55.validate(address) else { return nil }
        let body = checksummed.dropFirst(2).lowercased()
        return "0x" + entryOfSelectorHex + String(repeating: "0", count: 24) + body
    }

    public static func decodeEntry(hex rawHex: String) -> Entry? {
        let t = rawHex.trimmingCharacters(in: .whitespacesAndNewlines)
        let s = (t.hasPrefix("0x") || t.hasPrefix("0X")) ? String(t.dropFirst(2)).lowercased() : t.lowercased()
        guard s.count == 512 else { return nil }
        func word(_ idx: Int) -> String {
            let a = s.index(s.startIndex, offsetBy: idx * 64)
            let b = s.index(a, offsetBy: 64)
            return String(s[a..<b])
        }
        func u64(_ idx: Int) -> UInt64? { UInt64(word(idx).suffix(16), radix: 16) }
        guard let regAt = u64(2), let updAt = u64(3), let nonce = u64(4),
              let alg = u64(5), let auth = u64(6), let contested = u64(7) else { return nil }
        return Entry(
            commitment: "0x" + word(0),
            rotationHash: "0x" + word(1),
            registeredAt: regAt,
            updatedAt: updAt,
            nonce: nonce,
            alg: alg,
            keyAuthorized: auth == 1,
            contestedAt: contested
        )
    }

    public static func decodeCodeKind(hex rawHex: String) -> String {
        let c = rawHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if c == "0x" || c == "0x0" || c.isEmpty { return "EOA" }
        if c.count == 48 && c.hasPrefix("0xef0100") { return "EIP-7702" }
        return "Contract"
    }
}

/// Pre-flight safety checker for BLS12-381 Phase-1 ceremony & Swarm prover binaries.
public struct TacitCeremonyPreFlight: Equatable, Sendable {
    public static let requiredFreeBytes: Int64 = 22_000_000_000
    public static let requiredCores: Int = 4
    public static let pinnedDarwinArm64Sha256 = "773f9513be4d195e31d1ff07ced00a7c4e83d3142c5240469be1f26f956dc626"

    public let freeBytes: Int64
    public let cpuCores: Int
    public let qosPauseReason: String?
    public let transportOptIn: Bool

    public init(freeBytes: Int64, cpuCores: Int, qosPauseReason: String?, transportOptIn: Bool) {
        self.freeBytes = freeBytes
        self.cpuCores = cpuCores
        self.qosPauseReason = qosPauseReason
        self.transportOptIn = transportOptIn
    }

    public var diskReady: Bool { freeBytes >= Self.requiredFreeBytes }
    public var cpuReady: Bool { cpuCores >= Self.requiredCores }
    public var qosReady: Bool { qosPauseReason == nil }
    public var readyToRun: Bool { diskReady && cpuReady && qosReady && transportOptIn }

    public static func verifySHA256(data: Data, expectedHex: String = pinnedDarwinArm64Sha256) -> Bool {
        let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        return digest == expectedHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }
}
#endif
