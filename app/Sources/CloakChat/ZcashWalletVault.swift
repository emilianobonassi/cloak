import CloakControl
import CryptoKit
import Foundation
import Security

public enum ZcashNetwork: String, CaseIterable, Identifiable, Codable, Sendable {
    case testnet, mainnet
    public var id: Self { self }
    public static var isMainnetEnabled: Bool {
        #if CLOAK_ZCASH_MAINNET_AUDITED
        true
        #else
        false
        #endif
    }
    public var title: String { self == .testnet ? "Testnet Beta" : "Mainnet" }
    public var defaultEndpoint: ShieldedWalletEndpoint { ShieldedWalletEndpoint(host: self == .testnet ? "testnet.zec.rocks" : "zec.rocks", port: 443) }
    public var fallbackEndpoint: ShieldedWalletEndpoint { ShieldedWalletEndpoint(host: self == .testnet ? "lightwalletd.testnet.electriccoin.co" : "mainnet.lightwalletd.com", port: 9067) }
}

public enum ZcashZatoshis {
    public static let perZec: UInt64 = 100_000_000
    public static func parse(_ text: String) -> UInt64? {
        let s = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty, !s.hasPrefix("-"), !s.hasPrefix("+") else { return nil }
        let parts = s.split(separator: ".", omittingEmptySubsequences: false); guard parts.count <= 2 else { return nil }
        let wholeStr = String(parts[0]), fracStr = parts.count == 2 ? String(parts[1]) : ""
        guard !(wholeStr.isEmpty && fracStr.isEmpty), fracStr.count <= 8, (wholeStr + fracStr).utf8.allSatisfy({ (48...57).contains($0) }),
              let w = wholeStr.isEmpty ? UInt64(0) : UInt64(wholeStr), let f = UInt64(fracStr + String(repeating: "0", count: 8 - fracStr.count)) else { return nil }
        let (scaled, ov1) = w.multipliedReportingOverflow(by: perZec); guard !ov1 else { return nil }
        let (total, ov2) = scaled.addingReportingOverflow(f); return ov2 ? nil : total
    }
    public static func format(_ zatoshis: UInt64, includeSymbol: Bool = true) -> String {
        var frac = String(format: "%08llu", zatoshis % perZec); while frac.count > 2 && frac.last == "0" { frac.removeLast() }
        let whole = (zatoshis / perZec).formatted(.number.grouping(.automatic)), dec = Locale.current.decimalSeparator ?? "."
        let core = "\(whole)\(dec)\(frac)"; return includeSymbol ? "\(core) ZEC" : core
    }
    public static func exactTotal(amount: UInt64, fee: UInt64) -> UInt64? { let (sum, ov) = amount.addingReportingOverflow(fee); return ov ? nil : sum }
}

public enum ZcashWalletError: Error, LocalizedError, Equatable, Sendable {
    case mainnetDisabled, keychain, alreadySaved, noWallet, requires24WordSeed, unsupportedPassphrase, invalidEndpoint, invalidAmount, offline, torUnavailable, authenticationCancelled, packNotInstalled
    case invalidRecipient(String), memoTooLong(bytes: Int), invalidBirthdayHeight(String)
    case pinVerificationFailed(String), cannotStart, stopped, unreadable, staleReview, worker(code: String, message: String)
    public var errorDescription: String? {
        switch self {
        case .mainnetDisabled: "Zcash Mainnet is locked until Phase 4 independent cryptographic security audit completes. Use Testnet Beta."
        case .keychain: "Cloak couldn’t access this Mac’s Keychain for Zcash custody. Unlock Keychain and try again."
        case .alreadySaved: "A Zcash wallet is already saved for this network on this Mac."
        case .noWallet: "No Zcash wallet is saved for this network on this Mac."
        case .requires24WordSeed: "Cloak Zcash wallets require an independent 24-word BIP-39 seed (12-word EVM phrases are never compatible)."
        case .unsupportedPassphrase: "BIP-39 passphrases are not supported in Zcash Beta v1. Cloak refuses to derive silently with an empty passphrase."
        case .invalidEndpoint: "Enter a valid TLS Zcash server host:port (port 443, 9067, or custom TLS port ≥1024)."
        case .invalidAmount: "Enter a valid positive ZEC amount (up to 8 decimal places)."
        case .invalidRecipient(let message), .invalidBirthdayHeight(let message): message
        case .memoTooLong(let bytes): "Encrypted memo is \(bytes.formatted()) bytes (maximum is \(ZcashPaymentInputValidator.maxMemoBytes) UTF-8 bytes)."
        case .offline: "Local only blocks all network access. Saved Zcash state stays available offline."
        case .torUnavailable: "Cloak’s bundled Tor couldn’t start. Refusing clearnet fallback."
        case .authenticationCancelled: "Touch ID or Mac password confirmation was cancelled."
        case .packNotInstalled: "Install the SHA-256-verified Zcash runtime pack (anon_funds_zcash) first."
        case .pinVerificationFailed(let d): "Refusing to launch cloak-zcash-wallet: \(d)"
        case .cannotStart: "The sandboxed Zcash wallet worker couldn’t start."
        case .stopped: "The Zcash wallet worker stopped unexpectedly. Try again."
        case .unreadable: "The Zcash wallet worker returned an unreadable response."
        case .staleReview: "This payment review expired or was invalidated by a route/session change. Review again."
        case .worker(_, let message): message
        }
    }
}

