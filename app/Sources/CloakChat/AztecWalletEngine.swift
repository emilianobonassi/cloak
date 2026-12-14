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
        let unbracketed = rawHost.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        guard !unbracketed.contains("%") else { return nil }
        if allowLoopbackHTTP && scheme == "http" && unbracketed == "127.0.0.1" { return c.url }
        var host = unbracketed
        while host.hasSuffix(".") { host.removeLast() }
        guard !host.isEmpty, scheme == "https", !isPrivateOrLocalHost(host) else { return nil }
        return c.url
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

    private static func isPrivateOrLocalHost(_ host: String) -> Bool {
        if host == "localhost" || [".localhost", ".local", ".internal", ".home.arpa"].contains(where: { host.hasSuffix($0) }) {
            return true
        }
        var addr4 = in_addr()
        if inet_pton(AF_INET, host, &addr4) == 1 {
            var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &addr4, &buf, socklen_t(INET_ADDRSTRLEN)) != nil else { return true }
            let canonical = String(decoding: buf.prefix(while: { $0 != 0 }).map(UInt8.init(bitPattern:)), as: UTF8.self)
            guard canonical == host else { return true }
            return isBlockedIPv4(hostOrder: UInt32(bigEndian: addr4.s_addr))
        }
        if inet_aton(host, &addr4) == 1 || isNonCanonicalNumericHost(host) { return true }
        if host.contains(":") {
            var addr6 = in6_addr()
            guard inet_pton(AF_INET6, host, &addr6) == 1 else { return true }
            return isBlockedIPv6(addr6)
        }
        return false
    }

    private static func isNonCanonicalNumericHost(_ host: String) -> Bool {
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard !labels.isEmpty else { return true }
        return labels.allSatisfy { label in
            guard !label.isEmpty else { return false }
            if label.hasPrefix("0x") {
                return label.count > 2 && label.dropFirst(2).allSatisfy { $0.isASCII && $0.isHexDigit }
            }
            return label.allSatisfy { $0.isASCII && $0.isNumber }
        }
    }

    private static func isBlockedIPv4(hostOrder v: UInt32) -> Bool {
        let a = UInt8((v >> 24) & 0xFF)
        let b = UInt8((v >> 16) & 0xFF)
        let c = UInt8((v >> 8) & 0xFF)
        return a == 0 || a == 10 || a == 127 || a >= 224
            || (a == 100 && (64...127).contains(b))
            || (a == 169 && b == 254)
            || (a == 172 && (16...31).contains(b))
            || (a == 192 && b == 168)
            || (a == 192 && b == 0 && (c == 0 || c == 2))
            || (a == 198 && (b == 18 || b == 19))
    }

    private static func isBlockedIPv6(_ addr6: in6_addr) -> Bool {
        let b = withUnsafeBytes(of: addr6) { Array($0) }
        guard b.count == 16 else { return true }
        let head10Zero = b[0..<10].allSatisfy { $0 == 0 }
        if head10Zero && b[10] == 0 && b[11] == 0 { return true }
        let tailV4 = (UInt32(b[12]) << 24) | (UInt32(b[13]) << 16) | (UInt32(b[14]) << 8) | UInt32(b[15])
        if head10Zero && b[10] == 0xFF && b[11] == 0xFF { return isBlockedIPv4(hostOrder: tailV4) }
        if b[0..<8].allSatisfy({ $0 == 0 }) && b[8] == 0xFF && b[9] == 0xFF && b[10] == 0 && b[11] == 0 { return isBlockedIPv4(hostOrder: tailV4) }
        if b[0] == 0x00 && b[1] == 0x64 && b[2] == 0xFF && b[3] == 0x9B {
            return (b[4] == 0x00 && b[5] == 0x01) || isBlockedIPv4(hostOrder: tailV4)
        }
        if b[0] == 0x20 && b[1] == 0x02 {
            let v4 = (UInt32(b[2]) << 24) | (UInt32(b[3]) << 16) | (UInt32(b[4]) << 8) | UInt32(b[5])
            if isBlockedIPv4(hostOrder: v4) { return true }
        }
        return (b[0] & 0xFE) == 0xFC || (b[0] == 0xFE && (b[1] & 0x80) == 0x80) || b[0] == 0xFF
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
    case CreatePaymentRequest, InspectRequest, PrepareAction, AuthorizePayment, SignAndPersist, Submit, Reconcile, ExportBackup, Disconnect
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
        let pipe = try PipeActor(spawned: spawned)
        return Self(sendRequest: { try await pipe.exchange($0, opId: $1, broker: $2) }, stop: { await pipe.stop() }, isRunning: { await pipe.running })
    }
    private struct OwnedReaderHandles: @unchecked Sendable {
        let stdout: FileHandle
        let wakeRead: FileHandle
    }
    private struct UncheckedProcessBox: @unchecked Sendable {
        let process: Process
    }
    private final class PipeResources: @unchecked Sendable {
        let process: Process
        let stdin: FileHandle
        let wakeWrite: FileHandle
        private struct QueueState {
            var closed = false
            var buffered: [Data] = []
            var readers: [CheckedContinuation<Data?, Never>] = []
        }
        private let state = OSAllocatedUnfairLock(initialState: QueueState())
        init(process: Process, stdin: FileHandle, wakeWrite: FileHandle) {
            self.process = process
            self.stdin = stdin
            self.wakeWrite = wakeWrite
        }
        var isRunning: Bool { !state.withLock { $0.closed } && process.isRunning }
        func yieldLine(_ line: Data) {
            let reader: CheckedContinuation<Data?, Never>? = state.withLock { s in
                guard !s.closed else { return nil }
                if !s.readers.isEmpty { return s.readers.removeFirst() }
                s.buffered.append(line)
                return nil
            }
            if let reader {
                reader.resume(returning: line)
            } else if !isRunning {
                var copy = line
                Places.zeroize(&copy)
            }
        }
        func finishLines() {
            let readers: [CheckedContinuation<Data?, Never>] = state.withLock { s in
                s.closed = true
                for i in s.buffered.indices { Places.zeroize(&s.buffered[i]) }
                s.buffered.removeAll()
                let pending = s.readers
                s.readers.removeAll()
                return pending
            }
            readers.forEach { $0.resume(returning: nil) }
        }
        func nextLine() async -> Data? {
            await withCheckedContinuation { cont in
                let immediate: (ready: Bool, value: Data?) = state.withLock { s in
                    if !s.buffered.isEmpty { return (true, s.buffered.removeFirst()) }
                    if s.closed { return (true, nil) }
                    s.readers.append(cont)
                    return (false, nil)
                }
                if immediate.ready { cont.resume(returning: immediate.value) }
            }
        }
        func terminate() {
            let (first, readers): (Bool, [CheckedContinuation<Data?, Never>]) = state.withLock { s in
                if s.closed { return (false, []) }
                s.closed = true
                for i in s.buffered.indices { Places.zeroize(&s.buffered[i]) }
                s.buffered.removeAll()
                let pending = s.readers
                s.readers.removeAll()
                return (true, pending)
            }
            readers.forEach { $0.resume(returning: nil) }
            guard first else { return }
            var byte: UInt8 = 1
            _ = Darwin.write(wakeWrite.fileDescriptor, &byte, 1)
            try? wakeWrite.close()
            try? stdin.close()
            if process.isRunning {
                process.terminate()
                let box = UncheckedProcessBox(process: process)
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + .milliseconds(250)) {
                    let pid = box.process.processIdentifier
                    if box.process.isRunning && pid > 0 {
                        _ = Darwin.kill(pid, SIGKILL)
                    }
                }
            }
        }
        deinit { terminate() }
    }
    private actor PipeActor {
        private let resources: PipeResources
        private var busy = false
        private var waiters: [CheckedContinuation<Void, Never>] = []
        init(spawned: SandboxedWalletProcess.Spawned) throws(AztecWalletError) {
            let wake = Pipe()
            guard fcntl(wake.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else {
                try? spawned.stdin.close()
                try? spawned.stdout.close()
                if spawned.process.isRunning { spawned.process.terminate() }
                throw .stopped
            }
            let res = PipeResources(process: spawned.process, stdin: spawned.stdin, wakeWrite: wake.fileHandleForWriting)
            self.resources = res
            let handles = OwnedReaderHandles(stdout: spawned.stdout, wakeRead: wake.fileHandleForReading)
            DispatchQueue(label: "sh.regents.cloak.aztec.transport.io").async {
                var readBuf = [UInt8](repeating: 0, count: 65_536)
                var lineBuf = Data()
                defer {
                    Places.zeroize(&lineBuf)
                    Places.zeroize(&readBuf)
                    try? handles.stdout.close()
                    try? handles.wakeRead.close()
                    res.finishLines()
                }
                let outFD = handles.stdout.fileDescriptor
                let wakeFD = handles.wakeRead.fileDescriptor
                while true {
                    var pfds = [
                        pollfd(fd: outFD, events: Int16(POLLIN | POLLHUP | POLLERR), revents: 0),
                        pollfd(fd: wakeFD, events: Int16(POLLIN | POLLHUP | POLLERR), revents: 0),
                    ]
                    let pr = Darwin.poll(&pfds, 2, -1)
                    if pr < 0 {
                        if errno == EINTR { continue }
                        break
                    }
                    if pfds[1].revents != 0 { break }
                    if (pfds[0].revents & Int16(POLLIN | POLLHUP | POLLERR)) != 0 {
                        let n = Darwin.read(outFD, &readBuf, readBuf.count)
                        if n > 0 {
                            lineBuf.append(contentsOf: readBuf[0..<n])
                            readBuf.withUnsafeMutableBytes { raw in
                                if let base = raw.baseAddress { _ = Darwin.memset_s(base, raw.count, 0, n) }
                            }
                            if lineBuf.count > 16 << 20 { break }
                            while let nl = lineBuf.firstIndex(of: 0x0A) {
                                let count = lineBuf.distance(from: lineBuf.startIndex, to: nl)
                                let line = Data(lineBuf[lineBuf.startIndex..<nl])
                                lineBuf.withUnsafeMutableBytes { raw in
                                    if let base = raw.baseAddress { _ = Darwin.memset_s(base, raw.count, 0, count + 1) }
                                }
                                lineBuf.removeFirst(count + 1)
                                if lineBuf.isEmpty { lineBuf = Data() }
                                res.yieldLine(line)
                            }
                        } else if n == 0 || errno != EINTR {
                            break
                        }
                    }
                }
            }
        }
        deinit { resources.terminate() }
        var running: Bool { resources.isRunning }
        func stop() {
            resources.terminate()
            waiters.forEach { $0.resume() }
            waiters.removeAll()
        }
        private func writeLine(_ data: Data) throws {
            var payload = data
            payload.append(0x0A)
            defer { Places.zeroize(&payload) }
            guard running else { throw AztecWalletError.stopped }
            do { try resources.stdin.write(contentsOf: payload) } catch {
                stop()
                throw AztecWalletError.stopped
            }
        }
        func exchange(_ line: Data, opId: String, broker: @escaping BrokerHandler) async throws -> Data {
            if busy { await withCheckedContinuation { waiters.append($0) } }
            busy = true
            defer {
                if !waiters.isEmpty { waiters.removeFirst().resume() } else { busy = false }
            }
            try Task.checkCancellation()
            try writeLine(line)
            let res = resources
            while true {
                let nextLine = await withTaskCancellationHandler {
                    await res.nextLine()
                } onCancel: {
                    res.terminate()
                }
                guard var buf = nextLine else {
                    stop()
                    throw Task.isCancelled ? CancellationError() : AztecWalletError.stopped
                }
                if let req = try? JSONDecoder().decode(AztecBrokerRequest.self, from: buf), req.type == "broker_http" {
                    Places.zeroize(&buf)
                    let reply: AztecBrokerReply
                    if let rejected = AztecBrokerPolicy.rejectDisallowedRequest(req, activeOpId: opId) {
                        reply = rejected
                    } else {
                        reply = await broker(req)
                    }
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
    public func openOrCreate(create: Bool, dbPath: String, dbKeyHex: String) async throws -> AztecAccountSummary {
        guard !stopped else { throw AztecWalletError.stopped }
        let keyHex = approvalKeyHex
        guard keyHex.count == 64 else { throw AztecWalletError.stopped }
        struct Params: Encodable { let dbPath, dbKeyHex, approvalKeyHex: String }
        let res: AztecAccountSummary = try await call(create ? .CreateAccount : .OpenAccount, params: Params(dbPath: dbPath, dbKeyHex: dbKeyHex, approvalKeyHex: keyHex))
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
    public func authorizeAndSign(reviewId: String, proposalDigest: String, ttlSeconds: Int64 = 120) async throws -> AztecSignedResult {
        guard !stopped else { throw AztecWalletError.stopped }
        var keyCopy = approvalHmacKey.withLock { $0 }
        defer { Places.zeroize(&keyCopy) }
        guard keyCopy.count == 32 else { throw AztecWalletError.stopped }
        struct AuthP: Encodable { let reviewId, approvalToken: String }
        struct SignP: Encodable { let reviewId: String }
        let token = AztecApprovalToken.compute(hmacKey: keyCopy, reviewId: reviewId, proposalDigest: proposalDigest, expiresAt: Int64(Date().timeIntervalSince1970) + ttlSeconds)
        let auth: AztecAck = try await call(.AuthorizePayment, params: AuthP(reviewId: reviewId, approvalToken: token))
        guard auth.authorized == true else { throw AztecWalletError.worker(code: "authorization_failed", message: "Authorization rejected by Aztec helper.") }
        return try await call(.SignAndPersist, params: SignP(reviewId: reviewId))
    }
}
#endif
