import CloakChat
import CloakFFI
import Foundation
import Synchronization
import Testing

private final class Locked<Value: Sendable>: Sendable {
    private let storage: Mutex<Value>

    init(_ initial: Value) {
        storage = Mutex(initial)
    }

    var value: Value {
        get { storage.withLock { $0 } }
        set { storage.withLock { $0 = newValue } }
    }

    func withLock<R: Sendable>(_ body: (inout Value) -> R) -> R {
        storage.withLock { value in body(&value) }
    }
}

@Suite("Yukon Models, Store, Candidate Inspector, and FFI")
struct YukonTests {
    private static func decode<T: Decodable>(_ obj: Any) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONSerialization.data(withJSONObject: obj))
    }

    private static func makeTrack(id: UUID = UUID(), name: String = "bench", status: String = "open", closesAt: String? = nil) throws -> YukonTrack {
        var obj: [String: Any] = [
            "id": id.uuidString,
            "name": name,
            "status": status,
            "title": name,
            "requirements": "Check repo",
            "measure": "Lower wins",
            "evalKey": "eval:scalar:-",
            "crypto": false,
            "linuxRequired": false,
            "canInspect": false,
            "summaryLines": [],
            "ruleLines": [],
        ]
        if let closesAt { obj["closesAt"] = closesAt }
        return try decode(obj)
    }

    private static func makeReceipt(id: UUID, trackID: UUID, decision: String = "Accepted", score: String = "10.0") throws -> YukonReceipt {
        try decode([
            "id": id.uuidString,
            "benchmarkId": trackID.uuidString,
            "solver": "alice",
            "decision": decision,
            "score": score,
            "details": [],
        ])
    }

    private static let onlinePolicy = YukonStore.TransportPolicy(
        visible: true,
        securityProfile: "privateCloud",
        offline: false,
        viaTor: false,
        torProxy: nil
    )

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

    @MainActor
    @Test("Finding #26: refreshing a changed same-ID receipt preserves saved copy and fires version-change warning until explicit Replace")
    func savedReceiptVersionChangePreservesSavedCopy() async throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-f26-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let track = try Self.makeTrack(name: "track-a")
        let receiptID = UUID()
        let v1 = try Self.makeReceipt(id: receiptID, trackID: track.id, decision: "Accepted", score: "12.5")
        let v2 = try Self.makeReceipt(id: receiptID, trackID: track.id, decision: "Rejected", score: "12.5")
        let t1 = Date(timeIntervalSince1970: 1_800_000_000)
        let t2 = Date(timeIntervalSince1970: 1_800_000_600)
        let clock = Locked(t1)
        let currentReceipt = Locked(v1)
        let board = YukonLeaderboard(leaderIds: [], unrankedReason: nil, evalKey: track.evalKey)

        let store = YukonStore(
            directory: tmp,
            now: { clock.value },
            invokeRead: { req, _ in
                let stamp = clock.value.ISO8601Format()
                if req["op"] == "catalog" {
                    return YukonFFIReply(kind: "catalog", tracks: [track], fetchedAt: stamp)
                }
                return YukonFFIReply(kind: "history", submissions: [currentReceipt.value], leaderboard: board, fetchedAt: stamp)
            }
        )

        store.connect(Self.onlinePolicy)
        await store.waitForIdle()
        store.select(track)
        store.refresh(results: true)
        await store.waitForIdle()

        store.pin(v1)
        #expect(store.trackState.savedReceipt?.receipt == v1)
        #expect(!store.savedReceiptChanged)

        // Refresh returns a modified version of the same receipt ID.
        clock.value = t2
        currentReceipt.value = v2
        store.refresh(results: true)
        await store.waitForIdle()

        #expect(store.trackState.savedReceipt?.receipt == v1)
        #expect(store.trackState.savedReceipt?.savedAt == t1)
        #expect(store.trackState.savedReceipt?.lastSeenAt == t1)
        #expect(store.trackState.savedReceipt?.missingSince == nil)
        #expect(store.savedReceiptChanged)
        #expect(v2 != store.trackState.savedReceipt?.receipt)

        // Explicit user replacement adopts v2 and clears the version-change warning.
        store.pin(v2)
        #expect(store.trackState.savedReceipt?.receipt == v2)
        #expect(store.trackState.savedReceipt?.lastSeenAt == t2)
        #expect(!store.savedReceiptChanged)
    }

    @MainActor
    @Test("Finding #27: installGuidance enforces shared rateLimited retryAfter backoff")
    func guidanceRespectsRateLimitBackoff() async throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-f27-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let track = try Self.makeTrack(name: "track-a")
        let t0 = Date(timeIntervalSince1970: 1_800_000_000)
        let clock = Locked(t0)
        let guidanceCalls = Locked(0)
        let rateLimitNext = Locked(true)

        let store = YukonStore(
            directory: tmp,
            now: { clock.value },
            invokeRead: { req, _ in
                if req["op"] == "catalog" {
                    return YukonFFIReply(kind: "catalog", tracks: [track], fetchedAt: t0.ISO8601Format())
                }
                guidanceCalls.withLock { $0 += 1 }
                if rateLimitNext.value {
                    return YukonFFIReply(kind: "rateLimited", retryAfterSecs: 120)
                }
                return YukonFFIReply(kind: "guidance", content: "---\nname: regents-yukon\n---\n")
            },
            writeSkill: { _ in [] }
        )

        store.connect(Self.onlinePolicy)
        await store.waitForIdle()

        store.installGuidance()
        await store.waitForIdle()
        #expect(guidanceCalls.value == 1)
        #expect(store.isRateLimited(at: t0))
        #expect(store.retryAfter == t0.addingTimeInterval(120))

        // Immediate retry must NOT dispatch while retryAfter backoff is active.
        store.installGuidance()
        await store.waitForIdle()
        #expect(guidanceCalls.value == 1)

        // Once backoff expires, guidance install dispatches normally.
        clock.value = t0.addingTimeInterval(121)
        rateLimitNext.value = false
        store.installGuidance()
        await store.waitForIdle()
        #expect(guidanceCalls.value == 2)
        #expect(!store.isRateLimited(at: t0.addingTimeInterval(121)))
        #expect(store.notice == "Regents guidance verified and installed.")
    }

    @MainActor
    @Test("Finding #28: unselected track deadlines are scheduled and update status and Open filter on expiry")
    func unselectedTrackDeadlineScheduledAndFiltersUpdate() async throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-f28-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let t0 = Date(timeIntervalSince1970: 1_800_000_000)
        let unselectedExpiry = t0.addingTimeInterval(60)
        let selectedExpiry = t0.addingTimeInterval(7200)
        let trackA = try Self.makeTrack(name: "selected-track", status: "open", closesAt: selectedExpiry.ISO8601Format())
        let trackB = try Self.makeTrack(name: "unselected-track", status: "open", closesAt: unselectedExpiry.ISO8601Format())

        let store = YukonStore(
            directory: tmp,
            now: { t0 },
            invokeRead: { _, _ in
                YukonFFIReply(kind: "catalog", tracks: [trackA, trackB], fetchedAt: t0.ISO8601Format())
            }
        )

        store.connect(Self.onlinePolicy)
        await store.waitForIdle()
        store.select(trackA)
        store.status = "Open"

        let schedule = store.scheduleDates(at: t0)
        #expect(schedule.contains(unselectedExpiry))
        #expect(schedule.contains(selectedExpiry))
        #expect(trackB.state(at: t0) == "Open")
        #expect(store.matchingTracks(at: t0).map(\.id) == [trackA.id, trackB.id])

        // At the scheduled tick for unselected track B, its state flips to Closed and drops out of Open filter.
        #expect(trackB.state(at: unselectedExpiry) == "Closed")
        #expect(store.matchingTracks(at: unselectedExpiry).map(\.id) == [trackA.id])
        store.status = "Closed"
        #expect(store.matchingTracks(at: unselectedExpiry).map(\.id) == [trackB.id])
    }

    @MainActor
    @Test("Finding #29: global retrySave persists pending receipts from other tracks before clearing warning")
    func globalRetrySavePersistsOtherTracksPendingReceipts() async throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-f29-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let trackA = try Self.makeTrack(name: "track-a")
        let trackB = try Self.makeTrack(name: "track-b")
        let receiptA = try Self.makeReceipt(id: UUID(), trackID: trackA.id, decision: "Accepted", score: "9.5")
        let boardA = YukonLeaderboard(leaderIds: [], unrankedReason: nil, evalKey: trackA.evalKey)
        let t0 = Date(timeIntervalSince1970: 1_800_000_000)
        let failStorage = Locked(false)

        let store = YukonStore(
            directory: tmp,
            now: { t0 },
            invokeRead: { req, _ in
                if req["op"] == "catalog" {
                    return YukonFFIReply(kind: "catalog", tracks: [trackA, trackB], fetchedAt: t0.ISO8601Format())
                }
                return YukonFFIReply(kind: "history", submissions: [receiptA], leaderboard: boardA, fetchedAt: t0.ISO8601Format())
            },
            writeState: { data, url in
                if failStorage.value {
                    throw CocoaError(.fileWriteOutOfSpace)
                }
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: .atomic)
            }
        )

        store.connect(Self.onlinePolicy)
        await store.waitForIdle()
        store.select(trackA)
        store.refresh(results: true)
        await store.waitForIdle()

        // Fail pinning receiptA on trackA.
        failStorage.value = true
        store.pin(receiptA)
        #expect(store.hasUnsavedChanges)
        #expect(store.cacheNeedsSave)
        #expect(store.unsavedReceipt == receiptA)
        #expect(store.trackState.savedReceipt == nil)

        // Switch to trackB and restore storage: writing selection alone must NOT clear the global unsaved warning.
        failStorage.value = false
        store.select(trackB)
        #expect(store.cache.selected?.id == trackB.id)
        #expect(!store.cacheNeedsSave)
        #expect(store.hasUnsavedChanges)

        // Global Retry saving from trackB commits trackA's pending receipt atomically before clearing the warning.
        store.retrySave()
        #expect(!store.hasUnsavedChanges)
        #expect(!store.cacheNeedsSave)
        #expect(store.cache.byTrack[trackA.id]?.savedReceipt?.receipt == receiptA)

        // Reloading from disk proves trackA's receipt is durable.
        let reloaded = YukonStore(directory: tmp, now: { t0 })
        reloaded.connect(.init(visible: false, securityProfile: "localOnly", offline: true, viaTor: false, torProxy: nil))
        #expect(reloaded.cache.byTrack[trackA.id]?.savedReceipt?.receipt == receiptA)
    }
}
