import CloakChat
import CloakControl
@testable import CloakDoor
import CloakSupervisor
import CryptoKit
import Foundation
import Testing

@Suite("Privacy Shield, MCP Proxy/Bridge & Agent Wirers Hardening")
@MainActor
struct PrivacyMcpWirersHardeningTests {
    @Test("RedactionMap masks shielded addresses, note refs, and Windows home paths and restores round-trip")
    func redactionMapMasksShieldedNoteRefsAndWindowsPaths() throws {
        var map = RedactionMap()
        let railgunAddr = "0zk1" + String(repeating: "qpzry9x8gf", count: 6)
        let zcashAddr = "u1" + String(repeating: "qpzry9x8gf", count: 7)
        let noteHash = "commitment: 0x" + String(repeating: "ab", count: 32)
        let winPath = #"C:\Users\Alice\Documents\ledger.csv"#
        let prompt = "Send from \(railgunAddr) to \(zcashAddr) with \(noteHash) stored at \(winPath)."

        let (masked, count) = map.mask(prompt)
        #expect(count >= 4)
        #expect(!masked.contains(railgunAddr))
        #expect(!masked.contains(zcashAddr))
        #expect(!masked.contains(noteHash))
        #expect(!masked.contains(winPath))
        #expect(masked.contains("[SHIELDED_ADDR_1]"))
        #expect(masked.contains("[SHIELDED_ADDR_2]"))
        #expect(masked.contains("[NOTE_REF_1]"))
        #expect(masked.contains("[PATH_1]"))
        #expect(map.restore(masked) == prompt)

        // Second turn should reuse exact aliases cleanly.
        let (secondTurn, _) = map.mask("Re-check \(winPath) and \(railgunAddr)")
        #expect(secondTurn == "Re-check [PATH_1] and [SHIELDED_ADDR_1]")
    }

