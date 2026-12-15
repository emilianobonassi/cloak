#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import CloakControl
import CryptoKit
import Darwin
import Foundation
import os
import Security

private func aztecHex(_ bytes: some Sequence<UInt8>) -> String {
    bytes.map { String(format: "%02x", $0) }.joined()
}

private func aztecRandomKey32() throws(AztecWalletError) -> Data {
    var raw = [UInt8](repeating: 0, count: 32)
    guard SecRandomCopyBytes(kSecRandomDefault, 32, &raw) == errSecSuccess else { throw .keychain }
    let data = Data(raw)
    Places.zeroize(&raw)
    return data
}

public enum AztecAccountType: String, CaseIterable, Identifiable, Codable, Sendable {
    case schnorr = "schnorr"
    case ecdsaR1SecureEnclave = "ecdsa_r1_secure_enclave"

    public var id: Self { self }

    public var title: String {
        switch self {
        case .schnorr: "Schnorr (Portable Backup — Recommended)"
        case .ecdsaR1SecureEnclave: "Hardware P-256 Key (Preview · Non-Portable)"
        }
    }

    public var shortLabel: String {
        switch self {
        case .schnorr: "Schnorr (Portable)"
        case .ecdsaR1SecureEnclave: "Secure Enclave P-256 (Preview)"
        }
    }
}

/// Pure integer-string converter between human decimal amounts and unsigned atomic units.
public enum AztecAmountFormatter {
    public static func format(atomic: String, decimals: Int, symbol: String? = nil) -> String {
        let trimmed = atomic.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.allSatisfy({ $0.isASCII && $0.isNumber }) else {
            return symbol.map { "\(trimmed) \($0)" } ?? trimmed
        }
        let stripped = String(trimmed.drop(while: { $0 == "0" }))
        let digits = stripped.isEmpty ? "0" : stripped
        let formatted: String
        if decimals <= 0 {
            formatted = digits
        } else if digits.count <= decimals {
            let frac = String(repeating: "0", count: decimals - digits.count) + digits
            formatted = joinDecimal(whole: "0", frac: frac, decimals: decimals)
        } else {
            let split = digits.index(digits.endIndex, offsetBy: -decimals)
            formatted = joinDecimal(
                whole: String(digits[..<split]),
                frac: String(digits[split...]),
                decimals: decimals
            )
        }
        return symbol.map { "\(formatted) \($0)" } ?? formatted
    }

    public static func parseDecimalToAtomic(_ input: String, decimals: Int) -> String? {
        let s = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty, decimals >= 0, decimals <= 36 else { return nil }
        let parts = s.split(separator: ".", maxSplits: 2, omittingEmptySubsequences: false)
        guard parts.count <= 2 else { return nil }
        let wholeRaw = String(parts[0])
        let fracRaw = parts.count == 2 ? String(parts[1]) : ""
        guard !(wholeRaw.isEmpty && fracRaw.isEmpty),
              wholeRaw.allSatisfy({ $0.isASCII && $0.isNumber }),
              fracRaw.allSatisfy({ $0.isASCII && $0.isNumber }),
              fracRaw.count <= decimals else {
            return nil
        }
        let whole = wholeRaw.isEmpty ? "0" : wholeRaw
        let paddedFrac = fracRaw + String(repeating: "0", count: decimals - fracRaw.count)
        let combined = String((whole + paddedFrac).drop(while: { $0 == "0" }))
        guard !combined.isEmpty, combined.count <= 38 else { return nil }
        return combined
    }

    private static func joinDecimal(whole: String, frac: String, decimals: Int) -> String {
        var trimmedFrac = frac
        while trimmedFrac.last == "0" { trimmedFrac.removeLast() }
        if trimmedFrac.isEmpty {
            let zeros = min(2, decimals)
            return zeros == 0 ? whole : "\(whole).\(String(repeating: "0", count: zeros))"
        }
        if trimmedFrac.count == 1 && decimals >= 2 {
            return "\(whole).\(trimmedFrac)0"
        }
        return "\(whole).\(trimmedFrac)"
    }
}

