// Native macOS facade over `cloak-core::secrets_broker` (via `CloakFFI`).
// Built on the design, security model, and wire protocol of nearai/op-broker (MIT License).
// Original project: https://github.com/nearai/op-broker (Copyright (c) 2026 op-broker contributors).

import CloakFFI
import Darwin
import Foundation

public struct SecretsBrokerPolicy: Codable, Equatable, Sendable {
    public struct KeySetting: Codable, Equatable, Sendable {
        public var cacheSeconds: Double?
        public var gitSigningOnly: Bool

        private enum CodingKeys: String, CodingKey {
            case cacheSeconds = "cache_seconds"
            case gitSigningOnly = "git_signing_only"
        }

        public init(cacheSeconds: Double? = nil, gitSigningOnly: Bool = false) {
            self.cacheSeconds = cacheSeconds
            self.gitSigningOnly = gitSigningOnly
        }

        public init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            cacheSeconds = try c.decodeIfPresent(Double.self, forKey: .cacheSeconds)
            gitSigningOnly = try c.decodeIfPresent(Bool.self, forKey: .gitSigningOnly) ?? false
        }
    }

    public var hostLabel: String
    public var opPath: String
    public var allowedVaults: [String]
    public var sshKeys: [String]
    public var keySettings: [String: KeySetting]
    public var approvalCacheSeconds: Double
    public var sshApprovalMaxMinutes: Int
    public var approvalTimeoutSeconds: Int
    public var error: String?

    private enum CodingKeys: String, CodingKey {
        case hostLabel = "host_label"
        case opPath = "op_path"
        case allowedVaults = "allowed_vaults"
        case sshKeys = "ssh_keys"
        case keySettings = "key_settings"
        case approvalCacheSeconds = "approval_cache_seconds"
        case sshApprovalMaxMinutes = "ssh_approval_max_minutes"
        case approvalTimeoutSeconds = "approval_timeout_seconds"
        case error
    }

    public static let failClosedDefault = SecretsBrokerPolicy(
        hostLabel: "remote", opPath: "", allowedVaults: [], sshKeys: [],
        keySettings: [:], approvalCacheSeconds: 0, sshApprovalMaxMinutes: 30, approvalTimeoutSeconds: 60, error: nil)

    public static func starter(hostLabel: String = "devbox") -> SecretsBrokerPolicy {
        let cleaned = SecretsBroker.clean(hostLabel, limit: 40)
        return SecretsBrokerPolicy(
            hostLabel: cleaned.isEmpty ? "devbox" : cleaned, opPath: "", allowedVaults: ["Agents"], sshKeys: [],
            keySettings: [:], approvalCacheSeconds: 0, sshApprovalMaxMinutes: 30, approvalTimeoutSeconds: 60, error: nil)
    }

    public func toJSONObject() -> [String: Any] {
        var ks: [String: Any] = [:]
        for (k, v) in keySettings {
            var obj: [String: Any] = [:]
            if let c = v.cacheSeconds { obj["cache_seconds"] = c }
            if v.gitSigningOnly { obj["git_signing_only"] = true }
            if !obj.isEmpty { ks[k] = obj }
        }
        return [
            "host_label": hostLabel, "op_path": opPath, "allowed_vaults": allowedVaults, "ssh_keys": sshKeys,
            "key_settings": ks, "approval_cache_seconds": approvalCacheSeconds,
            "ssh_approval_max_minutes": sshApprovalMaxMinutes, "approval_timeout_seconds": approvalTimeoutSeconds,
        ]
    }
}

public struct SecretsBrokerApprovalSnapshot: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let hosts: [String]
    public let keys: [String]
    public let why: String
    public let secondsLeft: Int
}

public struct SecretsBrokerKnownHost: Codable, Identifiable, Equatable, Sendable {
    public var id: String { "\(alias):\(fingerprint)" }
    public let alias: String
    public let allNames: [String]
    public let keyType: String
    public let fingerprint: String
    public let rawLine: String

    private enum CodingKeys: String, CodingKey { case alias, allNames, keyType, fingerprint, rawLine }
}

public struct SecretsBrokerAuditEntry: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let ts: String
    public let kind: String
    public let decision: String
    public let host: String
    public let summary: String
    public let detail: String?
}

public final class SecretsBroker: @unchecked Sendable {
    public typealias ApproverFn = @Sendable (_ reason: String, _ timeoutSeconds: Int) -> (approved: Bool, detail: String)
    public typealias OpReadFn = @Sendable (_ opPath: String, _ ref: String) -> Result<String, SecretsBrokerError>
    public struct SecretsBrokerError: Error, LocalizedError, Sendable {
        public let message: String
        public init(_ message: String) { self.message = message }
        public var errorDescription: String? { message }
    }

