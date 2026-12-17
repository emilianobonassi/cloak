import CloakControl
import CloakFFI
import Darwin
import Foundation
import Synchronization

/// Policy governing `MCPFirewallEngine` (backed by `cloak-core::mcp_firewall` via `CloakFFI`).
public struct MCPFirewallPolicy: Codable, Equatable, Sendable {
    public var blockSecretsInRequests: Bool
    public var scrubSecretsInResponses: Bool
    public var maskEntitiesInRequests: Bool
    public var readOnlyMode: Bool
    public var allowedTools: Set<String>
    public var deniedTools: Set<String>
    public var privateTerms: [String]
    public var maxMessageBytes: Int

    public init(
        blockSecretsInRequests: Bool = true,
        scrubSecretsInResponses: Bool = true,
        maskEntitiesInRequests: Bool = false,
        readOnlyMode: Bool = false,
        allowedTools: Set<String> = [],
        deniedTools: Set<String> = [],
        privateTerms: [String] = [],
        maxMessageBytes: Int = 8 * 1024 * 1024
    ) {
        self.blockSecretsInRequests = blockSecretsInRequests
        self.scrubSecretsInResponses = scrubSecretsInResponses
        self.maskEntitiesInRequests = maskEntitiesInRequests
        self.readOnlyMode = readOnlyMode
        self.allowedTools = Set(allowedTools.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }.filter { !$0.isEmpty })
        self.deniedTools = Set(deniedTools.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }.filter { !$0.isEmpty })
        self.privateTerms = privateTerms
        self.maxMessageBytes = maxMessageBytes
    }

    private struct NameReq: Encodable { let name: String }
    private struct MutatingRes: Decodable { let mutating: Bool }

    public static func tokenizeToolName(_ name: String) -> [String] {
        (try? CloakFFI.invoke("mcp_firewall.tokenize_tool_name", params: NameReq(name: name))) ?? []
    }

    public static func isLikelyMutatingTool(_ name: String) -> Bool {
        (try? CloakFFI.invoke("mcp_firewall.is_likely_mutating_tool", params: NameReq(name: name)) as MutatingRes)?.mutating ?? true
    }

    public func toolPolicyRefusal(for toolName: String) -> String? {
        let normalized = toolName.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !normalized.isEmpty else { return "empty tool name" }
        if deniedTools.contains(normalized) { return "tool is explicitly denied by --deny-tools" }
        if !allowedTools.isEmpty { return allowedTools.contains(normalized) ? nil : "tool is not in --allow-tools allowlist" }
        if readOnlyMode && Self.isLikelyMutatingTool(toolName) {
            return "blocked by --read-only policy (mutating/side-effecting tool)"
        }
        return nil
    }
}

public struct MCPAuditEntry: Codable, Equatable, Sendable {
    public let timestamp: String
    public let serverName: String
    public let direction: String
    public let method: String
    public let toolName: String?
    public let verdict: String
    public let secretKinds: [String]
    public let redactionCount: Int
    public let payloadSHA256Prefix: String
    public let durationMicros: Int
}

public enum MCPFirewallDecision: Equatable, Sendable {
    case forward(Data, audit: MCPAuditEntry?)
    case blockWithResponse(Data, audit: MCPAuditEntry)
    case drop(audit: MCPAuditEntry)
}

/// Thread-safe stdio MCP JSON-RPC 2.0 firewall engine delegating to `cloak-core::mcp_firewall` via `CloakFFIHandle`.
public final class MCPFirewallEngine: Sendable {
    public let policy: MCPFirewallPolicy
    public let serverName: String
    private let handle: CloakFFIHandle?

    private struct OpenCfg: Encodable { let policy: MCPFirewallPolicy; let serverName: String }
    private struct LineReq: Encodable { let lineBase64: String }
    private struct WireDecision: Decodable {
        let kind: String; let payloadBase64: String?; let responseBase64: String?; let audit: MCPAuditEntry?
    }
    private struct SnippetReq: Encodable {
        let cloakPath: String; let serverName: String; let upstreamCommand: [String]; let policyFlags: [String]
    }
    private struct SnippetRes: Decodable { let snippet: String }