public struct AztecP256KeyMaterial: Equatable, Sendable {
    public let publicKeyHex: String
    public let hardwareBacked: Bool
}

public enum AztecSecureEnclaveSigner {
    /// Generates a P-256 signing key. When `requireHardware == true` (default for production UI),
    /// refuses silent software downgrade and throws `.hardwareEnclaveUnavailable` if Apple Secure
    /// Enclave hardware signing is unavailable on this Mac.
    public static func generateKey(
        requireHardware: Bool = true
    ) throws(AztecWalletError) -> (representation: Data, material: AztecP256KeyMaterial) {
        if SecureEnclave.isAvailable {
            if let seKey = try? SecureEnclave.P256.Signing.PrivateKey() {
                let raw = seKey.publicKey.rawRepresentation
                if raw.count == 64 {
                    return (
                        seKey.dataRepresentation,
                        AztecP256KeyMaterial(publicKeyHex: "0x\(aztecHex(raw))", hardwareBacked: true)
                    )
                }
            }
        }
        if requireHardware {
            throw .hardwareEnclaveUnavailable
        }
        let swKey = P256.Signing.PrivateKey()
        let raw = swKey.publicKey.rawRepresentation
        guard raw.count == 64 else { throw .keychain }
        return (
            swKey.rawRepresentation,
            AztecP256KeyMaterial(publicKeyHex: "0x\(aztecHex(raw))", hardwareBacked: false)
        )
    }

    /// Signs a 32-byte digest with the stored P-256 key representation, returning 64-byte raw `r||s`.
    public static func sign(digest: Data, representation: Data) throws(AztecWalletError) -> Data {
        guard digest.count == 32 else {
            throw .worker(code: "invalid_params", message: "P-256 signing requires a 32-byte digest.")
        }
        if representation.count == 32,
           let swKey = try? P256.Signing.PrivateKey(rawRepresentation: representation),
           let sig = try? swKey.signature(for: digest) {
            return sig.rawRepresentation
        }
        if SecureEnclave.isAvailable,
           let seKey = try? SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: representation),
           let sig = try? seKey.signature(for: digest) {
            return sig.rawRepresentation
        }
        throw .hardwareEnclaveUnavailable
    }

    public static func publicKeyHex(from representation: Data) -> AztecP256KeyMaterial? {
        if representation.count == 32,
           let swKey = try? P256.Signing.PrivateKey(rawRepresentation: representation),
           swKey.publicKey.rawRepresentation.count == 64 {
            return AztecP256KeyMaterial(
                publicKeyHex: "0x\(aztecHex(swKey.publicKey.rawRepresentation))",
                hardwareBacked: false
            )
        }
        if SecureEnclave.isAvailable,
           let seKey = try? SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: representation),
           seKey.publicKey.rawRepresentation.count == 64 {
            return AztecP256KeyMaterial(
                publicKeyHex: "0x\(aztecHex(seKey.publicKey.rawRepresentation))",
                hardwareBacked: true
            )
        }
        return nil
    }
}

public enum AztecNetwork: String, CaseIterable, Identifiable, Codable, Sendable {
    case sandbox, testnet, mainnet
    public var id: Self { self }
    public static var isMainnetEnabled: Bool {
        #if CLOAK_AZTEC_MAINNET_AUDITED
        true
        #else
        false
        #endif
    }
    public var allowsLoopbackHTTP: Bool { self == .sandbox }
}

public enum AztecBrokerPolicy {
    public static func decide(profile: SecurityProfile, offlineSessionEnforced: Bool) -> ShieldedWalletTransportDecision {
        offlineSessionEnforced ? .offline : ShieldedWalletTransportPolicy.decide(profile: profile, allowDirectWithoutTor: false)
    }

    public static func allowsBrokerURL(_ rawURL: String, network: AztecNetwork, decision: ShieldedWalletTransportDecision) -> URL? {
        decision == .offline ? nil : validateURL(rawURL, allowLoopbackHTTP: network.allowsLoopbackHTTP)
    }

    public static func validateURL(_ rawURL: String, allowLoopbackHTTP: Bool) -> URL? {
        BrokerURLValidator.validateURL(rawURL, allowLoopbackHTTP: allowLoopbackHTTP)
    }