    public static let maxRefs = 20, maxRefLen = 200, maxSecretsText = 320, maxWhy = 100
    public static let maxHostsText = 160, maxKeysText = 120, maxPromptLen = 520

    public let baseDir: URL
    public let upstreamAgentPath: String
    public let userSSHConfigPath: String
    public let userSSHKnownHostsPath: String
    public let maxAuditBytes: Int
    public var policyURL: URL { baseDir.appending(path: "policy.json") }
    public var auditURL: URL { baseDir.appending(path: "audit.log") }
    public var knownHostsURL: URL { baseDir.appending(path: "known_hosts") }
    public var secretsSocketURL: URL { baseDir.appending(path: "secrets.sock") }
    public var agentSocketURL: URL { baseDir.appending(path: "agent.sock") }

    private let handle: CloakFFIHandle
    private let wallClock: (@Sendable () -> TimeInterval)?
    private let monoClock: (@Sendable () -> TimeInterval)?

    private struct OpenCfg: Encodable {
        let baseDir, upstreamAgentPath, userSshConfigPath, userSshKnownHostsPath: String
        let maxAuditBytes: UInt64
        let useHostOpRead: Bool
        let initialWall, initialMono: Double?
    }
    private struct PollRes: Decodable {
        struct Callback: Decodable {
            struct Payload: Decodable { let reason: String?; let timeoutSeconds: Int?; let opPath, ref: String? }
            let id: UInt64; let kind: String; let payload: Payload
        }
        let closed: Bool; let stateChanged: Bool?; let callback: Callback?
    }
    private struct OkRes: Decodable { let ok: Bool? }
    private struct RunningRes: Decodable { let running: Bool }
    private struct RevokedRes: Decodable { let revoked: Bool }
    private struct DeliveredRes: Decodable { let delivered: Bool }

    public init(
        baseDir: URL = SecretsBroker.defaultBaseDir,
        upstreamAgentPath: String = SecretsBroker.defaultUpstreamAgentPath,
        userSSHConfigPath: String = FileManager.default.homeDirectoryForCurrentUser.appending(path: ".ssh/config").path,
        userSSHKnownHostsPath: String = FileManager.default.homeDirectoryForCurrentUser.appending(path: ".ssh/known_hosts").path,
        maxAuditBytes: Int = 10 * 1024 * 1024,
        approver: @escaping ApproverFn,
        opRead: OpReadFn? = nil,
        wallClock: (@Sendable () -> TimeInterval)? = nil,
        monoClock: (@Sendable () -> TimeInterval)? = nil,
        onStateChange: (@Sendable () -> Void)? = nil
    ) {
        self.baseDir = baseDir
        self.upstreamAgentPath = upstreamAgentPath
        self.userSSHConfigPath = userSSHConfigPath
        self.userSSHKnownHostsPath = userSSHKnownHostsPath
        self.maxAuditBytes = maxAuditBytes
        self.wallClock = wallClock
        self.monoClock = monoClock
        let cfg = OpenCfg(
            baseDir: baseDir.path, upstreamAgentPath: upstreamAgentPath,
            userSshConfigPath: userSSHConfigPath, userSshKnownHostsPath: userSSHKnownHostsPath,
            maxAuditBytes: UInt64(max(0, maxAuditBytes)), useHostOpRead: opRead != nil,
            initialWall: wallClock?(), initialMono: monoClock?()
        )
        let h = try! CloakFFIHandle(kind: "secrets_broker", config: cfg)
        self.handle = h
        Self.startCallbackPump(handle: h, approver: approver, opRead: opRead, onStateChange: onStateChange)
    }

    deinit { handle.close() }

    private static func startCallbackPump(
        handle: CloakFFIHandle, approver: @escaping ApproverFn, opRead: OpReadFn?, onStateChange: (@Sendable () -> Void)?
    ) {
        struct PollReq: Encodable { let timeoutMs: UInt64 }
        struct ApproveResp: Encodable { let id: UInt64; let response: Body; struct Body: Encodable { let approved: Bool; let detail: String } }
        struct OpReadResp: Encodable { let id: UInt64; let response: Body; struct Body: Encodable { let value, error: String? } }
        DispatchQueue.global(qos: .utility).async {
            while let res: PollRes = try? handle.call("poll_callback", params: PollReq(timeoutMs: 500)), !res.closed {
                if res.stateChanged == true { onStateChange?() }
                guard let cb = res.callback else { continue }
                DispatchQueue.global(qos: .userInitiated).async {
                    if cb.kind == "approve" {
                        let (ok, detail) = approver(cb.payload.reason ?? "", cb.payload.timeoutSeconds ?? 60)
                        let _: DeliveredRes? = try? handle.call("respond_callback", params: ApproveResp(id: cb.id, response: .init(approved: ok, detail: detail)))
                    } else if cb.kind == "op_read", let opRead {
                        let body: OpReadResp.Body = switch opRead(cb.payload.opPath ?? "op", cb.payload.ref ?? "") {
                        case .success(let v): .init(value: v, error: nil)
                        case .failure(let e): .init(value: nil, error: e.message)
                        }
                        let _: DeliveredRes? = try? handle.call("respond_callback", params: OpReadResp(id: cb.id, response: body))
                    }
                }
            }
        }
    }