    public init(policy: MCPFirewallPolicy = MCPFirewallPolicy(), serverName: String) {
        self.policy = policy
        let base = URL(fileURLWithPath: serverName).lastPathComponent
        let clean = base.isEmpty ? "mcp-server" : base
        self.serverName = clean
        self.handle = try? CloakFFIHandle(kind: "mcp_firewall", config: OpenCfg(policy: policy, serverName: clean))
    }

    public func inspectClientMessage(_ line: Data) -> MCPFirewallDecision {
        inspect(op: "inspect_client_message", line: line, direction: "request")
    }

    public func inspectServerMessage(_ line: Data) -> MCPFirewallDecision {
        inspect(op: "inspect_server_message", line: line, direction: "response")
    }

    public func dropOversized(direction: String) -> MCPFirewallDecision {
        .drop(audit: MCPAuditEntry(
            timestamp: Date.now.formatted(.iso8601),
            serverName: serverName,
            direction: direction,
            method: "oversized",
            toolName: nil,
            verdict: "blocked_invalid",
            secretKinds: [],
            redactionCount: 0,
            payloadSHA256Prefix: "",
            durationMicros: 0
        ))
    }

    /// Reads newline-delimited frames up to `maxBytes` each. Any line exceeding `maxBytes`
    /// is drained in full through its terminating newline (never forwarding a truncated tail).
    public static func pumpBoundedLines(
        from handle: FileHandle,
        maxBytes: Int,
        shouldStop: () -> Bool = { false },
        onLine: (Data) -> Void,
        onOversized: () -> Void
    ) {
        var buffer = Data()
        var discardingOversized = false
        while !shouldStop(), let chunk = (try? handle.read(upToCount: 64 * 1024)), !chunk.isEmpty {
            var offset = chunk.startIndex
            while offset < chunk.endIndex {
                if discardingOversized {
                    if let nl = chunk[offset...].firstIndex(of: 0x0A) {
                        discardingOversized = false
                        offset = chunk.index(after: nl)
                    } else {
                        offset = chunk.endIndex
                    }
                    continue
                }
                if let nl = chunk[offset...].firstIndex(of: 0x0A) {
                    let segLen = chunk.distance(from: offset, to: nl)
                    if buffer.count + segLen > maxBytes {
                        buffer.removeAll(keepingCapacity: false)
                        onOversized()
                    } else {
                        buffer.append(chunk[offset..<nl])
                        if buffer.last == 0x0D { buffer.removeLast() }
                        if !buffer.isEmpty { onLine(buffer) }
                        buffer.removeAll(keepingCapacity: true)
                    }
                    offset = chunk.index(after: nl)
                } else {
                    let segLen = chunk.distance(from: offset, to: chunk.endIndex)
                    if buffer.count + segLen > maxBytes {
                        buffer.removeAll(keepingCapacity: false)
                        discardingOversized = true
                        onOversized()
                    } else {
                        buffer.append(chunk[offset..<chunk.endIndex])
                    }
                    offset = chunk.endIndex
                }
            }
        }
        if !shouldStop(), !discardingOversized, !buffer.isEmpty {
            if buffer.last == 0x0D { buffer.removeLast() }
            if !buffer.isEmpty { onLine(buffer) }
        }
    }

    private func inspect(op: String, line: Data, direction: String) -> MCPFirewallDecision {
        func makeFallbackAudit() -> MCPAuditEntry {
            MCPAuditEntry(
                timestamp: Date.now.formatted(.iso8601), serverName: serverName, direction: direction,
                method: "unknown", toolName: nil, verdict: "blocked_invalid", secretKinds: [],
                redactionCount: 0, payloadSHA256Prefix: "", durationMicros: 0
            )
        }
        guard let handle,
              let wire: WireDecision = try? handle.call(op, params: LineReq(lineBase64: line.base64EncodedString())) else {
            return .drop(audit: makeFallbackAudit())
        }
        switch wire.kind {
        case "forward":
            let payload = wire.payloadBase64.flatMap { Data(base64Encoded: $0) } ?? line
            return .forward(payload, audit: wire.audit)
        case "blockWithResponse":
            let resp = wire.responseBase64.flatMap { Data(base64Encoded: $0) } ?? Data()
            return .blockWithResponse(resp, audit: wire.audit ?? makeFallbackAudit())
        default:
            return .drop(audit: wire.audit ?? makeFallbackAudit())
        }
    }