    public static func rejectDisallowedRequest(_ req: AztecBrokerRequest, activeOpId: String) -> AztecBrokerReply? {
        guard AztecBrokerRequest.allowedRoles.contains(req.role) else {
            return .failure(id: req.id, code: "disallowed_role", message: "Unknown broker role.")
        }
        guard AztecBrokerRequest.allowedMethods.contains(req.method.uppercased()) else {
            return .failure(id: req.id, code: "disallowed_method", message: "Disallowed broker HTTP method.")
        }
        guard req.opId == activeOpId else {
            return .failure(id: req.id, code: "mismatched_op_id", message: "Broker opId does not match active RPC.")
        }
        return nil
    }
}

public enum AztecWalletError: Error, LocalizedError, Equatable, Sendable {
    case mainnetDisabled, keychain, hardwareEnclaveUnavailable, offline, packNotInstalled, stopped, unreadable
    case pinVerificationFailed(String), worker(code: String, message: String)
    public var errorDescription: String? {
        switch self {
        case .mainnetDisabled: "Aztec Mainnet is compile-locked off until independent audit completes."
        case .keychain: "Cloak couldn’t access this Mac’s Keychain for Aztec custody."
        case .hardwareEnclaveUnavailable: "Apple Secure Enclave hardware P-256 signing is unavailable on this Mac. Choose Schnorr (Portable Backup) instead."
        case .offline: "Local only or Strict Offline Session blocks Aztec network access."
        case .packNotInstalled: "Install the SHA-256-verified Aztec runtime pack (anon_funds_aztec) first."
        case .pinVerificationFailed(let d): "Refusing to launch cloak-aztec-helper: \(d)"
        case .stopped: "The sandboxed Aztec helper stopped unexpectedly."
        case .unreadable: "The Aztec helper returned an unreadable response."
        case .worker(_, let message): message
        }
    }
}

public struct AztecBrokerRequest: Codable, Equatable, Sendable {
    public static let allowedRoles: Set<String> = ["aztec_sync", "aztec_submit", "aztec_fpc", "aztec_l1_read", "aztec_l1_submit"]
    public static let allowedMethods: Set<String> = ["GET", "POST"]
    public let type: String
    public let id: UInt64
    public let role, opId, method, url: String
    public let headers: [String: String]?
    public let bodyBase64: String?
    public var resolvedHeaders: [String: String] { headers ?? [:] }
}

public struct AztecBrokerReply: Codable, Equatable, Sendable {
    public struct OkPayload: Codable, Equatable, Sendable {
        public let status: UInt16
        public let bodyBase64, sha256Hex: String
    }
    public struct ErrPayload: Codable, Equatable, Sendable {
        public let code, message: String
    }
    public let type: String
    public let id: UInt64
    public let ok: OkPayload?
    public let error: ErrPayload?
    public static func success(id: UInt64, status: UInt16, body: Data) -> Self {
        Self(type: "broker_http_reply", id: id, ok: OkPayload(status: status, bodyBase64: body.base64EncodedString(), sha256Hex: aztecHex(SHA256.hash(data: body))), error: nil)
    }
    public static func failure(id: UInt64, code: String, message: String) -> Self {
        Self(type: "broker_http_reply", id: id, ok: nil, error: ErrPayload(code: code, message: message))
    }
}

public enum AztecBrokerHTTP {
    public static let blockedRequestHeaders: Set<String> = [
        "host",
        "cookie",
        "proxy-authorization",
        "proxy-connection",
    ]
    public static let maxResponseBytes = 12 << 20

    /// Ephemeral, proxy-bypassing loopback `URLSession` with `CloakNoRedirectDelegate.shared`.
    public static func makeSandboxLoopbackSession(protocolClasses: [AnyClass]? = nil) -> URLSession {
        URLSession.cloakEphemeralNoRedirect(
            requestTimeout: 30,
            resourceTimeout: 60,
            bypassProxies: true
        ) { cfg in
            if let protocolClasses {
                cfg.protocolClasses = protocolClasses
            }
        }
    }