public enum ZcashPaymentInputValidator {
    public static let maxMemoBytes = 512
    public static let maxPlausibleBirthdayHeight: UInt64 = 50_000_000
    private static let bech32Charset = Set("qpzry9x8gf2tvdw0s3jn54khce6mua7l".utf8)
    public static func validateRecipient(_ raw: String, network: ZcashNetwork) throws(ZcashWalletError) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let expected = network == .testnet ? "utest1" : "u1"
        let hint = "Enter a shielded Zcash Unified Address (\(expected)…)."
        guard !trimmed.isEmpty else { throw .invalidRecipient(hint) }
        let target = trimmed.lowercased().hasPrefix("zcash:") ? String(trimmed.dropFirst(6).split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false).first ?? "") : trimmed
        let lower = target.lowercased()
        if lower.hasPrefix("0x") { throw .invalidRecipient("That looks like an Ethereum address. \(hint)") }
        if ["t1", "t3", "tm", "t2"].contains(where: lower.hasPrefix) { throw .invalidRecipient("Transparent Zcash addresses (t-addresses) are blocked. Cloak sends to shielded Unified Addresses only.") }
        if lower.hasPrefix("zs1") || lower.hasPrefix("ztestsapling1") { throw .invalidRecipient("Legacy Sapling-only addresses are not accepted here. \(hint)") }
        if lower.hasPrefix(network == .testnet ? "u1" : "utest1") {
            throw .invalidRecipient(network == .testnet ? "That is a Zcash Mainnet address (u1…). Testnet Beta only sends to utest1… addresses." : "That is a Zcash Testnet address (utest1…). Mainnet requires a u1… address.")
        }
        guard target == lower || target == target.uppercased() else {
            throw .invalidRecipient("Shielded Zcash Unified Addresses cannot mix uppercase and lowercase letters.")
        }
        guard lower.hasPrefix(expected), lower.count >= 60, lower.dropFirst(expected.count).utf8.allSatisfy(bech32Charset.contains) else { throw .invalidRecipient(hint) }
        return trimmed
    }
    public static func validateMemo(_ raw: String?) throws(ZcashWalletError) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else { return nil }
        guard trimmed.utf8.count <= maxMemoBytes else { throw .memoTooLong(bytes: trimmed.utf8.count) }
        return trimmed
    }
    public static func parseBirthdayHeight(_ raw: String) throws(ZcashWalletError) -> UInt64? {
        let cleaned = raw.filter { !$0.isWhitespace && $0 != "," }
        if cleaned.isEmpty { return nil }
        guard cleaned.utf8.allSatisfy({ (48...57).contains($0) }), let height = UInt64(cleaned) else { throw .invalidBirthdayHeight("Birthday height must be a whole non-negative block number (digits only).") }
        guard height <= maxPlausibleBirthdayHeight else { throw .invalidBirthdayHeight("Birthday height looks too large. Enter a Zcash block number (for example, 2800000) or leave it blank.") }
        return height
    }
}

public struct ZcashRecoveryMetadata: Codable, Equatable, Sendable {
    public let network: ZcashNetwork; public let useQsk: Bool; public let birthdayHeight: UInt64; public let birthdayAnchor: String?; public let derivationScheme: String; public let accountIndex: UInt32
    public init(network: ZcashNetwork, useQsk: Bool = true, birthdayHeight: UInt64, birthdayAnchor: String? = nil, derivationScheme: String = "zip32-nu7-ironwood", accountIndex: UInt32 = 0) {
        self.network = network; self.useQsk = useQsk; self.birthdayHeight = birthdayHeight; self.birthdayAnchor = birthdayAnchor; self.derivationScheme = derivationScheme; self.accountIndex = accountIndex
    }
}

public struct ZcashSeedRecord: Codable, Equatable, Sendable {
    public let mnemonic24: String; public let metadata: ZcashRecoveryMetadata
    public static func normalized(phrase: String, metadata: ZcashRecoveryMetadata, passphrase: String? = nil) throws(ZcashWalletError) -> Self {
        if let passphrase, !passphrase.isEmpty { throw .unsupportedPassphrase }
        let words = phrase.lowercased().split(whereSeparator: \.isWhitespace).map(String.init); guard words.count == 24 else { throw .requires24WordSeed }
        return Self(mnemonic24: words.joined(separator: " "), metadata: metadata)
    }
}

public protocol ZcashKeychainBacking: Sendable {
    func read(service: String, account: String) -> (status: OSStatus, data: Data?)
    func exists(service: String, account: String) -> (status: OSStatus, present: Bool)
    func addUnique(service: String, account: String, label: String, data: Data) -> OSStatus
    func delete(service: String, account: String) -> OSStatus
}

