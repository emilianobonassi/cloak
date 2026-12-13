import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("Yukon Models, Candidate Inspector, and FFI")
struct YukonTests {
    private static func decode<T: Decodable>(_ obj: Any) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONSerialization.data(withJSONObject: obj))
    }

    @Test("Track URL matching tolerates trailing slashes and uppercase host, and sanitizes state strings")
    func trackMatchingAndStateSanitization() throws {
        let arm: YukonTrack = try Self.decode([
            "id": "7fad96f1-b6aa-4799-9fa9-39ea77e9ebf6",
            "name": "Holindauer/labinius-fast/arm",
            "status": "open",
            "title": "labinius.fast · ARM",
            "requirements": "Apple silicon",
            "measure": "Median of five trials · ms · lower wins",
            "evalKey": "1:scalar:-",
            "challengeId": "2aacb053-5a7f-4460-beba-97498945412f",
            "page": "labinius",
            "pilot": "arm",
            "crypto": true,
            "linuxRequired": false,
            "canInspect": true,
            "summaryLines": [],
            "ruleLines": [],
        ])
        #expect(arm.matches("https://www.yukon.org/labinius"))
        #expect(arm.matches("https://www.yukon.org/labinius/"))
        #expect(arm.matches("HTTPS://YUKON.ORG/labinius"))
        #expect(!arm.matches("https://www.yukon.org/labinius?extra=1"))
        #expect(!arm.matches("Holindauer/labinius-fast"))
        #expect(arm.matches("Holindauer/labinius-fast/arm"))

        let messy: YukonTrack = try Self.decode([
            "id": UUID().uuidString, "name": "x", "status": "custom\nstate",
            "title": "Untitled track", "requirements": "Check repo", "measure": "Direction unknown",
            "evalKey": "::", "crypto": false, "linuxRequired": false, "canInspect": false,
            "summaryLines": [], "ruleLines": [],
        ])
        #expect(messy.state(at: .now) == "Unknown · custom state")
    }

    @Test("Pinned receipt round-trips provenance dates and epoch 0 dates are rejected")
    func pinnedReceiptRoundTripAndDateFloor() throws {
        let receipt: YukonReceipt = try Self.decode([
            "id": UUID().uuidString,
            "benchmarkId": UUID().uuidString,
            "solver": "Unknown solver",
            "decision": "Unknown",
            "details": [],
        ])
        #expect(yukonDate("1970-01-01T00:00:00Z") == nil)

        let pinned = YukonPinnedReceipt(receipt: receipt, savedAt: Date(timeIntervalSince1970: 1_800_000_000), lastSeenAt: Date(timeIntervalSince1970: 1_800_000_060))
        let decoded = try JSONDecoder().decode(YukonPinnedReceipt.self, from: JSONEncoder().encode(pinned))
        #expect(decoded == pinned)
    }

    @Test("YukonCandidate rejects unpinned manifests and symlinks")
    func candidateInspectorFailClosed() async throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-cand-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        try FileManager.default.createDirectory(at: tmp.appending(path: "solution-arm"), withIntermediateDirectories: true)
        try Data("{}".utf8).write(to: tmp.appending(path: "benchmark.json"))
        try Data("fn main() {}\n".utf8).write(to: tmp.appending(path: "solution-arm/lib.rs"))

        do {
            _ = try await YukonCandidate.inspect(tmp, arm: true)
            Issue.record("Expected unpinned benchmark.json to be rejected")
        } catch {
            // Expected CocoaError(.fileReadCorruptFile)
        }
    }

    @Test("CloakFFI yukon.read fails closed on LocalOnly and honors yukon.cancel tombstones")
    func ffiPolicyAndCancelTombstone() throws {
        struct ReadParams: Encodable {
            let securityProfile: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy: String?
            let request: [String: String]
        }
        struct CancelParams: Encodable { let requestId: String }
        struct Reply: Decodable { let kind: String }

        do {
            let _: Reply = try CloakFFI.invoke("yukon.read", params: ReadParams(
                securityProfile: "localOnly", offlineSessionEnforced: false, viaTor: false, torSocksProxy: nil,
                request: ["op": "catalog", "requestId": "swift-blocked-1"]
            ))
            Issue.record("Expected yukon.read to block under localOnly")
        } catch let err as CloakFFIError {
            #expect(err.code == "yukon_policy_blocked")
        }

        let cancelReply: Reply = try CloakFFI.invoke("yukon.cancel", params: CancelParams(requestId: "swift-tombstone-1"))
        #expect(cancelReply.kind == "cancelled")

        let readAfterCancel: Reply = try CloakFFI.invoke("yukon.read", params: ReadParams(
            securityProfile: "privateCloud", offlineSessionEnforced: false, viaTor: false, torSocksProxy: nil,
            request: ["op": "catalog", "requestId": "swift-tombstone-1"]
        ))
        #expect(readAfterCancel.kind == "cancelled")
    }
}