    /// Executes an already-allowlisted broker HTTP request over a redirect-blocking `URLSession`.
    public static func perform(
        _ req: AztecBrokerRequest,
        url: URL,
        session: URLSession,
        maxBytes: Int = maxResponseBytes
    ) async -> AztecBrokerReply {
        let method = req.method.uppercased()
        guard AztecBrokerRequest.allowedMethods.contains(method) else {
            return .failure(id: req.id, code: "disallowed_method", message: "Disallowed broker HTTP method.")
        }
        var urlReq = URLRequest(url: url)
        urlReq.httpMethod = method
        urlReq.timeoutInterval = 30
        urlReq.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        urlReq.httpShouldHandleCookies = false
        for (k, v) in req.resolvedHeaders where !blockedRequestHeaders.contains(k.lowercased()) {
            urlReq.setValue(v, forHTTPHeaderField: k)
        }
        if let b64 = req.bodyBase64 {
            guard let body = Data(base64Encoded: b64) else {
                return .failure(
                    id: req.id,
                    code: "invalid_body",
                    message: "Broker request bodyBase64 was invalid."
                )
            }
            urlReq.httpBody = body
        }
        do {
            let (data, http) = try await session.cloakBoundedData(
                for: urlReq,
                maxBytes: maxBytes,
                validateResponse: { response in
                    if (300...399).contains(response.statusCode) {
                        throw AztecWalletError.worker(
                            code: "redirect_blocked",
                            message: "Blocked HTTP \(response.statusCode) redirect from Aztec broker endpoint."
                        )
                    }
                }
            )
            let code = UInt16(clamping: max(0, http.statusCode))
            return .success(id: req.id, status: code, body: data)
        } catch let walletErr as AztecWalletError {
            if case .worker(let code, let message) = walletErr {
                return .failure(id: req.id, code: code, message: message)
            }
            return .failure(id: req.id, code: "broker_http_error", message: walletErr.localizedDescription)
        } catch let urlErr as URLError where urlErr.code == .dataLengthExceedsMaximum {
            return .failure(
                id: req.id,
                code: "response_too_large",
                message: "Broker response exceeded 12 MiB cap."
            )
        } catch {
            return .failure(id: req.id, code: "broker_http_error", message: error.localizedDescription)
        }
    }
}

public enum AztecApprovalToken {
    /// Computes HMAC-SHA256 `v1:<expiresAt>:<hex>` matching `cloak-aztec-helper/src/ipc.rs`.
    public static func compute(hmacKey: Data, reviewId: String, proposalDigest: String, expiresAt: Int64) -> String {
        let msg = Data("cloak-aztec-approval-v1:\(reviewId)|\(proposalDigest)|\(expiresAt)".utf8)
        let mac = HMAC<SHA256>.authenticationCode(for: msg, using: SymmetricKey(data: hmacKey))
        return "v1:\(expiresAt):\(aztecHex(mac))"
    }
}

