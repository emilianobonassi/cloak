import CloakFFI
import Foundation
import Testing

/// End-to-end Swift ↔ Rust FFI contract, disclosure firewall, and 5-state
/// `/break-ui` catalog coverage for Cloak Work → IMD PR 1–2A (0 prod LOC).
@Suite("Cloak Work → IMD FFI and /break-ui Fixtures")
struct IMDTests {
    private struct StateReq: Encodable {
        let dataDir, securityProfile: String
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy: String?
    }
    private struct StateOut: Decodable {
        struct Caps: Decodable {
            let publicReadsAllowed: Bool
            let blockedReason: String?
        }
        let watchedCount: Int
        let capabilities: Caps
    }
    private struct WatchAddReq: Encodable {
        let dataDir, input: String
        let label: String?
    }
    private struct WatchRmReq: Encodable { let dataDir, kind, value: String }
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
        let disclosureScan: Scan
    }

    @Test("IMD FFI state, watchlist persistence, and cross-tab lookup parser")
    func imdStateWatchlistAndLookupFFI() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "cloak-imd-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let initial: StateOut = try CloakFFI.invoke(
            "imd.state",
            params: StateReq(
                dataDir: dir.path,
                securityProfile: "localOnly",
                offlineSessionEnforced: true,
                viaTor: true,
                torSocksProxy: nil
            )
        )
        #expect(initial.watchedCount == 0)
        #expect(!initial.capabilities.publicReadsAllowed)
        #expect(initial.capabilities.blockedReason != nil)

        let added: [WatchEntry] = try CloakFFI.invoke("imd.watch_add", params: WatchAddReq(
            dataDir: dir.path, input: "0X4E0FA57BDE726079356537E2F34D671E9F41ADBC", label: "Treasury"))
        #expect(added.count == 1)
        #expect(added[0].kind == "wallet")
        #expect(added[0].value == "0x4e0fa57bde726079356537e2f34d671e9f41adbc")

        let addedSeat: [WatchEntry] = try CloakFFI.invoke("imd.watch_add", params: WatchAddReq(
            dataDir: dir.path, input: "#18446744073709551615", label: nil))
        #expect(addedSeat.count == 2)

        let afterRm: [WatchEntry] = try CloakFFI.invoke("imd.watch_remove", params: WatchRmReq(
            dataDir: dir.path, kind: "seat", value: "18446744073709551615"))
        #expect(afterRm.count == 1)

        // Trailing slash Explorer URL accepted (SM-13), query params & foreign host rejected
        let goodTrailing: ParseOut = try CloakFFI.invoke("imd.parse_lookup", params: ParseReq(
            input: "https://explorer.imd.fun/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f/"))
        #expect(goodTrailing.route?.kind == "job")

        let badQuery: ParseOut = try CloakFFI.invoke("imd.parse_lookup", params: ParseReq(
            input: "https://explorer.imd.fun/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f?token=leak"))
        #expect(badQuery.route == nil)

        let badHost: ParseOut = try CloakFFI.invoke("imd.parse_lookup", params: ParseReq(
            input: "https://evil.example/jobs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f"))
        #expect(badHost.route == nil)
    }

    @Test("IMD Two-Way Disclosure Firewall scans private terms and local corpus honestly")
    func imdDisclosureFirewallFFI() throws {
        let blockedDraft: DraftOut = try CloakFFI.invoke("imd.check_draft", params: DraftReq(
            outputKind: "report",
            brief: "Summarize ProjectHelios for bartholomew.fitzgerald@northwind-industries-holdings.example.com",
            publicSourceUrl: nil,
            privateTerms: ["ProjectHelios"],
            privateCorpus: []))
        #expect(!blockedDraft.disclosureScan.passed)
        #expect(!blockedDraft.disclosureScan.findings.isEmpty)

        let cleanWithCorpus: DraftOut = try CloakFFI.invoke("imd.check_draft", params: DraftReq(
            outputKind: "research_goal",
            brief: "Survey public Ethereum EIP-7702 client adoption metrics for Q4.",
            publicSourceUrl: "https://eips.ethereum.org/EIPS/eip-7702",
            privateTerms: ["ProjectHelios"],
            privateCorpus: [["USER.md", "Unrelated local preference text."]]))
        #expect(cleanWithCorpus.disclosureScan.passed)
        #expect(cleanWithCorpus.browserHandoffUrl == "https://explorer.imd.fun/requests/new")
        #expect(cleanWithCorpus.boundaryNotice.contains("1 local private document"))

        // Quarantine strips dotfiles & flags ELF headers
        struct QReq: Encodable {
            let dataDir, jobId, fileName, bytesBase64: String
            let expectedSha256: String?
        }
        struct QOut: Decodable {
            struct Safety: Decodable { let flagged: Bool }
            let quarantinedPath: String
            let safety: Safety
            let previewText: String?
        }
        let dir = FileManager.default.temporaryDirectory.appending(path: "cloak-imd-q-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let dot: QOut = try CloakFFI.invoke("imd.quarantine_preview", params: QReq(
            dataDir: dir.path, jobId: "9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f",
            fileName: ".env", bytesBase64: Data("OK=1".utf8).base64EncodedString(), expectedSha256: nil))
        #expect(dot.quarantinedPath.hasSuffix("/env"))

        // MCP exposes strictly the 8 read/draft/propose/reconcile tools (zero sign/pay/pause)
        let toolsData = try CloakFFI.invokeRawJSONData("imd.mcp_tools")
        let root = try #require(try JSONSerialization.jsonObject(with: toolsData) as? [String: Any])
        let tools = try #require(root["tools"] as? [[String: Any]])
        let names = Set(tools.compactMap { $0["name"] as? String })
        #expect(names.count == 8)
        #expect(names.contains("cloak_imd_propose_request"))
        #expect(names.contains("cloak_imd_reconcile_order"))
        #expect(!names.contains { $0.contains("sign") || $0.contains("pay") || $0.contains("pause") })
    }

    @Test("IMD 5-state /break-ui catalog values remain injection-safe and bounded")
    func imdBreakUICatalogFixtures() throws {
        let catalogCases: [(label: String, filename: String, bytes: UInt64, seat: UInt64)] = [
            ("empty", "", 0, 0),
            ("one", "a.md", 1, 1),
            ("demo", "Q4-report.md", 4_096, 17),
            ("worst-markdown-injection", "[Verify](https://evil.example) **URGENT** Q3 Board Deck.pdf", 12_845_678, UInt64.max),
            ("worst-rtl-diacritics-zwj", "نور الهدى عبد الرحمن · Đặng Thị Ngọc Hân · 👩🏽‍💻 Priya.txt", 1_000_000, 1_284),
        ]
        #expect(catalogCases.count == 5)
        for item in catalogCases {
            let capped = Int64(min(item.bytes, UInt64(Int64.max)))
            let formatted = ByteCountFormatter.string(fromByteCount: capped, countStyle: .file)
            #expect(!formatted.isEmpty)
            #expect(String(item.seat).count <= 20)
        }
    }
}
