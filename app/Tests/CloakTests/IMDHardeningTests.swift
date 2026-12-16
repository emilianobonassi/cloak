import CloakChat
@testable import CloakDoor
import CloakFFI
import Foundation
import Testing

/// Area #10A Stable Confidence Hardening regression tests for Cloak Work → IMD
/// (uncapped Swift Testing suite, 0 production LOC).
@Suite("Cloak Work → IMD Stable Confidence Hardening")
struct IMDHardeningTests {
    private struct PolicyReq: Encodable {
        let dataDir, securityProfile: String
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy: String?
    }

    private struct InspectReq: Encodable {
        struct RouteVal: Encodable {
            let kind: String
            let value: String?
            let seat: UInt64?

            private enum CodingKeys: String, CodingKey { case kind, value }

            func encode(to encoder: Encoder) throws {
                var c = encoder.container(keyedBy: CodingKeys.self)
                try c.encode(kind, forKey: .kind)
                if let value { try c.encode(value, forKey: .value) }
                else if let seat { try c.encode(seat, forKey: .value) }
            }
        }

        let dataDir, securityProfile: String
        let route: RouteVal
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy, requestId: String?
    }

    private struct StateOut: Decodable {
        struct Caps: Decodable {
            let publicReadsAllowed: Bool
            let blockedReason: String?
            let summary: String
        }
        struct Entry: Decodable {
            let kind, value: String
            let label: String?
        }
        let watchedCount: Int
        let capabilities: Caps
        let watchlist: [Entry]
        let cachedRoutes: [String]
    }

    private struct InspectOut: Decodable {
        struct Page: Decodable {
            struct Section: Decodable {
                struct Row: Decodable { let title, detail, status: String }
                let title: String
                let rows: [Row]
            }
            let summary: String
            let sections: [Section]
        }
        let summary: String
        let fromCache: Bool
        let page: Page
        let safeChatDraftFresh, safeChatDraftStale: String
    }

    private struct WatchAddReq: Encodable {
        let dataDir, input: String
        let label: String?
    }

    private struct WatchEntry: Decodable {
        let kind, value: String
        let label: String?
    }

    private struct ParseReq: Encodable { let input: String }
    private struct ParseOut: Decodable {
        struct RouteObj: Decodable { let kind: String }
        let route: RouteObj?
    }

    private struct DraftReq: Encodable {
        let outputKind, brief: String
        let publicSourceUrl: String?
        let privateTerms: [String]
        let privateCorpus: [[String]]
    }

    private struct DraftOut: Decodable {
        struct Scan: Decodable {
            let passed: Bool
            let findings: [String]
        }
        let outputKind, draftCheckToken, browserHandoffUrl, boundaryNotice: String
        let publicSourceUrl: String?
        let disclosureScan: Scan
    }

    private struct QuarantineReq: Encodable {
        let dataDir, jobId, fileName, bytesBase64: String
        let expectedSha256: String?
    }

    private struct QuarantineOut: Decodable {
        struct Safety: Decodable {
            let flagged: Bool
            let riskLevel: String
            let reasons: [String]
        }
        let quarantinedPath, sha256Hex, untrustedNotice: String
        let hashMatched: Bool?
        let sizeBytes: UInt64
        let safety: Safety
        let previewText: String?
    }

    private struct McpCallReq: Encodable {
        let dataDir, securityProfile: String
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy: String?
        let name: String
        let arguments: CloakFFIRawValue
        let privateTerms: [String]
        let privateCorpus: [[String]]
    }

    private func tempDir(_ tag: String) throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appending(path: "cloak-imd-hardening-\(tag)-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func writeIMDFile(_ dir: URL, name: String, text: String) throws -> URL {
        let imdDir = dir.appending(path: "imd")
        try FileManager.default.createDirectory(at: imdDir, withIntermediateDirectories: true)
        let file = imdDir.appending(path: name)
        try Data(text.utf8).write(to: file)
        return file
    }