public struct AztecWalletVault: Sendable {
    public static let servicePrefix = "sh.regents.cloak.aztec-wallet"
    private let profilePath: String
    private let backing: any ZcashKeychainBacking
    public init(supportDirectory: URL = Places.support, backing: any ZcashKeychainBacking = SystemZcashKeychainBacking()) {
        self.profilePath = supportDirectory.standardizedFileURL.path
        self.backing = backing
    }
    public func serviceName(for network: AztecNetwork) -> String { KeychainStore.service("\(Self.servicePrefix).\(network.rawValue)") }
    private var dbKeyAccount: String { "dbkey.\(Data(SHA256.hash(data: Data(profilePath.utf8))).base64EncodedString())" }
    private func p256KeyAccount(walletId: String) -> String {
        let digest = Data(SHA256.hash(data: Data("\(profilePath)|\(walletId)".utf8))).base64EncodedString()
        return "p256.\(digest)"
    }
    public func exists(network: AztecNetwork) throws(AztecWalletError) -> Bool {
        let r = backing.exists(service: serviceName(for: network), account: dbKeyAccount)
        guard r.status == errSecSuccess else { throw .keychain }
        return r.present
    }
    public func ensureDBKeyHex(network: AztecNetwork) throws(AztecWalletError) -> String {
        if network == .mainnet && !AztecNetwork.isMainnetEnabled { throw .mainnetDisabled }
        let existing = backing.read(service: serviceName(for: network), account: dbKeyAccount)
        if existing.status == errSecSuccess, var found = existing.data, found.count == 32 {
            defer { Places.zeroize(&found) }
            return aztecHex(found)
        }
        guard existing.status == errSecItemNotFound else { throw .keychain }
        var data = try aztecRandomKey32()
        defer { Places.zeroize(&data) }
        guard backing.addUnique(service: serviceName(for: network), account: dbKeyAccount, label: "Cloak Aztec DB Key (\(network.rawValue))", data: data) == errSecSuccess else { throw .keychain }
        return aztecHex(data)
    }
    public func ensureP256Key(
        network: AztecNetwork,
        walletId: String = "default",
        requireHardware: Bool = true
    ) throws(AztecWalletError) -> AztecP256KeyMaterial {
        if network == .mainnet && !AztecNetwork.isMainnetEnabled { throw .mainnetDisabled }
        let account = p256KeyAccount(walletId: walletId)
        let existing = backing.read(service: serviceName(for: network), account: account)
        if existing.status == errSecSuccess, var found = existing.data {
            defer { Places.zeroize(&found) }
            if let material = AztecSecureEnclaveSigner.publicKeyHex(from: found) {
                if requireHardware && !material.hardwareBacked {
                    throw .hardwareEnclaveUnavailable
                }
                return material
            }
            throw .keychain
        }
        guard existing.status == errSecItemNotFound else { throw .keychain }
        var (rep, material) = try AztecSecureEnclaveSigner.generateKey(requireHardware: requireHardware)
        defer { Places.zeroize(&rep) }
        guard backing.addUnique(
            service: serviceName(for: network),
            account: account,
            label: "Cloak Aztec P-256 Account Key (\(network.rawValue))",
            data: rep
        ) == errSecSuccess else { throw .keychain }
        return material
    }
    public func inspectP256Key(
        network: AztecNetwork,
        walletId: String,
        expectedPublicKeyHex: String?
    ) -> (present: Bool, matches: Bool, hardwareBacked: Bool) {
        let existing = backing.read(service: serviceName(for: network), account: p256KeyAccount(walletId: walletId))
        guard existing.status == errSecSuccess, var found = existing.data else {
            return (false, false, false)
        }
        defer { Places.zeroize(&found) }
        guard let material = AztecSecureEnclaveSigner.publicKeyHex(from: found) else {
            return (true, false, false)
        }
        let matches = expectedPublicKeyHex.map { $0.caseInsensitiveCompare(material.publicKeyHex) == .orderedSame } ?? true
        return (true, matches, material.hardwareBacked)
    }
    public func signWithP256Key(
        network: AztecNetwork,
        walletId: String,
        digest: Data
    ) throws(AztecWalletError) -> Data {
        let existing = backing.read(service: serviceName(for: network), account: p256KeyAccount(walletId: walletId))
        guard existing.status == errSecSuccess, var found = existing.data else {
            throw .hardwareEnclaveUnavailable
        }
        defer { Places.zeroize(&found) }
        return try AztecSecureEnclaveSigner.sign(digest: digest, representation: found)
    }
    public func deleteP256Key(network: AztecNetwork, walletId: String = "default") throws(AztecWalletError) {
        let s = backing.delete(service: serviceName(for: network), account: p256KeyAccount(walletId: walletId))
        guard s == errSecSuccess || s == errSecItemNotFound else { throw .keychain }
    }
    public func delete(network: AztecNetwork, walletId: String? = nil) throws(AztecWalletError) {
        let s = backing.delete(service: serviceName(for: network), account: dbKeyAccount)
        let p = walletId.map { backing.delete(service: serviceName(for: network), account: p256KeyAccount(walletId: $0)) } ?? errSecItemNotFound
        guard (s == errSecSuccess || s == errSecItemNotFound)
            && (p == errSecSuccess || p == errSecItemNotFound) else { throw .keychain }
    }
}