    public static func configSnippet(
        cloakExecutable: String = "/Applications/Cloak.app/Contents/MacOS/cloak",
        serverName: String,
        serverCommand: [String],
        policyFlags: [String] = []
    ) -> String {
        (try? CloakFFI.invoke(
            "mcp_firewall.config_snippet",
            params: SnippetReq(cloakPath: cloakExecutable, serverName: serverName, upstreamCommand: serverCommand, policyFlags: policyFlags)
        ) as SnippetRes)?.snippet ?? "{}"
    }
}

/// Owner-only (`0600`) append-only JSONL writer for redacted MCP firewall audit records.
public final class MCPAuditLogger: Sendable {
    public static var defaultLogURL: URL { Places.support.appending(path: "mcp-audit.jsonl") }
    public let logURL: URL
    private let lock = Mutex(())

    public init(logURL: URL = MCPAuditLogger.defaultLogURL) { self.logURL = logURL }

    public func append(_ entry: MCPAuditEntry) {
        let encoder = JSONEncoder(); encoder.outputFormatting = [.sortedKeys]
        guard var data = try? encoder.encode(entry) else { return }
        data.append(0x0A)
        lock.withLock { _ in
            let parent = logURL.deletingLastPathComponent().standardizedFileURL, supportPath = Places.support.standardizedFileURL.path
            if parent.path == supportPath || parent.path.hasPrefix(supportPath + "/") { try? Places.makeOwnerOnly(parent) }
            else { try? FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true) }
            let fd = Darwin.open(logURL.path, O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW, 0o600)
            guard fd >= 0 else { return }
            defer { Darwin.close(fd) }; _ = Darwin.fchmod(fd, 0o600)
            data.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return }
                var written = 0
                while written < raw.count {
                    let n = Darwin.write(fd, base.advanced(by: written), raw.count - written)
                    if n < 0, errno == EINTR { continue }
                    if n <= 0 { break }
                    written += n
                }
            }
        }
    }
}

public enum MCPBridgeError: Error, LocalizedError, Equatable, Sendable {
    case refused(String)
    case transport(String)

    public var errorDescription: String? {
        switch self {
        case .refused(let message), .transport(let message):
            return message
        }
    }
}

/// Policy and HTTP transport helpers for `cloak mcp-bridge` (stdio JSON-RPC 2.0 to Streamable HTTP MCP).
public enum MCPBridgePolicy {
    public static let maxLineBytes = 5 * 1024 * 1024
    public static let maxResponseBytes = 4 * 1024 * 1024

    private struct WiredKeyReq: Encodable {
        let toolId: String
        let home: String
    }

    private struct WiredKeyRes: Decodable {
        let apiKey: String?
    }

    private struct FileConfigSnapshot: Decodable {
        struct FirewallSnapshot: Decodable {
            let securityProfile: String?
            let security_profile: String?
        }

        let firewallSnapshot: FirewallSnapshot?
        let firewall_snapshot: FirewallSnapshot?
        let securityProfile: String?
        let security_profile: String?
        let offlineSessionEnforced: Bool?
        let offline_session_enforced: Bool?

        var resolvedProfile: String? {
            firewallSnapshot?.securityProfile
                ?? firewallSnapshot?.security_profile
                ?? firewall_snapshot?.securityProfile
                ?? firewall_snapshot?.security_profile
                ?? securityProfile
                ?? security_profile
        }

        var resolvedOffline: Bool {
            offlineSessionEnforced ?? offline_session_enforced ?? false
        }
    }