    @Test("Security posture fails closed for LocalOnly, AnonCloud, Offline, and missing Tor proxy")
    func securityPostureLockoutFailClosed() throws {
        let dir = try tempDir("posture")
        defer { try? FileManager.default.removeItem(at: dir) }

        let blockedProfiles: [(profile: String, offline: Bool, viaTor: Bool, proxy: String?)] = [
            ("localOnly", false, true, "/tmp/unused.sock"),
            ("anonCloud", false, true, "/tmp/unused.sock"),
            ("privateCloud", true, true, "/tmp/unused.sock"),
            ("privateCloud", false, true, nil),
        ]

        for cfg in blockedProfiles {
            let st: StateOut = try CloakFFI.invoke(
                "imd.state",
                params: PolicyReq(
                    dataDir: dir.path,
                    securityProfile: cfg.profile,
                    offlineSessionEnforced: cfg.offline,
                    viaTor: cfg.viaTor,
                    torSocksProxy: cfg.proxy
                )
            )
            #expect(!st.capabilities.publicReadsAllowed)
            #expect(st.capabilities.blockedReason != nil)

            do {
                let _: InspectOut = try CloakFFI.invoke(
                    "imd.inspect",
                    params: InspectReq(
                        dataDir: dir.path,
                        securityProfile: cfg.profile,
                        route: .init(kind: "workers", value: nil, seat: nil),
                        offlineSessionEnforced: cfg.offline,
                        viaTor: cfg.viaTor,
                        torSocksProxy: cfg.proxy,
                        requestId: nil
                    )
                )
                Issue.record("Expected imd.inspect to fail closed for \(cfg.profile)/offline=\(cfg.offline)")
            } catch let err as CloakFFIError {
                #expect(err.code == "imd_blocked")
            }

            do {
                _ = try CloakFFI.invokeRawJSONData(
                    "imd.mcp_call",
                    params: McpCallReq(
                        dataDir: dir.path,
                        securityProfile: cfg.profile,
                        offlineSessionEnforced: cfg.offline,
                        viaTor: cfg.viaTor,
                        torSocksProxy: cfg.proxy,
                        name: "cloak_imd_list_workers",
                        arguments: CloakFFIRawValue("{}"),
                        privateTerms: [],
                        privateCorpus: []
                    )
                )
                Issue.record("Expected MCP read to fail closed for \(cfg.profile)/offline=\(cfg.offline)")
            } catch let err as CloakFFIError {
                #expect(err.code == "imd_blocked")
            }
        }
    }