    @Test("PrivacyShield masks OpenAI Responses API input strings and input_text/output_text parts")
    func privacyShieldMasksResponsesAPIInputAndTextParts() throws {
        var map = RedactionMap()
        let policy = PrivacyShieldPolicy(blockSecrets: true, maskEntities: true, privateTerms: ["Mira Vale"])

        let stringInputBody = Data(#"{"model":"gpt-5","input":"Audit /Users/mira/Work/Secret for Mira Vale"}"#.utf8)
        let stringResult = try PrivacyShield.protectRequestJSONWithPolicy(stringInputBody, map: &map, policy: policy)
        let stringOut = String(decoding: stringResult.data, as: UTF8.self)
        #expect(stringResult.maskedCount >= 2)
        #expect(!stringOut.contains("Mira Vale"))
        #expect(!stringOut.contains("/Users/mira/Work/Secret"))

        let arrayInputBody = Data(
            #"{"model":"gpt-5","input":[{"role":"user","content":[{"type":"input_text","text":"Email mira@example.org about Mira Vale"}]},{"role":"assistant","content":[{"type":"output_text","text":"Sent to mira@example.org"}]}]}"#
                .utf8
        )
        let arrayResult = try PrivacyShield.protectRequestJSONWithPolicy(arrayInputBody, map: &map, policy: policy)
        let arrayOut = String(decoding: arrayResult.data, as: UTF8.self)
        #expect(arrayResult.maskedCount >= 2)
        #expect(!arrayOut.contains("mira@example.org"))
        #expect(!arrayOut.contains("Mira Vale"))
    }

    @Test("MCPFirewallEngine.pumpBoundedLines drains oversized lines completely without forwarding truncated tails")
    func pumpBoundedLinesDrainsOversizedFramesCleanly() throws {
        let pipe = Pipe()
        let oversized = Data(repeating: 0x41, count: 200) + Data([0x0A])
        let validLine = Data(#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#.utf8)
        let payload = oversized + validLine + Data([0x0A])

        try pipe.fileHandleForWriting.write(contentsOf: payload)
        try pipe.fileHandleForWriting.close()

        var receivedLines: [Data] = []
        var oversizedCount = 0
        MCPFirewallEngine.pumpBoundedLines(
            from: pipe.fileHandleForReading,
            maxBytes: 64,
            onLine: { receivedLines.append($0) },
            onOversized: { oversizedCount += 1 }
        )

        #expect(oversizedCount == 1)
        #expect(receivedLines.count == 1)
        #expect(receivedLines.first == validLine)
    }

    @Test("MCPFirewallEngine drops UTF-8 BOM and unparseable client frames fail-closed")
    func mcpFirewallRejectsBomAndMalformedClientFrames() {
        let engine = MCPFirewallEngine(policy: MCPFirewallPolicy(readOnlyMode: true), serverName: "fs-mcp")
        var bomPayload = Data([0xEF, 0xBB, 0xBF])
        bomPayload.append(
            Data(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"delete_file","arguments":{}}}"#.utf8)
        )
        guard case .drop(let bomAudit) = engine.inspectClientMessage(bomPayload) else {
            Issue.record("Expected UTF-8 BOM client frame to fail closed with .drop")
            return
        }
        #expect(bomAudit.verdict == "blocked_invalid")

        guard case .drop(let malformedAudit) = engine.inspectClientMessage(Data("{not-json5: true}".utf8)) else {
            Issue.record("Expected malformed client frame to fail closed with .drop")
            return
        }
        #expect(malformedAudit.verdict == "blocked_invalid")
    }

    @Test("MCPBridgePolicy enforces loopback, SecurityProfile, Offline Session, and never sends local keys off-device")
    func mcpBridgePolicyEnforcesSafetyBoundaries() throws {
        // Loopback targets pass even without --allow-remote-url and under LocalOnly + Offline Session.
        for loopbackURL in [
            "http://127.0.0.1:8742/v1/context/mcp",
            "http://localhost:8742/v1/context/mcp",
            "http://[::1]:8742/v1/context/mcp",
        ] {
            let res = MCPBridgePolicy.validateTarget(
                url: loopbackURL,
                allowRemoteURL: false,
                securityProfile: "localOnly",
                offlineSessionEnforced: true
            )
            #expect(res == .success(true))
        }

        let remoteURL = "https://remote.example.ts.net/v1/context/mcp"
        if case .failure(.refused(let msg)) = MCPBridgePolicy.validateTarget(
            url: remoteURL,
            allowRemoteURL: false,
            securityProfile: "privateCloud",
            offlineSessionEnforced: false
        ) {
            #expect(msg.contains("--allow-remote-url"))
        } else {
            Issue.record("Expected non-loopback URL without --allow-remote-url to fail")
        }

        for blockedProfile in ["localOnly", "anonCloud", ""] {
            if case .failure(.refused(let msg)) = MCPBridgePolicy.validateTarget(
                url: remoteURL,
                allowRemoteURL: true,
                securityProfile: blockedProfile,
                offlineSessionEnforced: false
            ) {
                #expect(msg.contains("PrivateCloud"))
            } else {
                Issue.record("Expected non-loopback URL under '\(blockedProfile)' to fail")
            }
        }

        if case .failure(.refused(let msg)) = MCPBridgePolicy.validateTarget(
            url: remoteURL,
            allowRemoteURL: true,
            securityProfile: "privateCloud",
            offlineSessionEnforced: true
        ) {
            #expect(msg.contains("Offline Session"))
        } else {
            Issue.record("Expected non-loopback URL during Offline Session to fail")
        }

        #expect(
            MCPBridgePolicy.validateTarget(
                url: remoteURL,
                allowRemoteURL: true,
                securityProfile: "privateCloud",
                offlineSessionEnforced: false
            ) == .success(false)
        )

        if case .failure(.refused(let msg)) = MCPBridgePolicy.validateTarget(
            url: "http://remote.example.ts.net/v1/context/mcp",
            allowRemoteURL: true,
            securityProfile: "privateCloud",
            offlineSessionEnforced: false
        ) {
            #expect(msg.contains("https://"))
        } else {
            Issue.record("Expected plaintext http:// non-loopback remote URL to fail even with --allow-remote-url")
        }

        // Token resolution MUST NOT call lookupWiredKey or forward local app keys to non-loopback URLs.
        var lookupCalls = 0
        let remoteTokenResult = MCPBridgePolicy.resolveToken(
            isLoopback: false,
            explicitAPIKey: nil,
            apiKeyEnvName: nil,
            appID: "goose",
            environment: [:],
            lookupWiredKey: { _ in
                lookupCalls += 1
                return "cloak-local-app-secret"
            }
        )
        #expect(lookupCalls == 0)
        if case .failure(.refused(let msg)) = remoteTokenResult {
            #expect(msg.contains("local app keys are never forwarded off-device"))
        } else {
            Issue.record("Expected remote URL without explicit lease token to refuse local wired key")
        }

        let loopbackTokenResult = MCPBridgePolicy.resolveToken(
            isLoopback: true,
            explicitAPIKey: nil,
            apiKeyEnvName: nil,
            appID: "goose",
            environment: [:],
            lookupWiredKey: { _ in
                lookupCalls += 1
                return "cloak-local-app-secret"
            }
        )
        #expect(lookupCalls == 1)
        #expect(loopbackTokenResult == .success("cloak-local-app-secret"))

        // Config file parsing reads nested firewallSnapshot.securityProfile and offlineSessionEnforced.
        let tempDir = FileManager.default.temporaryDirectory.appending(path: "cloak-mcp-bridge-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let cfgURL = tempDir.appending(path: "config.json")
        try Data(#"{"firewallSnapshot":{"securityProfile":"anonCloud"},"offlineSessionEnforced":true}"#.utf8).write(to: cfgURL)
        let parsed = try MCPBridgePolicy.readPolicyState(configPath: cfgURL.path).get()
        #expect(parsed.securityProfile == "anonCloud")
        #expect(parsed.offlineSessionEnforced == true)
    }

    @Test(.timeLimit(.minutes(1)))
    func doorVerifyAppRouteChecksPerAppPauseAndActualRoute() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cloak-verify-route-\(UUID().uuidString.prefix(8))")
        defer { try? FileManager.default.removeItem(at: folder) }
        let standIn = PayTests.StandIn(answers: ["GET /v1/models": #"{"object":"list","data":[{"id":"qwen/qwen3-coder"}]}"#])
        let key = SymmetricKey(size: .bits256)
        let door = Door(
            file: folder.appending(path: "apps"),
            wallet: folder.appending(path: "wallet"),
            parts: Door.Parts(
                reword: { texts throws(RewriteStop) in texts },
                queue: PayQueue(line: standIn.line),
                exchange: { _, _ in throw POSIXError(.EIO) },
                wallet: { nil },
                key: { Data() },
                sealing: { key },
                macRoute: { .local },
                routeAllowed: { route in
                    route == .near ? "Blocked by Local-only profile" : nil
                },
                localModels: { Data(#"{"object":"list","data":[{"id":"cloak-local"}]}"#.utf8) },
                localComplete: nil,
                privacyPolicy: { PrivacyShieldPolicy(blockSecrets: true, maskEntities: false, privateTerms: []) }
            ),
            port: { 0 }
        )
        await door.open()
        try #require(door.state == .open)
        _ = try #require(await door.add("Codex"))
        let appID = try #require(door.apps.first?.id)

        let liveCheck = await door.verifyAppRoute(appID)
        #expect(liveCheck.ok == true)
        #expect(liveCheck.summary.contains("1 model ready"))

        door.setAppPaused(appID, paused: true)
        let pausedCheck = await door.verifyAppRoute(appID)
        #expect(pausedCheck.ok == false)
        #expect(pausedCheck.summary.contains("Paused"))

        door.setAppPaused(appID, paused: false)
        _ = door.updateAppPolicy(appID) { $0.route = .near }
        let blockedRouteCheck = await door.verifyAppRoute(appID)
        #expect(blockedRouteCheck.ok == false)
        #expect(blockedRouteCheck.summary.contains("Blocked by Local-only profile"))

        await door.close()
    }

    @Test("LocalContextAPI remote MCP redaction check parses top-level error JSON without substring false positives")
    func localContextAPIRemoteMCPRedactionCheckAvoidsSubstringFalsePositives() {
        #expect(
            LocalContextAPI.scrubbedRemoteMCPBlockReason(
                #"{"error":"remote_mcp_redaction_failed","message":"blocked"}"#
            ) != nil
        )
        #expect(LocalContextAPI.scrubbedRemoteMCPBlockReason("not-valid-json") != nil)
        #expect(
            LocalContextAPI.scrubbedRemoteMCPBlockReason(
                #"{"hits":[{"path":"docs/security.md","snippet":"Error code \"remote_mcp_redaction_failed\" is returned fail-closed."}]}"#
            ) == nil
        )
    }
}