    public static func isLoopbackHTTPURL(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmed),
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = url.host?.lowercased() else {
            return false
        }
        return host == "127.0.0.1" || host == "localhost" || host == "::1" || host == "[::1]"
    }

    public static func resolvedAppSettingsDomain(
        bundleIdentifier: String? = Bundle.main.bundleIdentifier,
        executablePath: String? = CommandLine.arguments.first,
        isDev: Bool = Places.isDev
    ) -> String {
        if let id = bundleIdentifier, id == "sh.regents.cloak" || id.hasPrefix("sh.regents.cloak.") {
            return id
        }
        if let exe = executablePath, !exe.isEmpty {
            let plistURL = URL(fileURLWithPath: exe)
                .resolvingSymlinksInPath()
                .deletingLastPathComponent()
                .deletingLastPathComponent()
                .appendingPathComponent("Info.plist")
            if let data = try? Data(contentsOf: plistURL),
               let dict = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
               let id = dict["CFBundleIdentifier"] as? String,
               id == "sh.regents.cloak" || id.hasPrefix("sh.regents.cloak.") {
                return id
            }
        }
        return isDev ? "sh.regents.cloak.dev" : "sh.regents.cloak"
    }

    public static func readPolicyState(
        configPath: String? = nil,
        suiteName: String? = nil
    ) -> Result<(securityProfile: String, offlineSessionEnforced: Bool), MCPBridgeError> {
        if let path = configPath?.trimmingCharacters(in: .whitespacesAndNewlines), !path.isEmpty {
            do {
                let data = try Data(contentsOf: URL(fileURLWithPath: path))
                let parsed = try JSONDecoder().decode(FileConfigSnapshot.self, from: data)
                let profile = parsed.resolvedProfile?.trimmingCharacters(in: .whitespacesAndNewlines)
                return .success((
                    securityProfile: (profile?.isEmpty == false ? profile! : "privateCloud"),
                    offlineSessionEnforced: parsed.resolvedOffline
                ))
            } catch {
                return .failure(.refused("cloak mcp-bridge: could not read config '\(path)': \(error.localizedDescription)"))
            }
        }
        let domain = suiteName ?? resolvedAppSettingsDomain()
        let defaults = UserDefaults(suiteName: domain) ?? .standard
        let defaultProfile = Places.isWalletPreview ? "localOnly" : "privateCloud"
        let profile = defaults.string(forKey: "securityProfile") ?? defaultProfile
        let offline = defaults.bool(forKey: "offlineSessionEnforced")
        return .success((securityProfile: profile, offlineSessionEnforced: offline))
    }

    public static func validateTarget(
        url: String,
        allowRemoteURL: Bool,
        securityProfile: String,
        offlineSessionEnforced: Bool
    ) -> Result<Bool, MCPBridgeError> {
        let trimmed = url.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let parsed = URL(string: trimmed),
              let scheme = parsed.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              parsed.host != nil else {
            return .failure(.refused("cloak mcp-bridge: invalid MCP bridge URL '\(trimmed)'."))
        }
        if isLoopbackHTTPURL(trimmed) {
            return .success(true)
        }
        if !allowRemoteURL {
            return .failure(.refused("cloak mcp-bridge: refusing non-loopback MCP URL '\(trimmed)' without --allow-remote-url."))
        }
        guard scheme == "https" else {
            return .failure(.refused(
                "cloak mcp-bridge: refusing non-HTTPS remote MCP URL '\(trimmed)'. Remote targets require https://."
            ))
        }
        if offlineSessionEnforced {
            return .failure(.refused("cloak mcp-bridge: Offline Session is active — remote MCP forwarding is blocked."))
        }
        let normalized = securityProfile.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard normalized == "privatecloud" || normalized == "private_cloud" else {
            return .failure(.refused(
                "cloak mcp-bridge: remote MCP forwarding requires PrivateCloud (All modes); blocked under \(securityProfile)."
            ))
        }
        return .success(false)
    }

    public static func resolveToken(
        isLoopback: Bool,
        explicitAPIKey: String?,
        apiKeyEnvName: String?,
        appID: String?,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        lookupWiredKey: (String) -> String? = { wiredAPIKey(for: $0) }
    ) -> Result<String, MCPBridgeError> {
        let candidates: [String?] = [
            explicitAPIKey,
            apiKeyEnvName.flatMap { environment[$0] },
            environment["CLOAK_API_KEY"],
            isLoopback ? appID.flatMap(lookupWiredKey) : nil,
        ]
        for candidate in candidates {
            if let trimmed = candidate?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty {
                return .success(trimmed)
            }
        }
        if isLoopback {
            return .failure(.refused(
                "cloak mcp-bridge: no Cloak API key found. Wire the agent in Cloak → Connected Apps or set CLOAK_API_KEY."
            ))
        }
        return .failure(.refused(
            "cloak mcp-bridge: remote MCP URLs require an explicit remote lease token via "
            + "--api-key-env, CLOAK_API_KEY, or --api-key (local app keys are never forwarded off-device)."
        ))
    }

    public static func wiredAPIKey(
        for toolID: String,
        homePath: String = FileManager.default.homeDirectoryForCurrentUser.path
    ) -> String? {
        let trimmed = toolID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let res: WiredKeyRes? = try? CloakFFI.invoke("agents.wired_api_key", params: WiredKeyReq(toolId: trimmed, home: homePath))
        return res?.apiKey
    }

    public static func forwardJSONRPC(
        url: URL,
        bearerToken: String,
        line: Data,
        taskID: String?,
        grantID: String?,
        session: URLSession
    ) throws -> Data? {
        let isNotification: Bool = {
            guard let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any] else { return false }
            return obj["id"] == nil
        }()
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(bearerToken.trimmingCharacters(in: .whitespacesAndNewlines))", forHTTPHeaderField: "Authorization")
        if let tid = taskID?.trimmingCharacters(in: .whitespacesAndNewlines), !tid.isEmpty {
            request.setValue(tid, forHTTPHeaderField: "X-Cloak-Task-Id")
        }
        if let gid = grantID?.trimmingCharacters(in: .whitespacesAndNewlines), !gid.isEmpty {
            request.setValue(gid, forHTTPHeaderField: "X-Cloak-Grant-Id")
        }
        request.httpBody = line
        let finalRequest = request

        let box = Mutex<Result<(Data, HTTPURLResponse), any Error>?>(nil)
        let semaphore = DispatchSemaphore(value: 0)
        Task.detached {
            do {
                let result = try await session.cloakBoundedData(
                    for: finalRequest,
                    maxBytes: maxResponseBytes,
                    validateResponse: { http in
                        if (300..<400).contains(http.statusCode) {
                            throw MCPBridgeError.transport(
                                "Refusing HTTP redirect (\(http.statusCode)) from MCP bridge endpoint."
                            )
                        }
                    }
                )
                box.withLock { $0 = .success(result) }
            } catch {
                box.withLock { $0 = .failure(error) }
            }
            semaphore.signal()
        }
        semaphore.wait()

        let outcome = box.withLock { $0 }
        guard let outcome else {
            throw MCPBridgeError.transport("bridge POST failed: empty outcome")
        }
        let (body, http): (Data, HTTPURLResponse)
        do {
            (body, http) = try outcome.get()
        } catch let bridgeErr as MCPBridgeError {
            throw bridgeErr
        } catch let urlErr as URLError where urlErr.code == .dataLengthExceedsMaximum {
            throw MCPBridgeError.transport("MCP bridge response exceeded 4 MiB limit.")
        } catch {
            throw MCPBridgeError.transport("bridge POST failed: \(error.localizedDescription)")
        }

        if isNotification && (http.statusCode == 202 || body.isEmpty) {
            return nil
        }
        if !(200..<300).contains(http.statusCode) && body.isEmpty {
            throw MCPBridgeError.transport("Cloak Incognito MCP endpoint returned HTTP \(http.statusCode)")
        }
        return body
    }

    public static func jsonRPCErrorLine(forRequestLine line: Data?, code: Int, message: String) -> Data {
        let requestID: Any = {
            guard let line,
                  let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  let id = obj["id"] else {
                return NSNull()
            }
            return id
        }()
        let payload: [String: Any] = [
            "jsonrpc": "2.0",
            "id": requestID,
            "error": [
                "code": code,
                "message": message,
            ],
        ]
        return (try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]))
            ?? Data(#"{"jsonrpc":"2.0","id":null,"error":{"code":-32000,"message":"MCP bridge error"}}"#.utf8)
    }
}
