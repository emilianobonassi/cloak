import CloakControl
import CryptoKit
import Foundation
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
        let s = rawURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty, s.count <= 2_048, let c = URLComponents(string: s), c.user == nil, c.password == nil,
              let scheme = c.scheme?.lowercased(), let rawHost = c.host?.lowercased(), !rawHost.isEmpty else { return nil }
        let host = rawHost.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        if allowLoopbackHTTP && scheme == "http" && host == "127.0.0.1" { return c.url }
        guard scheme == "https", !isPrivateOrLocalHost(host) else { return nil }
        return c.url
    }

    private static func isPrivateOrLocalHost(_ host: String) -> Bool {
        let parts = host.split(separator: ".")
        let priv172 = host.hasPrefix("172.") && parts.count == 4 && (Int(parts[1]).map { (16...31).contains($0) } ?? false)
        return ["localhost", "0.0.0.0", "::", "::1"].contains(host)
            || [".localhost", ".local", ".internal"].contains { host.hasSuffix($0) }
            || ["127.", "10.", "192.168.", "169.254."].contains { host.hasPrefix($0) }
            || priv172
            || (host.contains(":") && ["fc", "fd", "fe8", "fe9", "fea", "feb", "::ffff:"].contains { host.hasPrefix($0) })
    }
}