    private func syncClocks() {
        guard wallClock != nil || monoClock != nil else { return }
        struct Req: Encodable { let wall, mono: Double }
        let w = wallClock?() ?? Date().timeIntervalSince1970
        let m = monoClock?() ?? (Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) / 1_000_000_000.0)
        let _: OkRes? = try? handle.call("set_clocks", params: Req(wall: w, mono: m))
    }

    private func wrapError<T>(_ work: () throws -> T) throws -> T {
        do { return try work() }
        catch let e as CloakFFIError { throw SecretsBrokerError(e.message) }
    }

    public static var defaultBaseDir: URL { FileManager.default.homeDirectoryForCurrentUser.appending(path: ".local/share/op-broker", directoryHint: .isDirectory) }
    public static var defaultUpstreamAgentPath: String { FileManager.default.homeDirectoryForCurrentUser.appending(path: "Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock").path }
    public var isRunning: Bool { (try? handle.call("is_running") as RunningRes)?.running ?? false }

    public func ensureStateFiles(starterHostLabel: String = "devbox") throws {
        struct Req: Encodable { let starterHostLabel: String }
        _ = try wrapError { try handle.call("ensure_state_files", params: Req(starterHostLabel: starterHostLabel)) as OkRes }
    }

    public func start(starterHostLabel: String = "devbox") throws {
        syncClocks()
        struct Req: Encodable { let starterHostLabel: String }
        _ = try wrapError { try handle.call("start", params: Req(starterHostLabel: starterHostLabel)) as RunningRes }
    }

    public func stop() { let _: RunningRes? = try? handle.call("stop") }
    public func revokeAllApprovals() { let _: RevokedRes? = try? handle.call("revoke_all_approvals") }

    @discardableResult
    public func revokeApproval(id: String) -> Bool {
        syncClocks()
        struct Req: Encodable { let id: String }
        return (try? handle.call("revoke_approval", params: Req(id: id)) as RevokedRes)?.revoked ?? false
    }

    public func activeTimedApprovals() -> [SecretsBrokerApprovalSnapshot] {
        syncClocks()
        return (try? handle.call("active_timed_approvals")) ?? []
    }

    public func loadPolicy() -> SecretsBrokerPolicy { (try? handle.call("load_policy")) ?? .failClosedDefault }

    public func savePolicy(_ policy: SecretsBrokerPolicy) throws {
        struct Req: Encodable { let policy: SecretsBrokerPolicy }
        _ = try wrapError { try handle.call("save_policy", params: Req(policy: policy)) as OkRes }
    }

    public func listKnownHosts() -> [SecretsBrokerKnownHost] { (try? handle.call("list_known_hosts")) ?? [] }

    public func removeKnownHost(alias: String) throws {
        struct Req: Encodable { let alias: String }
        _ = try wrapError { try handle.call("remove_known_host", params: Req(alias: alias)) as OkRes }
    }

    public func addKnownHostLine(alias: String, line: String, replace: Bool = false) throws {
        struct Req: Encodable {
            let alias: String
            let line: String
            let replace: Bool
        }
        _ = try wrapError {
            try handle.call("add_known_host_line", params: Req(alias: alias, line: line, replace: replace)) as OkRes
        }
    }

    public func recentAuditEntries(limit: Int = 20) -> [SecretsBrokerAuditEntry] {
        struct Req: Encodable { let limit: Int }
        return (try? handle.call("recent_audit_entries", params: Req(limit: limit))) ?? []
    }

    public func processSecretsRequest(_ req: [String: Any], clientFD: Int32 = -1) -> [String: Any] {
        syncClocks()
        guard let reqData = try? JSONSerialization.data(withJSONObject: req, options: [.withoutEscapingSlashes]),
              let reqStr = String(data: reqData, encoding: .utf8) else {
            return ["ok": false, "error": "bad request: invalid JSON"]
        }
        var hungUp = false
        if clientFD >= 0 {
            var b: UInt8 = 0
            let n = Darwin.recv(clientFD, &b, 1, MSG_PEEK | MSG_DONTWAIT)
            hungUp = n == 0 || (n < 0 && errno != EAGAIN && errno != EWOULDBLOCK)
        }
        struct Req: Encodable { let requestJson: String; let clientHungUp: Bool }
        struct Res: Decodable { let responseJson: String }
        guard let res: Res = try? handle.call("process_secrets_request", params: Req(requestJson: reqStr, clientHungUp: hungUp)),
              let outData = res.responseJson.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: outData)) as? [String: Any] else {
            return ["ok": false, "error": "broker unavailable"]
        }
        return obj
    }

    public struct ClientScripts: Decodable, Sendable {
        public let agentInstructions: String
        public let gitSshSign: String
        public let opRemote: String
    }

    public static func clientScripts() throws -> ClientScripts {
        let scripts: ClientScripts = try CloakFFI.invoke("secrets_broker.client_scripts")
        guard !scripts.opRemote.isEmpty, !scripts.gitSshSign.isEmpty, !scripts.agentInstructions.isEmpty else {
            throw SecretsBrokerError("Secrets broker client scripts returned empty content from FFI.")
        }
        return scripts
    }

    public static func clean(_ text: String, limit: Int) -> String {
        struct Req: Encodable { let text: String; let limit: Int }; struct Res: Decodable { let text: String }
        return (try? CloakFFI.invoke("secrets_broker.clean", params: Req(text: text, limit: limit)) as Res)?.text ?? ""
    }

    public static func resolveOpPath(configured: String = "") -> String? {
        struct Req: Encodable { let configured: String }; struct Res: Decodable { let path: String? }
        return (try? CloakFFI.invoke("secrets_broker.resolve_op_path", params: Req(configured: configured)) as Res)?.path
    }

    public static func defaultOpRead(opPath: String, ref: String) -> Result<String, SecretsBrokerError> {
        let proc = Process(); proc.executableURL = URL(filePath: opPath); proc.arguments = ["read", "--no-newline", ref]
        let outPipe = Pipe(), errPipe = Pipe(); proc.standardOutput = outPipe; proc.standardError = errPipe
        do { try proc.run() } catch { return .failure(.init("1Password CLI not found at '\(opPath)'")) }
        let outData = outPipe.fileHandleForReading.readDataToEndOfFile(), errData = errPipe.fileHandleForReading.readDataToEndOfFile()
        proc.waitUntilExit()
        if proc.terminationStatus != 0 {
            let errText = String(decoding: errData, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            return .failure(.init(errText.split(separator: "\n").last.map(String.init) ?? "op exit \(proc.terminationStatus)"))
        }
        return .success(String(decoding: outData, as: UTF8.self))
    }

    public static func fingerprint(_ blob: Data) -> String {
        struct Req: Encodable { let blobBase64: String }; struct Res: Decodable { let fingerprint: String }
        return (try? CloakFFI.invoke("secrets_broker.fingerprint", params: Req(blobBase64: blob.base64EncodedString())) as Res)?.fingerprint ?? ""
    }

    public static func sshsigNamespace(_ signRequest: Data) -> String? {
        struct Req: Encodable { let signRequestBase64: String }; struct Res: Decodable { let namespace: String? }
        return (try? CloakFFI.invoke("secrets_broker.sshsig_namespace", params: Req(signRequestBase64: signRequest.base64EncodedString())) as Res)?.namespace
    }

    public static func loginTarget(_ signRequest: Data) -> (hostFingerprint: String, user: String)? {
        struct Req: Encodable { let signRequestBase64: String }; struct Res: Decodable { let hostFingerprint, user: String }
        guard let r: Res = try? CloakFFI.invoke("secrets_broker.login_target", params: Req(signRequestBase64: signRequest.base64EncodedString())) else { return nil }
        return (r.hostFingerprint, r.user)
    }

    public static func parseKnownHosts(at path: String) -> [SecretsBrokerKnownHost] {
        struct Req: Encodable { let path: String }
        return (try? CloakFFI.invoke("secrets_broker.parse_known_hosts", params: Req(path: path))) ?? []
    }

    public static func getSSHString(_ d: Data, at off: Int) -> (Data, Int)? {
        guard off + 4 <= d.count else { return nil }
        let n = Int((UInt32(d[off]) << 24) | (UInt32(d[off + 1]) << 16) | (UInt32(d[off + 2]) << 8) | UInt32(d[off + 3]))
        guard off + 4 + n <= d.count else { return nil }
        return (d.subdata(in: (off + 4)..<(off + 4 + n)), off + 4 + n)
    }

    public static func putSSHString(_ b: Data) -> Data {
        let v = UInt32(b.count)
        var out = Data([UInt8((v >> 24) & 0xff), UInt8((v >> 16) & 0xff), UInt8((v >> 8) & 0xff), UInt8(v & 0xff)])
        out.append(b)
        return out
    }
}
