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
}
