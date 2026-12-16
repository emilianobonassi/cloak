import CloakChat
import Foundation
import Testing

/// Comprehensive /break-ui fixtures and stress suite (lives in CloakTests, 0 prod LOC).
@Suite("Yukon /break-ui Edge-Case & Scale Stress Suite")
struct YukonBreakUITests {
    private static func decode<T: Decodable>(_ obj: Any) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONSerialization.data(withJSONObject: obj))
    }

    @Test("Worst-case track edge cases: URLs, epoch 0 deadlines, XSS/Markdown/RTL/emoji titles, multiline statuses")
    func worstCaseTrackSanitizationAndMatching() throws {
        let arm: YukonTrack = try Self.decode([
            "id": "7fad96f1-b6aa-4799-9fa9-39ea77e9ebf6",
            "name": "Holindauer/labinius-fast/arm", "status": "open",
            "title": "labinius.fast · ARM", "requirements": "Apple silicon dev only",
            "measure": "Median of five trials · ms · lower wins", "evalKey": "1:scalar:-",
            "challengeId": "2aacb053-5a7f-4460-beba-97498945412f",
            "page": "labinius", "pilot": "arm", "closesAt": "2027-06-01T00:00:00Z",
            "crypto": true, "linuxRequired": false, "canInspect": true,
            "summaryLines": [], "ruleLines": [],
        ])
        #expect(arm.matches("https://www.yukon.org/labinius/"))
        #expect(arm.matches("HTTPS://YUKON.ORG/LABINIUS"))
        #expect(!arm.matches("https://yukon.org/labinius?ref=evil"))
        #expect(!arm.matches("https://yukon.org/labinius#frag"))
        #expect(!arm.matches("https://evil.example.com/labinius"))

        let blankTrack: YukonTrack = try Self.decode([
            "id": UUID().uuidString, "name": " ", "status": "  \n ",
            "title": "Untitled track", "requirements": "Check repo", "measure": "Direction unknown",
            "evalKey": "::", "closesAt": "1970-01-01T00:00:00Z",
            "crypto": false, "linuxRequired": false, "canInspect": false,
            "summaryLines": [], "ruleLines": [],
        ])
        #expect(blankTrack.title == "Untitled track")
        #expect(blankTrack.deadline == nil)
        #expect(blankTrack.state(at: .now) == "Unknown")

        let xssTrack: YukonTrack = try Self.decode([
            "id": UUID().uuidString,
            "name": "Aleksandra Wiśniewska-Kowalczyk · نور الهدى عبد الرحمن · 👩🏽‍💻 Priya [link](https://evil.test)",
            "status": "paused_custom\nInjected",
            "title": "Aleksandra Wiśniewska-Kowalczyk · نور الهدى عبد الرحمن · 👩🏽‍💻 Priya [link](https://evil.test)",
            "requirements": "Check repo", "measure": "Direction unknown", "evalKey": "::",
            "crypto": false, "linuxRequired": true, "canInspect": false,
            "summaryLines": [], "ruleLines": [],
        ])
        #expect(xssTrack.host == .linux)
        #expect(!xssTrack.state(at: .now).contains("\n"))
        #expect(xssTrack.matches("Wiśniewska-Kowalczyk"))
    }

    @Test("1,000-receipt filter/match stress stays deterministic")
    func thousandRowFilterScale() throws {
        let trackID = UUID()
        let receipts: [YukonReceipt] = try (1...1000).map { i in
            try Self.decode([
                "id": UUID(uuidString: String(format: "10000000-0000-4000-8000-%012d", i))!.uuidString,
                "benchmarkId": trackID.uuidString,
                "solver": i == 777 ? "Đặng Thị Ngọc Hân · 👩🏽‍💻" : "solver-\(i)",
                "decision": i % 5 == 0 ? "Rejected" : "Accepted",
                "score": "1." + String(repeating: "0", count: 298) + "\(i % 9 + 1)",
                "details": [],
            ])
        }
        #expect(receipts.count == 1000)
        #expect(receipts.filter { $0.matches("Đặng Thị") }.count == 1)
        #expect(receipts.filter { $0.matches("10000000-0000-4000-8000-000000000777") }.count == 1)
    }

    @MainActor
    @Test("Phase 2 /break-ui worst-case charts, trials, byte caps, and RTL/XSS hypotheses")
    func phase2WorstCaseChartsTrialsAndSanitization() throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-breakui-p2-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }

        // 1,000-point frontier & Pareto arrays with non-finite outliers and extreme magnitudes.
        let frontier: [YukonFrontierPoint] = (0..<1000).map { i in
            let solver = i == 0 ? "نور الهدى · [xss](javascript:alert(1))" : "s-\(i)"
            let scoreText = i == 5 ? "NaN" : "\(1000 - i)"
            let scoreValue: Double = i == 5 ? .nan : (i == 6 ? .infinity : Double(1000 - i))
            return YukonFrontierPoint(
                id: UUID(), solver: solver, scoreText: scoreText,
                scoreValue: scoreValue, isRecord: i % 100 == 0, promoted: i == 900
            )
        }
        let pareto: [YukonParetoPoint] = (0..<1000).map { i in
            let x: Double = i == 3 ? .nan : Double(i)
            let y: Double = i == 4 ? -.infinity : Double(1000 - i)
            return YukonParetoPoint(
                id: UUID(), solver: "p-\(i)", x: x, y: y,
                onFrontier: i < 50, promoted: i == 0
            )
        }
        let board = YukonLeaderboard(leaderIds: [], evalKey: "1:scalar:-", frontier: frontier, paretoPoints: pareto)
        #expect(board.frontier.filter { $0.scoreValue.isFinite }.count == 998)
        #expect(board.paretoPoints.filter { $0.x.isFinite && $0.y.isFinite }.count == 998)

        // Huge maxSubmissionBytes + 0-trial / identical-trial experiments + overlong RTL/XSS hypothesis truncation.
        let hugeJSON = """
        {"id":"\(UUID().uuidString)","name":"huge-bench","status":"open","title":"Huge Bench","requirements":"Check repo","measure":"Lower wins","evalKey":"1:scalar:-","maxSubmissionBytes":18446744073709551615,"crypto":false,"linuxRequired":false,"canInspect":false,"summaryLines":[],"ruleLines":[]}
        """
        let hugeTrack = try JSONDecoder().decode(YukonTrack.self, from: Data(hugeJSON.utf8))
        #expect(hugeTrack.maxSubmissionBytes == UInt64.max)

        let store = YukonStore(directory: tmp)
        store.select(hugeTrack)
        let longHyp = String(repeating: "أ", count: 500)
        let longPath = String(repeating: "a/", count: 150)
        let exp = try #require(store.addExperiment(lens: .transfer, hypothesis: longHyp, targetFile: longPath, baselineMs: .infinity))
        #expect(exp.hypothesis.count == 240)
        #expect(exp.targetFile.count == 160)
        #expect(exp.baselineMs == nil)
        #expect(exp.medianMs == nil)

        // Identical trial samples produce exact median with zero spread (division-by-zero safe in strip view).
        for _ in 0..<5 { store.recordTrial(42.5, for: exp.id) }
        let updated = try #require(store.trackState.experiments.first)
        #expect(updated.medianMs == 42.5)
        #expect(updated.spreadMs?.min == 42.5 && updated.spreadMs?.max == 42.5)
    }

    @MainActor
    @Test("Action-graph readiness, approval expiry schedule, pickingFolder guard, and Break-UI fixture preservation")
    func actionGraphAndStateMachineRegressionChecks() async throws {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let expDate = now.addingTimeInterval(180)
        let trackID = UUID()
        let track: YukonTrack = try Self.decode([
            "id": trackID.uuidString, "name": "regents/kernel", "status": "open",
            "title": "Kernel Bench", "requirements": "Apple Silicon", "measure": "Lower wins",
            "evalKey": "11111111-1111-4111-8111-111111111111:scalar:-",
            "closesAt": "2028-01-01T00:00:00Z", "crypto": false, "linuxRequired": false,
            "canInspect": true, "editablePaths": ["solution-arm/lib.rs"],
            "maxSubmissionBytes": 1000, "summaryLines": [], "ruleLines": [],
        ])
        let oversizedCand: YukonCandidate = try Self.decode([
            "date": now.timeIntervalSinceReferenceDate,
            "files": [[
                "id": "solution-arm/lib.rs",
                "digest": String(repeating: "a", count: 64),
                "bytes": 2500,
                "binary": false,
                "executable": false,
            ]],
            "manifest": YukonCandidate.supportedManifest, "folder": "solution-arm",
            "preflightFindings": [] as [[String: Any]], "manifestVerified": true,
        ])
        let approvedOp: YukonSubmissionOpDTO = try Self.decode([
            "opId": UUID().uuidString, "createdAt": "2026-12-15T00:00:00Z", "updatedAt": "2026-12-15T00:00:00Z",
            "phase": "approved", "proposedBy": "Owner", "trackId": trackID.uuidString,
            "trackName": track.name, "trackTitle": track.title, "scopeLabel": "solution-arm",
            "manifestVerified": true, "totalBytes": 256, "files": [] as [[String: Any]],
            "model": "claude-sonnet-4", "harness": "claude", "publicNote": "",
            "candidateSha256": "sha256:" + String(repeating: "c", count: 64),
            "approval": ["expiresAtRfc3339": expDate.ISO8601Format()],
            "dispatchCount": 0, "nativeCliSubmitEnabled": false,
        ])

        // 1. Action graph reports exact blockers: Offline Session, over upload budget, Incognito setup, and expired approval.
        var ctx = YukonActionGraph.Context()
        ctx.online = false
        ctx.blockedMessage = "Offline Session is on."
        ctx.hasCatalog = true
        ctx.selectedTrack = track
        ctx.selectedInCatalog = true
        ctx.canPreflightInspect = true
        ctx.currentCandidate = oversizedCand
        ctx.stagedOps = [approvedOp]
        ctx.gatewayOpen = false
        ctx.spendCapSet = false
        ctx.now = expDate.addingTimeInterval(5)
        let steps = YukonActionGraph.evaluate(ctx)
        #expect(steps.first { $0.id == "access" }?.state == .blocked)
        #expect(steps.first { $0.id == "preflight" }?.detail.contains("1,500") == true)
        #expect(steps.first { $0.id == "agent" }?.ctaTarget == .openConnectedApps)
        #expect(steps.first { $0.id == "ops" }?.title == "Expired local approval")

        // 2. Schedule dates include approval expiry; refresh warns when !selectedInCatalog; Break-UI keeps fixtures.
        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-sm-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let store = YukonStore(directory: tmp, now: { now })
        let receipt: YukonReceipt = try Self.decode([
            "id": UUID().uuidString, "benchmarkId": trackID.uuidString, "solver": "alice", "decision": "Accepted", "details": [],
        ])
        store.applyBreakUIFixture(
            cache: YukonCacheFile(tracks: [track], catalogDate: now, selected: track),
            notice: nil, retryAfter: nil, cacheNeedsSave: false,
            stagedOps: [approvedOp], unsavedReceipt: receipt
        )
        #expect(store.scheduleDates(at: now).contains(where: { abs($0.timeIntervalSince(expDate)) < 2 }))
        #expect(store.unsavedReceipt?.id == receipt.id)
        await store.refreshOps(for: trackID)
        #expect(store.stagedOps.count == 1)

        let store2 = YukonStore(directory: tmp, now: { now })
        store2.select(track)
        store2.refresh(results: true)
        #expect(store2.notice?.contains("current catalog") == true)
    }

    @MainActor
    @Test("P1-2: deleteExperiment and cleared notes resist overlapping refreshOps resurrection")
    func sharedLedgerDeleteAndClearedNoteResistOverlappingRefresh() async throws {
        actor LedgerGate {
            private var release: CheckedContinuation<Void, Never>?
            private var arrived: CheckedContinuation<Void, Never>?
            private var hit = false
            private var released = false
            var listCalls = 0
            var deleteCalls = 0
            var upsertNotes: [String] = []
            var staleIDs: (UUID, UUID)?

            func setStaleIDs(_ deletedID: UUID, _ clearedNoteID: UUID) { staleIDs = (deletedID, clearedNoteID) }
            func getStaleIDs() -> (UUID, UUID)? { staleIDs }
            func recordDelete() { deleteCalls += 1 }
            func recordUpsert(_ data: Data) {
                if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                   let payload = obj["payload"] as? [String: Any],
                   let note = payload["notes"] as? String {
                    upsertNotes.append(note)
                }
            }
            func onLedgerList() async -> Int {
                listCalls += 1
                if listCalls == 1 {
                    hit = true
                    arrived?.resume()
                    arrived = nil
                    if !released {
                        await withCheckedContinuation { release = $0 }
                    }
                }
                return listCalls
            }
            func waitFirstListArrived() async {
                if hit { return }
                await withCheckedContinuation { arrived = $0 }
            }
            func releaseFirstList() {
                released = true
                release?.resume()
                release = nil
            }
        }

        let tmp = FileManager.default.temporaryDirectory.appending(path: "yukon-p12-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let trackID = UUID()
        let track: YukonTrack = try Self.decode([
            "id": trackID.uuidString, "name": "regents/ledger-race", "status": "open",
            "title": "Ledger Race Bench", "requirements": "Apple Silicon", "measure": "Lower wins",
            "evalKey": "11111111-1111-4111-8111-111111111111:scalar:-",
            "closesAt": "2028-01-01T00:00:00Z", "crypto": false, "linuxRequired": false,
            "canInspect": true, "summaryLines": [], "ruleLines": [],
        ])
        let gate = LedgerGate()
        let agentEntryID = UUID()
        let serverClearedID = UUID()
        let trackStr = trackID.uuidString.lowercased()
        let store = YukonStore(directory: tmp, invokeOps: { action, data in
            func makeEntry(_ id: UUID, hyp: String, note: String, by: String? = nil) -> String {
                let rec = by.map { ",\"recordedBy\":\"\($0)\"" } ?? ""
                return """
                {"id":"\(id.uuidString.lowercased())","trackId":"\(trackStr)","createdAt":"2026-12-15T10:00:00Z",\
                "lens":"profiler","hypothesis":"\(hyp)","targetFile":"","trialsMs":[],"status":"running","notes":"\(note)"\(rec)}
                """
            }
            switch action {
            case "list": return Data(#"{"ops":[]}"#.utf8)
            case "ledger_delete":
                await gate.recordDelete()
                return Data(#"{"deleted":true}"#.utf8)
            case "ledger_upsert":
                await gate.recordUpsert(data)
                return Data(#"{"entry":\#(makeEntry(serverClearedID, hyp: "ok", note: ""))}"#.utf8)
            case "ledger_list":
                let n = await gate.onLedgerList()
                let (delID, clrID) = await gate.getStaleIDs() ?? (serverClearedID, serverClearedID)
                let body: String
                if n == 1 {
                    body = """
                    {"entries":[\(makeEntry(delID, hyp: "Will delete while refreshing", note: "old")),\
                    \(makeEntry(clrID, hyp: "Will clear note while refreshing", note: "Keep then clear"))]}
                    """
                } else {
                    body = """
                    {"entries":[\(makeEntry(delID, hyp: "Will delete while refreshing", note: "old")),\
                    \(makeEntry(clrID, hyp: "Will clear note while refreshing", note: "")),\
                    \(makeEntry(serverClearedID, hyp: "Server cleared", note: "")),\
                    \(makeEntry(agentEntryID, hyp: "From MCP", note: "", by: "Claude Code"))]}
                    """
                }
                return Data(body.utf8)
            default: return Data("{}".utf8)
            }
        })
        store.select(track)

        let seededExp = try #require(store.addExperiment(lens: .profiler, hypothesis: "Will delete while refreshing"))
        let noteExp = try #require(store.addExperiment(lens: .systems, hypothesis: "Will clear note while refreshing"))
        store.updateExperimentNotes("Keep then clear", for: noteExp.id)
        await gate.setStaleIDs(seededExp.id, noteExp.id)

        // Start overlapping refreshOps BEFORE local mutations, pause inside ledger_list:
        let overlapping = Task { @MainActor in await store.refreshOps(for: trackID) }
        await gate.waitFirstListArrived()

        // Mutate locally while stale ledger_list (returning seededExp + noteExp="Keep then clear") is in flight:
        store.deleteExperiment(seededExp.id)
        store.updateExperimentNotes("", for: noteExp.id)
        await gate.releaseFirstList()
        await overlapping.value

        // Stale ledger_list MUST be dropped: seededExp stays deleted and noteExp keeps its cleared note "".
        #expect(!store.trackState.experiments.contains(where: { $0.id == seededExp.id }))
        #expect(store.trackState.experiments.first(where: { $0.id == noteExp.id })?.notes == "")

        // Fresh refreshOps after local writes drain: seededExp STILL excluded (tombstone), agentEntryID merged!
        await store.refreshOps(for: trackID)
        #expect(!store.trackState.experiments.contains(where: { $0.id == seededExp.id }))
        #expect(store.trackState.experiments.contains(where: { $0.id == agentEntryID }))
        // Verify server-side cleared note ("") overwrites a non-empty local note on fresh refresh:
        store.updateExperimentNotes("Local non-empty before server clear", for: serverClearedID)
        await store.refreshOps(for: trackID)
        #expect(store.trackState.experiments.first(where: { $0.id == serverClearedID })?.notes == "")
        // Delete serverClearedID locally; subsequent refresh still returning it must NEVER resurrect it:
        store.deleteExperiment(serverClearedID)
        await store.refreshOps(for: trackID)
        #expect(!store.trackState.experiments.contains(where: { $0.id == serverClearedID }))
        #expect(await gate.deleteCalls >= 2)
        #expect(await gate.upsertNotes.contains(""))
    }
}