public enum AztecRPCOp: String, Codable, Sendable, CaseIterable {
    case Capabilities, ListTokens, CreateAccount, RestoreBackup, OpenAccount, LockAccount, SyncState, Balances
    case CreatePaymentRequest, InspectRequest, PrepareAction, AuthorizePayment, SignAndPersist, Submit, Reconcile
    case PrepareBridgeDeposit, ClaimBridgeDeposit, PrepareWithdrawal
    case ListAuthWits, GrantAuthWit, RevokeAuthWit, ExportBackup, Disconnect
}

public struct AztecAccountSummary: Codable, Equatable, Sendable {
    public let walletId, network, accountAddress, status: String
    public let accountType, accountContractName, p256PublicKeyHex: String?
    public let sessionGeneration: UInt64?
    public let pendingTxHashes: [String]?
    public let activeAuthWitCount: Int?
}

public struct AztecSignedResult: Codable, Equatable, Sendable {
    public let reviewId, txHash: String
    public let durablyPersisted: Bool
    public let proverEngine: String?
    public let provingDurationMs: UInt64?
}

public struct AztecSubmitResult: Codable, Equatable, Sendable {
    public let submitted, outcomeUnknown: [String]
}

public struct AztecAck: Codable, Equatable, Sendable {
    public let ok, locked, authorized: Bool?
}

public struct AztecTransport: Sendable {
    public typealias BrokerHandler = @Sendable (AztecBrokerRequest) async -> AztecBrokerReply
    public let sendRequest: @Sendable (Data, String, @escaping BrokerHandler) async throws -> Data
    public let stop: @Sendable () async -> Void
    public let isRunning: @Sendable () async -> Bool
    public init(sendRequest: @escaping @Sendable (Data, String, @escaping BrokerHandler) async throws -> Data, stop: @escaping @Sendable () async -> Void = {}, isRunning: @escaping @Sendable () async -> Bool = { true }) {
        self.sendRequest = sendRequest
        self.stop = stop
        self.isRunning = isRunning
    }
    private static func canonicalPath(_ url: URL) -> String {
        if let resolved = Darwin.realpath(url.path, nil) {
            defer { free(resolved) }
            return String(cString: resolved)
        }
        return url.resolvingSymlinksInPath().standardizedFileURL.path
    }
    static func prepareDataDirectories(_ dataDirectory: URL) throws(AztecWalletError) -> (data: URL, tmp: URL) {
        let tmpDir = dataDirectory.appending(path: "tmp")
        do {
            try Places.makeOwnerOnly(dataDirectory)
            try Places.makeOwnerOnly(tmpDir)
        } catch {
            throw .stopped
        }
        return (URL(filePath: canonicalPath(dataDirectory)), URL(filePath: canonicalPath(tmpDir)))
    }
    public static func sandboxPolicy(dataDirectory: URL) throws(AztecWalletError) -> String {
        let canonical = canonicalPath(dataDirectory)
        let unsafe = canonical.utf8.contains { $0 < 0x20 || $0 == 0x22 || $0 == 0x5C || $0 == 0x28 || $0 == 0x29 }
        guard canonical.hasPrefix("/"), !unsafe else { throw .stopped }
        return SandboxedWalletProcess.sandboxPolicy(tunnelPort: nil) + "(deny file-write*)(allow file-write* (literal \"/dev/null\"))(allow file-write* (subpath \"\(canonical)\"))"
    }
    public static func sandboxed(binaryURL: URL, expectedSHA256: String, dataDirectory: URL) throws(AztecWalletError) -> Self {
        do { try SandboxedZcashTransport.verifyBinaryPin(at: binaryURL, expectedSHA256: expectedSHA256) } catch { throw .pinVerificationFailed(error.localizedDescription) }
        let dirs = try prepareDataDirectories(dataDirectory)
        let policy = try sandboxPolicy(dataDirectory: dirs.data)
        let env = ["HOME": dirs.data.path, "TMPDIR": dirs.tmp.path, "CLOAK_AZTEC_DATA_DIR": dirs.data.path]
        let spawned: SandboxedWalletProcess.Spawned
        do { spawned = try SandboxedWalletProcess.spawn(binaryPath: binaryURL.path, policy: policy, env: env) } catch { throw .stopped }
        let pipe: SandboxedLinePipe
        do { pipe = try SandboxedLinePipe(spawned: spawned, queueLabel: "sh.regents.cloak.aztec.transport.io") } catch { throw .stopped }
        return Self(
            sendRequest: { line, opId, broker in
                do {
                    return try await pipe.exchange(line) { buf in
                        if let req = try? JSONDecoder().decode(AztecBrokerRequest.self, from: buf),
                           req.type == "broker_http" {
                            let reply: AztecBrokerReply
                            if let rejected = AztecBrokerPolicy.rejectDisallowedRequest(req, activeOpId: opId) {
                                reply = rejected
                            } else {
                                reply = await broker(req)
                            }
                            return .reply(try JSONEncoder().encode(reply))
                        }
                        return .finished(buf)
                    }
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    throw AztecWalletError.stopped
                }
            },
            stop: { await pipe.stop() },
            isRunning: { await pipe.running }
        )
    }
}