    @Test("Corrupt watchlist.json quarantines a backup and corrupt cache.json recovers cleanly")
    func corruptPersistenceRecoveryAndCacheValidation() throws {
        let dir = try tempDir("corrupt")
        defer { try? FileManager.default.removeItem(at: dir) }

        let wlFile = try writeIMDFile(dir, name: "watchlist.json", text: "{ not valid json [")
        let cacheFile = try writeIMDFile(dir, name: "cache.json", text: "truncated{{{")

        let state: StateOut = try CloakFFI.invoke(
            "imd.state",
            params: PolicyReq(
                dataDir: dir.path,
                securityProfile: "localOnly",
                offlineSessionEnforced: true,
                viaTor: true,
                torSocksProxy: nil
            )
        )
        #expect(state.watchedCount == 0)
        #expect(state.cachedRoutes.isEmpty)
        #expect(!FileManager.default.fileExists(atPath: wlFile.path))
        #expect(!FileManager.default.fileExists(atPath: cacheFile.path))

        let imdFiles = try FileManager.default.contentsOfDirectory(atPath: dir.appending(path: "imd").path)
        let backups = imdFiles.filter { $0.hasPrefix("watchlist.corrupt-") && $0.hasSuffix(".json") }
        #expect(backups.count == 1)
        if let backupName = backups.first {
            let backupBytes = try Data(contentsOf: dir.appending(path: "imd").appending(path: backupName))
            #expect(String(decoding: backupBytes, as: UTF8.self) == "{ not valid json [")
        }

        // Watchlist mutation succeeds after corrupt recovery
        let entries: [WatchEntry] = try CloakFFI.invoke(
            "imd.watch_add",
            params: WatchAddReq(dataDir: dir.path, input: "#42", label: "Recovered")
        )
        #expect(entries.count == 1)
        #expect(entries[0].kind == "seat")
        #expect(entries[0].value == "42")

        // Seed a cache with (a) valid workers route, (b) mismatched route key, and (c) blank summary
        let seededCache = """
        {
          "pages": {
            "workers": {
              "route": { "kind": "workers" },
              "page": {
                "summary": "Swarm · 3 online · 1 working",
                "draftContext": "",
                "phaseMismatch": false,
                "sections": [{
                  "title": "Swarm",
                  "facts": [],
                  "rows": [
                    { "title": "Seat #1", "detail": "1 accepted", "status": "Working", "tone": "working" },
                    { "title": "Seat #2", "detail": "2 accepted", "status": "No active job", "tone": "off" },
                    { "title": "Seat #3", "detail": "3 accepted", "status": "No active job", "tone": "off" }
                  ],
                  "collapsible": false
                }]
              },
              "previousSummary": null,
              "receivedAt": "2026-12-14T12:00:00Z",
              "asOf": "2026-12-14T12:00:00Z",
              "versionCommit": "abc123"
            },
            "worker:99": {
              "route": { "kind": "workers" },
              "page": { "summary": "Mismatched route", "draftContext": "", "phaseMismatch": false, "sections": [] },
              "previousSummary": null,
              "receivedAt": "2026-12-14T12:00:00Z",
              "asOf": "2026-12-14T12:00:00Z",
              "versionCommit": null
            },
            "activity": {
              "route": { "kind": "activity" },
              "page": { "summary": "   ", "draftContext": "", "phaseMismatch": false, "sections": [] },
              "previousSummary": null,
              "receivedAt": "2026-12-14T12:00:00Z",
              "asOf": "2026-12-14T12:00:00Z",
              "versionCommit": null
            }
          }
        }
        """
        _ = try writeIMDFile(dir, name: "cache.json", text: seededCache)

        // Valid cached entry serves offline and under needsTor without outbound network
        for (profile, offline) in [("localOnly", true), ("privateCloud", false)] {
            let cached: InspectOut = try CloakFFI.invoke(
                "imd.inspect",
                params: InspectReq(
                    dataDir: dir.path,
                    securityProfile: profile,
                    route: .init(kind: "workers", value: nil, seat: nil),
                    offlineSessionEnforced: offline,
                    viaTor: true,
                    torSocksProxy: nil,
                    requestId: nil
                )
            )
            #expect(cached.fromCache)
            #expect(cached.summary == "Swarm · 3 online · 1 working")
            #expect(cached.page.sections.first?.rows.count == 3)
        }

        // Mismatched cached route and blank-summary cached route are rejected fail-closed
        for badRoute in [
            InspectReq.RouteVal(kind: "worker", value: nil, seat: 99),
            InspectReq.RouteVal(kind: "activity", value: nil, seat: nil),
        ] {
            do {
                let _: InspectOut = try CloakFFI.invoke(
                    "imd.inspect",
                    params: InspectReq(
                        dataDir: dir.path,
                        securityProfile: "localOnly",
                        route: badRoute,
                        offlineSessionEnforced: true,
                        viaTor: true,
                        torSocksProxy: nil,
                        requestId: nil
                    )
                )
                Issue.record("Expected invalid cached route \(badRoute.kind) to be rejected")
            } catch let err as CloakFFIError {
                #expect(err.code == "imd_blocked")
            }
        }

        // MCP list_workers enforces `limit` truncation on returned section rows
        let mcpData = try CloakFFI.invokeRawJSONData(
            "imd.mcp_call",
            params: McpCallReq(
                dataDir: dir.path,
                securityProfile: "localOnly",
                offlineSessionEnforced: true,
                viaTor: true,
                torSocksProxy: nil,
                name: "cloak_imd_list_workers",
                arguments: CloakFFIRawValue(#"{"limit":2}"#),
                privateTerms: [],
                privateCorpus: []
            )
        )
        let mcpObj = try #require(try JSONSerialization.jsonObject(with: mcpData) as? [String: Any])
        #expect(mcpObj["fromCache"] as? Bool == true)
        #expect(mcpObj["limit"] as? Int == 2)
        let mcpPage = try #require(mcpObj["page"] as? [String: Any])
        let mcpSections = try #require(mcpPage["sections"] as? [[String: Any]])
        let mcpRows = try #require(mcpSections.first?["rows"] as? [[String: Any]])
        #expect(mcpRows.count == 2)
    }

    @Test("Watchlist rejects non-watchable job/goal routes and lookup parser bounds adversarial input")
    func watchlistAndLookupBoundaryHardening() throws {
        let dir = try tempDir("watch")
        defer { try? FileManager.default.removeItem(at: dir) }

        let nonWatchable = [
            "9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f",
            "https://explorer.imd.fun/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f",
            "https://explorer.imd.fun/goals/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f",
            "0x1234",
            "",
        ]
        for bad in nonWatchable {
            do {
                let _: [WatchEntry] = try CloakFFI.invoke(
                    "imd.watch_add",
                    params: WatchAddReq(dataDir: dir.path, input: bad, label: nil)
                )
                Issue.record("Expected watch_add to reject non-watchable input: \(bad)")
            } catch let err as CloakFFIError {
                #expect(!err.message.isEmpty)
            }
        }

        // Long label is bounded to 64 chars
        let longLabel = String(repeating: "A", count: 120)
        let added: [WatchEntry] = try CloakFFI.invoke(
            "imd.watch_add",
            params: WatchAddReq(dataDir: dir.path, input: "#7", label: longLabel)
        )
        #expect(added.count == 1)
        #expect(added[0].label?.count == 64)

        // Lookup parser rejects extra path segments, fragments, overflows, and >256 chars
        let rejectedLookups = [
            "https://explorer.imd.fun/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f/extra",
            "https://explorer.imd.fun/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f#frag",
            "https://explorer.imd.fun/workers/17",
            "http://explorer.imd.fun/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f",
            "#18446744073709551616",
            String(repeating: "1", count: 257),
        ]
        for bad in rejectedLookups {
            let parsed: ParseOut = try CloakFFI.invoke("imd.parse_lookup", params: ParseReq(input: bad))
            #expect(parsed.route == nil)
        }
    }

    @Test("Two-Way Disclosure Firewall enforces URL hygiene, brief bounds, corpus leaks, and token sensitivity")
    func disclosureFirewallEdgeCases() throws {
        // Reject unsupported output kind, empty brief, >8000 chars, http://, and user:pass@ URL
        let invalidCases: [(kind: String, brief: String, url: String?)] = [
            ("shell_exec", "Summarize EIP-7702.", nil),
            ("report", "   \n\t  ", nil),
            ("report", String(repeating: "a", count: 8_001), nil),
            ("report", "Summarize EIP-7702.", "http://example.com/public"),
            ("report", "Summarize EIP-7702.", "https://user:secret@example.com/public"),
        ]
        for c in invalidCases {
            do {
                let _: DraftOut = try CloakFFI.invoke(
                    "imd.check_draft",
                    params: DraftReq(
                        outputKind: c.kind,
                        brief: c.brief,
                        publicSourceUrl: c.url,
                        privateTerms: [],
                        privateCorpus: []
                    )
                )
                Issue.record("Expected imd.check_draft to reject invalid input \(c.kind)")
            } catch let err as CloakFFIError {
                #expect(!err.message.isEmpty)
            }
        }

        // Token changes deterministically when brief, kind, or URL changes
        let cleanA: DraftOut = try CloakFFI.invoke(
            "imd.check_draft",
            params: DraftReq(
                outputKind: "report",
                brief: "Compare public Ethereum validator withdrawal queue times.",
                publicSourceUrl: "https://ethereum.org/en/staking/",
                privateTerms: [],
                privateCorpus: []
            )
        )
        let cleanB: DraftOut = try CloakFFI.invoke(
            "imd.check_draft",
            params: DraftReq(
                outputKind: "report",
                brief: "Compare public Ethereum validator withdrawal queue times for Q4.",
                publicSourceUrl: "https://ethereum.org/en/staking/",
                privateTerms: [],
                privateCorpus: []
            )
        )
        #expect(cleanA.disclosureScan.passed)
        #expect(cleanB.disclosureScan.passed)
        #expect(cleanA.draftCheckToken != cleanB.draftCheckToken)
        #expect(cleanA.browserHandoffUrl == "https://explorer.imd.fun/requests/new")

        // Local private corpus 8-word overlap + local filesystem path + PEM secret all block
        let leaked: DraftOut = try CloakFFI.invoke(
            "imd.check_draft",
            params: DraftReq(
                outputKind: "report",
                brief: "Read /Users/alice/Documents/board.pdf about confidential northwind treasury acquisition milestone roadmap schedule next quarter.",
                publicSourceUrl: nil,
                privateTerms: ["NorthwindInternal"],
                privateCorpus: [[
                    "USER.md",
                    "Confidential northwind treasury acquisition milestone roadmap schedule next quarter review.",
                ]]
            )
        )
        #expect(!leaked.disclosureScan.passed)
        #expect(!leaked.disclosureScan.findings.isEmpty)

        // MCP cloak_imd_draft_request refuses leaked briefs with disclosure_blocked
        let dir = try tempDir("mcp-draft")
        defer { try? FileManager.default.removeItem(at: dir) }
        do {
            _ = try CloakFFI.invokeRawJSONData(
                "imd.mcp_call",
                params: McpCallReq(
                    dataDir: dir.path,
                    securityProfile: "localOnly",
                    offlineSessionEnforced: true,
                    viaTor: true,
                    torSocksProxy: nil,
                    name: "cloak_imd_draft_request",
                    arguments: CloakFFIRawValue(
                        #"{"outputKind":"report","brief":"Contact alice@private-holdings.example about ProjectHelios."}"#
                    ),
                    privateTerms: ["ProjectHelios"],
                    privateCorpus: []
                )
            )
            Issue.record("Expected cloak_imd_draft_request to block private term + email leak")
        } catch let err as CloakFFIError {
            #expect(err.code == "disclosure_blocked")
        }
    }

    @Test("Quarantine strips path traversal, blocks >4 MiB and executables, and strips BiDi/smuggling chars")
    func quarantineDeliverablePreviewHardening() throws {
        let dir = try tempDir("quarantine")
        defer { try? FileManager.default.removeItem(at: dir) }
        let jobID = "9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f"

        // Unix and Windows traversal + dotfile stripping preserve only safe non-dot basename
        let unixTrav: QuarantineOut = try CloakFFI.invoke(
            "imd.quarantine_preview",
            params: QuarantineReq(
                dataDir: dir.path,
                jobId: jobID,
                fileName: "../../.env",
                bytesBase64: Data("PUBLIC_NOTE=1".utf8).base64EncodedString(),
                expectedSha256: nil
            )
        )
        #expect(URL(fileURLWithPath: unixTrav.quarantinedPath).lastPathComponent == "env")

        let winTrav: QuarantineOut = try CloakFFI.invoke(
            "imd.quarantine_preview",
            params: QuarantineReq(
                dataDir: dir.path,
                jobId: jobID,
                fileName: #"C:\Users\alice\.bashrc"#,
                bytesBase64: Data("echo ok".utf8).base64EncodedString(),
                expectedSha256: nil
            )
        )
        #expect(URL(fileURLWithPath: winTrav.quarantinedPath).lastPathComponent == "bashrc")

        // BiDi RLO (U+202E), zero-width space (U+200B), and C0 ESC (0x1B) are stripped from previewText
        let hostile = "Safe\u{202E}gnioops\u{200B}\u{001B}[31mReport\nLine 2"
        let smuggled: QuarantineOut = try CloakFFI.invoke(
            "imd.quarantine_preview",
            params: QuarantineReq(
                dataDir: dir.path,
                jobId: jobID,
                fileName: "report.md",
                bytesBase64: Data(hostile.utf8).base64EncodedString(),
                expectedSha256: nil
            )
        )
        let preview = try #require(smuggled.previewText)
        #expect(!preview.contains("\u{202E}"))
        #expect(!preview.contains("\u{200B}"))
        #expect(!preview.contains("\u{001B}"))
        #expect(preview.contains("Line 2"))

        // SHA-256 verification reports exact match and mismatch
        let matched: QuarantineOut = try CloakFFI.invoke(
            "imd.quarantine_preview",
            params: QuarantineReq(
                dataDir: dir.path,
                jobId: jobID,
                fileName: "verified.txt",
                bytesBase64: Data("hello".utf8).base64EncodedString(),
                expectedSha256: "0x\(smuggled.sha256Hex)"
            )
        )
        #expect(matched.hashMatched == false)

        let exact: QuarantineOut = try CloakFFI.invoke(
            "imd.quarantine_preview",
            params: QuarantineReq(
                dataDir: dir.path,
                jobId: jobID,
                fileName: "verified.txt",
                bytesBase64: Data("hello".utf8).base64EncodedString(),
                expectedSha256: matched.sha256Hex
            )
        )
        #expect(exact.hashMatched == true)

        // Mach-O binary header omits previewText and flags safety
        let machoBytes = Data([0xCF, 0xFA, 0xED, 0xFE, 0x07, 0x00, 0x00, 0x01])
        let macho: QuarantineOut = try CloakFFI.invoke(
            "imd.quarantine_preview",
            params: QuarantineReq(
                dataDir: dir.path,
                jobId: jobID,
                fileName: "payload.bin",
                bytesBase64: machoBytes.base64EncodedString(),
                expectedSha256: nil
            )
        )
        #expect(macho.safety.flagged)
        #expect(macho.previewText == nil)

        // >4 MiB deliverable is rejected fail-closed
        let oversized = Data(repeating: 0x41, count: 4 * 1024 * 1024 + 1)
        do {
            let _: QuarantineOut = try CloakFFI.invoke(
                "imd.quarantine_preview",
                params: QuarantineReq(
                    dataDir: dir.path,
                    jobId: jobID,
                    fileName: "huge.txt",
                    bytesBase64: oversized.base64EncodedString(),
                    expectedSha256: nil
                )
            )
            Issue.record("Expected >4 MiB deliverable to be rejected")
        } catch let err as CloakFFIError {
            #expect(err.message.contains("4 MiB"))
        }
    }

    @Test("LocalContextAPI propagates tokenTor and merged global+project privateTerms to IMD MCP calls (SM-B3)")
    @MainActor
    func localContextAPIPropagatesTokenTorAndPrivateTermsToIMD() async throws {
        let dir = try tempDir("mcp-policy")
        let permDir = dir.appending(path: "permissions", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: permDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let pc = PermissionCenter(folder: permDir)
        let app = AgentApp(id: UUID(), name: "TestAgent", added: .now, fingerprint: Data())
        _ = pc.grant(
            appID: app.id,
            appName: app.name,
            scopes: [.readProjects, .writeDrafts],
            purpose: "IMD MCP policy test",
            duration: .untilRevoked
        )
        let req = try HTTPRequest(
            head: Array("POST /v1/context/mcp HTTP/1.1\r\nHost: 127.0.0.1".utf8)[...]
        )

        func callMCPRaw(
            name: String, arguments: [String: Any], snapshot: LocalContextSnapshot
        ) async throws -> [String: Any] {
            let body = try JSONSerialization.data(withJSONObject: [
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": ["name": name, "arguments": arguments],
            ])
            let resp = await LocalContextAPI.handle(
                req, body: Array(body), app: app, permissionCenter: pc, snapshot: snapshot
            )
            #expect(resp.status == 200)
            return try #require(try JSONSerialization.jsonObject(with: resp.body) as? [String: Any])
        }

        func callMCP(name: String, arguments: [String: Any], snapshot: LocalContextSnapshot) async throws -> [String: Any] {
            let root = try await callMCPRaw(name: name, arguments: arguments, snapshot: snapshot)
            let result = try #require(root["result"] as? [String: Any])
            return try #require(result["structuredContent"] as? [String: Any])
        }

        // Direct HTTPS (tokenTor = false) in privateCloud allows public IMD reads without a Tor socket.
        let directSnap = LocalContextSnapshot(
            scopedProject: ProjectProfile(name: "Alpha", privateTerms: "CedarRelay"),
            taskmarketDataDir: dir.path,
            taskmarketSecurityProfile: "privateCloud",
            tokenTor: false,
            privateTerms: ["ProjectHelios"]
        )
        let directStatus = try await callMCP(name: "cloak_imd_status", arguments: [:], snapshot: directSnap)
        let directCaps = try #require(directStatus["capabilities"] as? [String: Any])
        #expect(directCaps["publicReadsAllowed"] as? Bool == true)

        // Default tokenTor = true without a Tor socket still requires Tor for public IMD reads.
        let torSnap = LocalContextSnapshot(
            taskmarketDataDir: dir.path,
            taskmarketSecurityProfile: "privateCloud"
        )
        let torStatus = try await callMCP(name: "cloak_imd_status", arguments: [:], snapshot: torSnap)
        let torCaps = try #require(torStatus["capabilities"] as? [String: Any])
        #expect(torCaps["publicReadsAllowed"] as? Bool == false)
        #expect(((torCaps["blockedReason"] as? String) ?? "").localizedCaseInsensitiveContains("tor"))

        // Global privateTerms + scopedProject parsedPrivateTerms both enforce on cloak_imd_draft_request.
        let blockedRoot = try await callMCPRaw(
            name: "cloak_imd_draft_request",
            arguments: [
                "outputKind": "report",
                "brief": "Compare ProjectHelios and CedarRelay public throughput.",
            ],
            snapshot: directSnap
        )
        let errObj = try #require(blockedRoot["error"] as? [String: Any])
        #expect(errObj["code"] as? Int == -32003)
        let errMsg = (errObj["message"] as? String) ?? ""
        // Firewall reports both matches by length (CedarRelay=10, ProjectHelios=13) without echoing raw terms.
        #expect(errMsg.contains("2 finding(s)"))
        #expect(errMsg.contains("(10 chars)"))
        #expect(errMsg.contains("(13 chars)"))
        #expect(!errMsg.localizedCaseInsensitiveContains("ProjectHelios"))
        #expect(!errMsg.localizedCaseInsensitiveContains("CedarRelay"))

        // Clean draft without private terms passes local check cleanly (draft_checked_only, never submitted/signed).
        let cleanDraft = try await callMCP(
            name: "cloak_imd_draft_request",
            arguments: [
                "outputKind": "report",
                "brief": "Compare public Ethereum validator throughput over the last 30 days.",
            ],
            snapshot: directSnap
        )
        #expect(cleanDraft["state"] as? String == "draft_checked_only")
        #expect(cleanDraft["submitted"] as? Bool == false)
        #expect(cleanDraft["signed"] as? Bool == false)

        // Phase 2C: cloak_imd_propose_request stages a local proposal (never signed/submitted),
        // surfaces in app_platform.pending_proposals, and blocks leaked private terms.
        let blockedProp = try await callMCPRaw(
            name: "cloak_imd_propose_request",
            arguments: [
                "outputKind": "research_goal",
                "brief": "Investigate ProjectHelios internal pipeline.",
                "requestedGoalSteps": 4,
            ],
            snapshot: directSnap
        )
        let propErr = try #require(blockedProp["error"] as? [String: Any])
        #expect(propErr["code"] as? Int == -32003)

        let cleanProp = try await callMCP(
            name: "cloak_imd_propose_request",
            arguments: [
                "outputKind": "research_goal",
                "brief": "Summarize public EIP-7702 adoption metrics on Ethereum mainnet.",
                "requestedGoalSteps": 5,
            ],
            snapshot: directSnap
        )
        #expect(cleanProp["state"] as? String == "proposed_for_human_approval")
        #expect(cleanProp["submitted"] as? Bool == false)
        #expect(cleanProp["signed"] as? Bool == false)
        let propObj = try #require(cleanProp["proposal"] as? [String: Any])
        let propID = try #require(propObj["proposalId"] as? String)

        struct PendingReq: Encodable {
            let dataDir, securityProfile: String
            let offlineSessionEnforced: Bool
        }
        struct PendingOut: Decodable {
            struct Item: Decodable { let id, domainId, sphere, tabId: String }
            let pendingCount: Int
            let items: [Item]
        }
        let pending: PendingOut = try CloakFFI.invoke(
            "app_platform.pending_proposals",
            params: PendingReq(dataDir: dir.path, securityProfile: "privateCloud", offlineSessionEnforced: false)
        )
        #expect(pending.pendingCount >= 1)
        #expect(pending.items.contains { $0.id == propID && $0.domainId == "imd" && $0.tabId == "imd" })
    }

    @Test("IMD dedicated wallet FFI, .cloakvault WalletKind.imd round-trip, and spend policy caps (Phase 2C)")
    func imdWalletVaultRoundTripAndPolicyFFI() throws {
        let dir1 = try tempDir("wallet-a")
        let dir2 = try tempDir("wallet-b")
        defer {
            try? FileManager.default.removeItem(at: dir1)
            try? FileManager.default.removeItem(at: dir2)
        }
        struct DirReq: Encodable { let dataDir: String }
        struct BackingOut: Decodable {
            let backing, label, description: String
            let isOsManaged, degradedFallback: Bool
            let warning: String?
        }
        struct WalletOut: Decodable {
            let configured: Bool
            let address: String?
            let backing: BackingOut
        }

        let before: WalletOut = try CloakFFI.invoke("imd.wallet_status", params: DirReq(dataDir: dir1.path))
        #expect(!before.configured)

        let created: WalletOut = try CloakFFI.invoke("imd.wallet_create", params: DirReq(dataDir: dir1.path))
        #expect(created.configured)
        let addr = try #require(created.address)

        // Export into encrypted .cloakvault v1 and restore into fresh dir2
        let entry = try #require(WalletRecoveryVault.exportImdEntry(dataDir: dir1.path))
        #expect(entry.kind == .imd)
        #expect(entry.chainID == 1)
        #expect(entry.address.lowercased() == addr.lowercased())

        let sealed = try WalletRecoveryVault.seal(
            entries: [entry], passphrase: "correct-horse-battery-staple", rounds: 100_000
        )
        let opened = try WalletRecoveryVault.open(data: sealed, passphrase: "correct-horse-battery-staple")
        #expect(opened.entries.count == 1)
        #expect(opened.entries[0].kind == .imd)

        try WalletRecoveryVault.importImdWallet(privateKeyHex: opened.entries[0].privateKeyHex, dataDir: dir2.path)
        let restored: WalletOut = try CloakFFI.invoke("imd.wallet_status", params: DirReq(dataDir: dir2.path))
        #expect(restored.configured)
        #expect(restored.address?.lowercased() == addr.lowercased())

        // Spend policy caps and journal_state FFI round-trip
        struct PolicySetReq: Encodable {
            let dataDir: String
            let allowedRecipients: [String]
            let perRequestCapAtomic, cumulativeCapAtomic: String
            let mainnetOptInRequired: Bool
        }
        struct PolicyOut: Decodable {
            let allowedRecipients: [String]
            let mainnetOptInRequired: Bool
        }
        let pol: PolicyOut = try CloakFFI.invoke(
            "imd.policy_set",
            params: PolicySetReq(
                dataDir: dir2.path,
                allowedRecipients: ["0x4e0fa57bde726079356537e2f34d671e9f41adbc"],
                perRequestCapAtomic: "5000000000000000000",
                cumulativeCapAtomic: "25000000000000000000",
                mainnetOptInRequired: true
            )
        )
        #expect(pol.allowedRecipients.count == 1)
        #expect(pol.mainnetOptInRequired)

        // Watchdog P1 #4: FFI `imd.mcp_call` rejects remote `cloak_imd_reconcile_order` with
        // `remote_mcp_tool_forbidden` and gates remote reads when offline/localOnly.
        struct RemoteMcpReq: Encodable {
            let dataDir, securityProfile: String
            let offlineSessionEnforced, viaTor, isRemote: Bool
            let name: String
            let arguments: CloakFFIRawValue
        }
        do {
            _ = try CloakFFI.invokeRawJSONData(
                "imd.mcp_call",
                params: RemoteMcpReq(
                    dataDir: dir2.path,
                    securityProfile: "privateCloud",
                    offlineSessionEnforced: false,
                    viaTor: false,
                    isRemote: true,
                    name: "cloak_imd_reconcile_order",
                    arguments: CloakFFIRawValue(#"{"operationId":"op-1"}"#)
                )
            )
            Issue.record("Expected remote cloak_imd_reconcile_order to be forbidden on Rust FFI boundary")
        } catch let err as CloakFFIError {
            #expect(err.code == "remote_mcp_tool_forbidden")
        }
        do {
            _ = try CloakFFI.invokeRawJSONData(
                "imd.mcp_call",
                params: RemoteMcpReq(
                    dataDir: dir2.path,
                    securityProfile: "localOnly",
                    offlineSessionEnforced: true,
                    viaTor: false,
                    isRemote: true,
                    name: "cloak_imd_status",
                    arguments: CloakFFIRawValue("{}")
                )
            )
            Issue.record("Expected remote cloak_imd_status under localOnly to hit network_gate_blocked")
        } catch let err as CloakFFIError {
            #expect(err.code == "network_gate_blocked")
        }

        // Batch mixed wallet + Seat NFT ID watchlist & guided actionGraph in cloak_imd_status
        let extAddr = "0x1111111111111111111111111111111111111111"
        let batchAdded: [WatchEntry] = try CloakFFI.invoke(
            "imd.watch_add",
            params: WatchAddReq(dataDir: dir2.path, input: "\(extAddr), #17, #42", label: "External Seats")
        )
        #expect(batchAdded.count == 3)
        let statusData = try CloakFFI.invokeRawJSONData(
            "imd.mcp_call",
            params: RemoteMcpReq(
                dataDir: dir2.path,
                securityProfile: "privateCloud",
                offlineSessionEnforced: false,
                viaTor: false,
                isRemote: true,
                name: "cloak_imd_status",
                arguments: CloakFFIRawValue("{}")
            )
        )
        let statusObj = try #require(try JSONSerialization.jsonObject(with: statusData) as? [String: Any])
        #expect(statusObj["watchedWalletsCount"] as? Int == 1)
        #expect(statusObj["watchedSeatsCount"] as? Int == 2)
        let graphObj = try #require(statusObj["actionGraph"] as? [String: Any])
        #expect(graphObj["localWalletConfigured"] as? Bool == true)
        #expect(graphObj["spendPolicyConfigured"] as? Bool == true)
        let statusStr = String(decoding: statusData, as: UTF8.self)
        #expect(!statusStr.lowercased().contains(addr.lowercased()))
    }
}