public enum AztecWalletError: Error, LocalizedError, Equatable, Sendable {
    case mainnetDisabled, keychain, offline, packNotInstalled, stopped, unreadable
    case pinVerificationFailed(String), worker(code: String, message: String)
    public var errorDescription: String? {
        switch self {
        case .mainnetDisabled: "Aztec Mainnet is compile-locked off until independent audit completes."
        case .keychain: "Cloak couldn’t access this Mac’s Keychain for Aztec custody."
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
    public let type: String
    public let id: UInt64
    public let role, opId, method, url: String
    public let headers: [String: String]
    public let bodyBase64: String?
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
    public func delete(network: AztecNetwork) throws(AztecWalletError) {
        let s = backing.delete(service: serviceName(for: network), account: dbKeyAccount)
        guard s == errSecSuccess || s == errSecItemNotFound else { throw .keychain }
    }
}

public enum AztecRPCOp: String, Codable, Sendable, CaseIterable {
    case Capabilities, CreateAccount, RestoreBackup, OpenAccount, LockAccount, SyncState, Balances
    case CreatePaymentRequest, InspectRequest, PrepareAction, AuthorizePayment, SignAndPersist, Submit, Reconcile, Disconnect
}

public struct AztecAccountSummary: Codable, Equatable, Sendable {
    public let walletId, network, accountAddress, status: String
    public let sessionGeneration: UInt64?
    public let pendingTxHashes: [String]?
}

public struct AztecSignedResult: Codable, Equatable, Sendable {
    public let reviewId, txHash: String
    public let durablyPersisted: Bool
}

public struct AztecSubmitResult: Codable, Equatable, Sendable {
    public let submitted, outcomeUnknown: [String]
}

public struct AztecAck: Codable, Equatable, Sendable {
    public let ok, locked, authorized: Bool?
}

public struct AztecTransport: Sendable {
    public typealias BrokerHandler = @Sendable (AztecBrokerRequest) async -> AztecBrokerReply
    public let sendRequest: @Sendable (Data, @escaping BrokerHandler) async throws -> Data
    public let stop: @Sendable () async -> Void
    public let isRunning: @Sendable () async -> Bool
    public init(sendRequest: @escaping @Sendable (Data, @escaping BrokerHandler) async throws -> Data, stop: @escaping @Sendable () async -> Void = {}, isRunning: @escaping @Sendable () async -> Bool = { true }) {
        self.sendRequest = sendRequest
        self.stop = stop
        self.isRunning = isRunning
    }
    public static func sandboxPolicy(dataDirectory: URL) throws(AztecWalletError) -> String {
        let canonical = dataDirectory.resolvingSymlinksInPath().standardizedFileURL.path
        let unsafe = canonical.utf8.contains { $0 < 0x20 || $0 == 0x22 || $0 == 0x5C || $0 == 0x28 || $0 == 0x29 }
        guard canonical.hasPrefix("/"), !unsafe else { throw .stopped }
        return SandboxedWalletProcess.sandboxPolicy(tunnelPort: nil) + "(deny file-write*)(allow file-write* (literal \"/dev/null\"))(allow file-write* (subpath \"\(canonical)\"))"
    }
    public static func sandboxed(binaryURL: URL, expectedSHA256: String, dataDirectory: URL) throws(AztecWalletError) -> Self {
        do { try SandboxedZcashTransport.verifyBinaryPin(at: binaryURL, expectedSHA256: expectedSHA256) } catch { throw .pinVerificationFailed(error.localizedDescription) }
        let policy = try sandboxPolicy(dataDirectory: dataDirectory)
        let env = ["HOME": dataDirectory.path, "TMPDIR": dataDirectory.appending(path: "tmp").path, "CLOAK_AZTEC_DATA_DIR": dataDirectory.path]
        let spawned: SandboxedWalletProcess.Spawned
        do { spawned = try SandboxedWalletProcess.spawn(binaryPath: binaryURL.path, policy: policy, env: env) } catch { throw .stopped }
        let pipe = PipeActor(spawned: spawned)
        return Self(sendRequest: { try await pipe.exchange($0, broker: $1) }, stop: { await pipe.stop() }, isRunning: { await pipe.running })
    }
    private struct OwnedHandle: @unchecked Sendable { let raw: FileHandle }
    private actor PipeActor {
        private let process: Process
        private let stdinHandle: FileHandle
        private let readerTask: Task<Void, Never>
        private var linesIter: AsyncStream<Data>.AsyncIterator
        private var closed = false
        private var busy = false
        private var waiters: [CheckedContinuation<Void, Never>] = []
        init(spawned: SandboxedWalletProcess.Spawned) {
            let (stream, cont) = AsyncStream<Data>.makeStream()
            let out = OwnedHandle(raw: spawned.stdout)
            self.process = spawned.process
            self.stdinHandle = spawned.stdin
            self.linesIter = stream.makeAsyncIterator()
            self.readerTask = Task.detached(priority: .userInitiated) {
                defer { try? out.raw.close() }
                var iter = out.raw.bytes.makeAsyncIterator()
                var buf = Data()
                while let b = try? await iter.next() {
                    if b == 0x0A {
                        cont.yield(buf)
                        Places.zeroize(&buf)
                        buf = Data()
                    } else {
                        guard buf.count < 16 << 20 else { break }
                        buf.append(b)
                    }
                }
                Places.zeroize(&buf)
                cont.finish()
            }
        }
        var running: Bool { !closed && process.isRunning }
        func stop() {
            guard !closed else { return }
            closed = true
            try? stdinHandle.close()
            if process.isRunning { process.terminate() }
            readerTask.cancel()
            waiters.forEach { $0.resume() }
            waiters.removeAll()
        }
        private func writeLine(_ data: Data) throws {
            var payload = data
            payload.append(0x0A)
            defer { Places.zeroize(&payload) }
            guard running else { throw AztecWalletError.stopped }
            do { try stdinHandle.write(contentsOf: payload) } catch {
                stop()
                throw AztecWalletError.stopped
            }
        }
        func exchange(_ line: Data, broker: @escaping BrokerHandler) async throws -> Data {
            if busy { await withCheckedContinuation { waiters.append($0) } }
            busy = true
            defer {
                if !waiters.isEmpty { waiters.removeFirst().resume() } else { busy = false }
            }
            try writeLine(line)
            var iter = linesIter
            defer { linesIter = iter }
            while true {
                guard var buf = await iter.next() else {
                    stop()
                    throw AztecWalletError.stopped
                }
                if let req = try? JSONDecoder().decode(AztecBrokerRequest.self, from: buf), req.type == "broker_http" {
                    Places.zeroize(&buf)
                    let reply = AztecBrokerRequest.allowedRoles.contains(req.role) ? await broker(req) : .failure(id: req.id, code: "disallowed_role", message: "Unknown broker role.")
                    var enc = try JSONEncoder().encode(reply)
                    defer { Places.zeroize(&enc) }
                    try writeLine(enc)
                    continue
                }
                return buf
            }
        }
    }
}

public actor AztecWalletEngine {
    public static let schemaVersion = 1
    public struct EmptyParams: Encodable { public init() {} }
    private let transport: AztecTransport
    private let broker: AztecTransport.BrokerHandler
    private let beforeProving: (@Sendable () async -> Void)?
    private var approvalHmacKey: Data
    public let network: AztecNetwork
    public private(set) var walletId, routeEpoch: String
    public private(set) var sessionGeneration: UInt64
    public init(transport: AztecTransport, network: AztecNetwork, walletId: String = "default", sessionGeneration: UInt64 = 1, routeEpoch: String = UUID().uuidString, broker: @escaping AztecTransport.BrokerHandler, beforeProving: (@Sendable () async -> Void)? = nil) throws(AztecWalletError) {
        if network == .mainnet && !AztecNetwork.isMainnetEnabled { throw .mainnetDisabled }
        self.approvalHmacKey = try aztecRandomKey32()
        self.transport = transport
        self.network = network
        self.walletId = walletId
        self.sessionGeneration = sessionGeneration
        self.routeEpoch = routeEpoch
        self.broker = broker
        self.beforeProving = beforeProving
    }
    public var approvalKeyHex: String { aztecHex(approvalHmacKey) }
    public var isRunning: Bool { get async { await transport.isRunning() } }
    public func stop() async {
        Places.zeroize(&approvalHmacKey)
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
        if op == .SignAndPersist, let beforeProving { await beforeProving() }
        let opId = UUID().uuidString
        var reqBytes = try JSONEncoder().encode(RPCReq(schemaVersion: Self.schemaVersion, opId: opId, walletId: walletId, network: network.rawValue, routeEpoch: routeEpoch, op: op.rawValue, sessionGeneration: sessionGeneration, params: params))
        defer { Places.zeroize(&reqBytes) }
        var reply = try await transport.sendRequest(reqBytes, broker)
        defer { Places.zeroize(&reply) }
        let decoded = try JSONDecoder().decode(RPCRes<R>.self, from: reply)
        guard decoded.schemaVersion == Self.schemaVersion, decoded.opId == opId else { throw AztecWalletError.unreadable }
        if decoded.ok, let res = decoded.result { return res }
        if let err = decoded.error { throw AztecWalletError.worker(code: err.code, message: err.message) }
        throw AztecWalletError.unreadable
    }
    public func openOrCreate(create: Bool, dbPath: String, dbKeyHex: String) async throws -> AztecAccountSummary {
        struct Params: Encodable { let dbPath, dbKeyHex, approvalKeyHex: String }
        let res: AztecAccountSummary = try await call(create ? .CreateAccount : .OpenAccount, params: Params(dbPath: dbPath, dbKeyHex: dbKeyHex, approvalKeyHex: approvalKeyHex))
        walletId = res.walletId
        if let gen = res.sessionGeneration { sessionGeneration = gen }
        return res
    }
    public func authorizeAndSign(reviewId: String, proposalDigest: String, ttlSeconds: Int64 = 120) async throws -> AztecSignedResult {
        struct AuthP: Encodable { let reviewId, approvalToken: String }
        struct SignP: Encodable { let reviewId: String }
        let token = AztecApprovalToken.compute(hmacKey: approvalHmacKey, reviewId: reviewId, proposalDigest: proposalDigest, expiresAt: Int64(Date().timeIntervalSince1970) + ttlSeconds)
        let auth: AztecAck = try await call(.AuthorizePayment, params: AuthP(reviewId: reviewId, approvalToken: token))
        guard auth.authorized == true else { throw AztecWalletError.worker(code: "authorization_failed", message: "Authorization rejected by Aztec helper.") }
        return try await call(.SignAndPersist, params: SignP(reviewId: reviewId))
    }
}