public actor AztecWalletEngine {
    public static let schemaVersion = 1
    public struct EmptyParams: Encodable { public init() {} }
    private let transport: AztecTransport
    private let broker: AztecTransport.BrokerHandler
    private let beforeProving: (@Sendable () async -> Void)?
    private let approvalHmacKey: OSAllocatedUnfairLock<Data>
    private var stopped = false
    public let network: AztecNetwork
    public private(set) var walletId, routeEpoch: String
    public private(set) var sessionGeneration: UInt64
    public init(transport: AztecTransport, network: AztecNetwork, walletId: String = "default", sessionGeneration: UInt64 = 1, routeEpoch: String = UUID().uuidString, broker: @escaping AztecTransport.BrokerHandler, beforeProving: (@Sendable () async -> Void)? = nil) throws(AztecWalletError) {
        if network == .mainnet && !AztecNetwork.isMainnetEnabled { throw .mainnetDisabled }
        self.approvalHmacKey = OSAllocatedUnfairLock(initialState: try aztecRandomKey32())
        self.transport = transport
        self.network = network
        self.walletId = walletId
        self.sessionGeneration = sessionGeneration
        self.routeEpoch = routeEpoch
        self.broker = broker
        self.beforeProving = beforeProving
    }
    deinit {
        approvalHmacKey.withLock { key in
            Places.zeroize(&key)
            key = Data()
        }
    }
    var approvalKeyHex: String {
        approvalHmacKey.withLock { aztecHex($0) }
    }
    public var isRunning: Bool {
        get async {
            guard !stopped else { return false }
            return await transport.isRunning()
        }
    }
    public func stop() async {
        stopped = true
        approvalHmacKey.withLock { key in
            Places.zeroize(&key)
            key = Data()
        }
        await transport.stop()
    }
    private struct RPCReq<P: Encodable>: Encodable {
        let type = "request"
        let schemaVersion: Int
        let opId, walletId, network, routeEpoch, op: String
        let sessionGeneration: UInt64
        let params: P
    }
    private struct RPCErr: Decodable { let code, message: String }
    private struct RPCRes<R: Decodable>: Decodable {
        let schemaVersion: Int
        let opId: String
        let ok: Bool
        let result: R?
        let error: RPCErr?
    }
    public func call<P: Encodable, R: Decodable>(_ op: AztecRPCOp, params: P) async throws -> R {
        guard !stopped else { throw AztecWalletError.stopped }
        if op == .SignAndPersist, let beforeProving { await beforeProving() }
        let opId = UUID().uuidString
        var reqBytes = try JSONEncoder().encode(RPCReq(schemaVersion: Self.schemaVersion, opId: opId, walletId: walletId, network: network.rawValue, routeEpoch: routeEpoch, op: op.rawValue, sessionGeneration: sessionGeneration, params: params))
        defer { Places.zeroize(&reqBytes) }
        var reply = try await transport.sendRequest(reqBytes, opId, broker)
        defer { Places.zeroize(&reply) }
        let decoded = try JSONDecoder().decode(RPCRes<R>.self, from: reply)
        guard decoded.schemaVersion == Self.schemaVersion, decoded.opId == opId else { throw AztecWalletError.unreadable }
        if decoded.ok, let res = decoded.result { return res }
        if let err = decoded.error { throw AztecWalletError.worker(code: err.code, message: err.message) }
        throw AztecWalletError.unreadable
    }
    public func openOrCreate(
        create: Bool,
        dbPath: String,
        dbKeyHex: String,
        walletId requestedWalletId: String? = nil,
        accountType: AztecAccountType = .schnorr,
        p256PublicKeyHex: String? = nil
    ) async throws -> AztecAccountSummary {
        guard !stopped else { throw AztecWalletError.stopped }
        let keyHex = approvalKeyHex
        guard keyHex.count == 64 else { throw AztecWalletError.stopped }
        if let requestedWalletId, !requestedWalletId.isEmpty {
            walletId = requestedWalletId
        }
        struct CreateParams: Encodable {
            let dbPath, dbKeyHex, approvalKeyHex, accountType: String
            let p256PublicKeyHex: String?
        }
        struct OpenParams: Encodable { let dbPath, dbKeyHex, approvalKeyHex: String }
        let res: AztecAccountSummary
        if create {
            res = try await call(
                .CreateAccount,
                params: CreateParams(
                    dbPath: dbPath,
                    dbKeyHex: dbKeyHex,
                    approvalKeyHex: keyHex,
                    accountType: accountType.rawValue,
                    p256PublicKeyHex: p256PublicKeyHex
                )
            )
        } else {
            res = try await call(.OpenAccount, params: OpenParams(dbPath: dbPath, dbKeyHex: dbKeyHex, approvalKeyHex: keyHex))
        }
        walletId = res.walletId
        if let gen = res.sessionGeneration { sessionGeneration = gen }
        return res
    }
    public func restoreBackup(
        dbPath: String,
        dbKeyHex: String,
        envelopeBase64: String,
        passphrase: String
    ) async throws -> AztecAccountSummary {
        guard !stopped else { throw AztecWalletError.stopped }
        let keyHex = approvalKeyHex
        guard keyHex.count == 64 else { throw AztecWalletError.stopped }
        struct Params: Encodable {
            let dbPath: String
            let dbKeyHex: String
            let envelopeBase64: String
            let passphrase: String
            let approvalKeyHex: String
        }
        let res: AztecAccountSummary = try await call(
            .RestoreBackup,
            params: Params(
                dbPath: dbPath,
                dbKeyHex: dbKeyHex,
                envelopeBase64: envelopeBase64,
                passphrase: passphrase,
                approvalKeyHex: keyHex
            )
        )
        walletId = res.walletId
        if let gen = res.sessionGeneration { sessionGeneration = gen }
        return res
    }
    public func authorizeAndSign(
        reviewId: String,
        proposalDigest: String,
        ttlSeconds: Int64 = 120,
        requireLiveProof: Bool = true
    ) async throws -> AztecSignedResult {
        guard !stopped else { throw AztecWalletError.stopped }
        var keyCopy = approvalHmacKey.withLock { $0 }
        defer { Places.zeroize(&keyCopy) }
        guard keyCopy.count == 32 else { throw AztecWalletError.stopped }
        struct AuthP: Encodable { let reviewId, approvalToken: String }
        struct SignP: Encodable {
            let reviewId: String
            let requireLiveProof: Bool
        }
        let token = AztecApprovalToken.compute(hmacKey: keyCopy, reviewId: reviewId, proposalDigest: proposalDigest, expiresAt: Int64(Date().timeIntervalSince1970) + ttlSeconds)
        let auth: AztecAck = try await call(.AuthorizePayment, params: AuthP(reviewId: reviewId, approvalToken: token))
        guard auth.authorized == true else { throw AztecWalletError.worker(code: "authorization_failed", message: "Authorization rejected by Aztec helper.") }
        return try await call(.SignAndPersist, params: SignP(reviewId: reviewId, requireLiveProof: requireLiveProof))
    }
}
#endif