public struct SystemZcashKeychainBacking: ZcashKeychainBacking {
    public init() {}
    private func query(_ s: String, _ a: String) -> [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: s, kSecAttrAccount as String: a, kSecAttrSynchronizable as String: false] }
    public func read(service: String, account: String) -> (status: OSStatus, data: Data?) { KeychainStore.readData(matching: query(service, account)) }
    public func exists(service: String, account: String) -> (status: OSStatus, present: Bool) { let r = KeychainStore.readAttributes(matching: query(service, account)); return r.status == errSecItemNotFound ? (errSecSuccess, false) : (r.status, r.status == errSecSuccess) }
    public func addUnique(service: String, account: String, label: String, data: Data) -> OSStatus { KeychainStore.addUnique(base: query(service, account), label: label, data: data) }
    public func delete(service: String, account: String) -> OSStatus { KeychainStore.delete(matching: query(service, account)) }
}

public struct ZcashWalletVault: Sendable {
    public static let servicePrefix = "sh.regents.cloak.zcash-wallet"
    private let profilePath: String; private let backing: any ZcashKeychainBacking
    public init(supportDirectory: URL = Places.support, backing: any ZcashKeychainBacking = SystemZcashKeychainBacking()) { self.profilePath = supportDirectory.standardizedFileURL.path; self.backing = backing }
    public func serviceName(for network: ZcashNetwork) -> String { KeychainStore.service("\(Self.servicePrefix).\(network.rawValue)") }
    private var profileHashB64: String { Data(SHA256.hash(data: Data(profilePath.utf8))).base64EncodedString() }
    private var seedAccount: String { "seed.\(profileHashB64)" }; private var dbKeyAccount: String { "dbkey.\(profileHashB64)" }
    public func exists(network: ZcashNetwork) throws(ZcashWalletError) -> Bool { let r = backing.exists(service: serviceName(for: network), account: seedAccount); guard r.status == errSecSuccess else { throw .keychain }; return r.present }
    public func saveNewWallet(record: ZcashSeedRecord, network: ZcashNetwork) throws(ZcashWalletError) {
        if network == .mainnet && !ZcashNetwork.isMainnetEnabled { throw .mainnetDisabled }
        guard record.metadata.network == network, record.mnemonic24.split(whereSeparator: \.isWhitespace).count == 24 else { throw .requires24WordSeed }
        let svc = serviceName(for: network)
        var seedData: Data; do { seedData = try JSONEncoder().encode(record) } catch { throw .unreadable }; defer { Places.zeroize(&seedData) }
        var dbKey = [UInt8](repeating: 0, count: 32); guard SecRandomCopyBytes(kSecRandomDefault, 32, &dbKey) == errSecSuccess else { throw .keychain }
        var dbKeyData = Data(dbKey); Places.zeroize(&dbKey); defer { Places.zeroize(&dbKeyData) }
        let s1 = backing.addUnique(service: svc, account: seedAccount, label: "Cloak Zcash Seed (\(network.rawValue))", data: seedData)
        if s1 == errSecDuplicateItem { throw .alreadySaved }; guard s1 == errSecSuccess else { throw .keychain }
        let s2 = backing.addUnique(service: svc, account: dbKeyAccount, label: "Cloak Zcash DB Key (\(network.rawValue))", data: dbKeyData)
        if s2 != errSecSuccess { _ = backing.delete(service: svc, account: seedAccount); throw s2 == errSecDuplicateItem ? .alreadySaved : .keychain }
    }
    public func readSeed(network: ZcashNetwork) throws(ZcashWalletError) -> ZcashSeedRecord? {
        let r = backing.read(service: serviceName(for: network), account: seedAccount); if r.status == errSecItemNotFound { return nil }
        guard r.status == errSecSuccess, var data = r.data else { throw .keychain }; defer { Places.zeroize(&data) }
        do { return try JSONDecoder().decode(ZcashSeedRecord.self, from: data) } catch { throw .unreadable }
    }
    public func readDBKeyHex(network: ZcashNetwork) throws(ZcashWalletError) -> String? {
        let r = backing.read(service: serviceName(for: network), account: dbKeyAccount); if r.status == errSecItemNotFound { return nil }
        guard r.status == errSecSuccess, var data = r.data, data.count == 32 else { throw .keychain }; defer { Places.zeroize(&data) }
        return data.map { String(format: "%02x", $0) }.joined()
    }
    public func delete(network: ZcashNetwork) throws(ZcashWalletError) {
        let svc = serviceName(for: network), s1 = backing.delete(service: svc, account: seedAccount), s2 = backing.delete(service: svc, account: dbKeyAccount)
        guard (s1 == errSecSuccess || s1 == errSecItemNotFound), (s2 == errSecSuccess || s2 == errSecItemNotFound) else { throw .keychain }
    }
}
