import Foundation

public struct YukonObjective: Codable, Equatable, Sendable {
    public let name, direction: String
}

public struct YukonDetailLine: Codable, Equatable, Sendable {
    public let text: String
    public let mono: Bool
}

/// Thin Codable DTOs decoded from `cloak-core::yukon` FFI replies and owner-only caches.
public struct YukonTrack: Codable, Identifiable, Equatable, Sendable {
    public enum Host: String, CaseIterable, Sendable {
        case development = "Mac development", linux = "Linux required", unknown = "Check requirements"
    }

    public let id: UUID
    public let name, status, title, requirements, measure, evalKey: String
    public let challengeId: UUID?
    public let page, pilot, description, sourceUrl, closesAt: String?
    public let crypto, linuxRequired, canInspect: Bool
    public let editablePaths: [String]?
    public let objectives: [YukonObjective]?
    public let maxSubmissionBytes: UInt64?
    public let bestScoreValue: Double?
    public let higherIsBetter: Bool?
    public let summaryLines: [String]
    public let ruleLines: [YukonDetailLine]

    public var labinius: Bool { pilot == "arm" || pilot == "x86" }
    public var isArmPilot: Bool { pilot == "arm" }
    public var deadline: Date? { closesAt.flatMap(yukonDate) }
    public var displayTitle: String { let t = title.trimmingCharacters(in: .whitespacesAndNewlines); return t.isEmpty ? "Untitled" : t }

    public var host: Host {
        if linuxRequired { return .linux }
        #if arch(arm64)
        if pilot == "arm" || pilot == "inkling" { return .development }
        #endif
        return .unknown
    }

    public func matches(_ input: String) -> Bool {
        let q = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if q.isEmpty { return true }
        if let uuid = UUID(uuidString: q) { return id == uuid || challengeId == uuid }
        if let url = URL(string: q), let scheme = url.scheme?.lowercased(), !scheme.isEmpty {
            let host = url.host?.lowercased()
            let segs = url.pathComponents.filter { $0 != "/" }
            return scheme == "https" && (host == "yukon.org" || host == "www.yukon.org")
                && segs.count == 1 && page == segs[0].lowercased() && url.query == nil && url.fragment == nil
        }
        return q.contains("/") ? (name == q) : (title.localizedCaseInsensitiveContains(q) || name.localizedCaseInsensitiveContains(q))
    }

    public func state(at now: Date) -> String {
        if status == "closed" || (deadline.map { $0 <= now } == true) { return "Closed" }
        if status == "open" && (closesAt == nil || deadline != nil) { return "Open" }
        if status == "paused" || status == "failed" { return status.capitalized }
        let cleaned = status.components(separatedBy: .newlines).map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }.joined(separator: " ")
        return cleaned.isEmpty ? "Unknown" : "Unknown · \(cleaned)"
    }
}

public struct YukonReceipt: Codable, Identifiable, Equatable, Sendable {
    public let id, benchmarkId: UUID
    public let solver, decision: String
    public let solverAccountId: UUID?
    public let createdAt, promotionStatus, score, claimedScoreText: String?
    public let scoreValue: Double?
    public let objectiveValues: [Double]?
    public let isAccepted: Bool?
    public let submittedRev, evaluatedRev, promotedRev: String?
    public let details: [YukonDetailLine]
    public var displaySolver: String { let s = solver.trimmingCharacters(in: .whitespacesAndNewlines); return s.isEmpty ? "Unknown solver" : s }

    public func matches(_ query: String) -> Bool {
        if query.isEmpty { return true }
        if let uuid = UUID(uuidString: query) { return id == uuid || solverAccountId == uuid }
        return solver.localizedCaseInsensitiveContains(query) || id.uuidString.localizedCaseInsensitiveContains(query)
    }
}

public struct YukonPinnedReceipt: Codable, Equatable, Sendable {
    public let receipt: YukonReceipt
    public let savedAt: Date
    public var lastSeenAt: Date
    public var missingSince: Date?
}

public struct YukonFrontierPoint: Codable, Identifiable, Equatable, Sendable {
    public let id: UUID
    public let solver, scoreText: String
    public let createdAt: String?
    public let scoreValue: Double
    public let isRecord, promoted: Bool

    public init(
        id: UUID, solver: String, createdAt: String? = nil,
        scoreText: String, scoreValue: Double, isRecord: Bool, promoted: Bool
    ) {
        self.id = id
        self.solver = solver
        self.createdAt = createdAt
        self.scoreText = scoreText
        self.scoreValue = scoreValue
        self.isRecord = isRecord
        self.promoted = promoted
    }
}

public struct YukonParetoPoint: Codable, Identifiable, Equatable, Sendable {
    public let id: UUID
    public let solver: String
    public let x, y: Double
    public let onFrontier, promoted: Bool

    public init(id: UUID, solver: String, x: Double, y: Double, onFrontier: Bool, promoted: Bool) {
        self.id = id
        self.solver = solver
        self.x = x
        self.y = y
        self.onFrontier = onFrontier
        self.promoted = promoted
    }
}

public struct YukonLeaderboard: Codable, Equatable, Sendable {
    public let leaderIds: [UUID]
    public let unrankedReason: String?
    public let evalKey: String
    public let frontier: [YukonFrontierPoint]
    public let paretoPoints: [YukonParetoPoint]

    public init(
        leaderIds: [UUID], unrankedReason: String? = nil, evalKey: String,
        frontier: [YukonFrontierPoint] = [], paretoPoints: [YukonParetoPoint] = []
    ) {
        self.leaderIds = leaderIds
        self.unrankedReason = unrankedReason
        self.evalKey = evalKey
        self.frontier = frontier
        self.paretoPoints = paretoPoints
    }

    private enum CodingKeys: String, CodingKey { case leaderIds, unrankedReason, evalKey, frontier, paretoPoints }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        leaderIds = try c.decode([UUID].self, forKey: .leaderIds)
        unrankedReason = try c.decodeIfPresent(String.self, forKey: .unrankedReason)
        evalKey = try c.decode(String.self, forKey: .evalKey)
        frontier = try c.decodeIfPresent([YukonFrontierPoint].self, forKey: .frontier) ?? []
        paretoPoints = try c.decodeIfPresent([YukonParetoPoint].self, forKey: .paretoPoints) ?? []
    }
}

public struct YukonHistory: Codable, Equatable, Sendable {
    public let submissions: [YukonReceipt]
    public let leaderboard: YukonLeaderboard
    public init(submissions: [YukonReceipt], leaderboard: YukonLeaderboard) {
        self.submissions = submissions
        self.leaderboard = leaderboard
    }
}

public struct YukonPreflightFinding: Codable, Identifiable, Equatable, Sendable {
    public var id: String { "\(path):\(line):\(kind)" }
    public let path, kind: String
    public let line: Int
}

public struct YukonPreflightReply: Codable, Equatable, Sendable {
    public var findings: [YukonPreflightFinding] = []
    public var scrubbedNotes: String?
    public var scrubbedCount: Int = 0
}

/// First-class local research hypothesis & 5-trial telemetry card persisted per track.
public struct YukonExperiment: Codable, Identifiable, Equatable, Sendable {
    public enum Status: String, CaseIterable, Codable, Sendable {
        case planned = "Planned", running = "Running", deadEnd = "Dead end", win = "Frontier win", promoted = "Promoted"
    }

    public let id: UUID
    public let createdAt: Date
    public var lens: YukonLens
    public var hypothesis, targetFile, notes: String
    public var baselineMs: Double?
    public var trialsMs: [Double]
    public var observedModel, observedRoute: String?
    public var observedSpendMicroUSD: UInt64
    public var status: Status

    public init(
        id: UUID = UUID(), createdAt: Date = .now, lens: YukonLens = .profiler,
        hypothesis: String, targetFile: String = "", baselineMs: Double? = nil,
        trialsMs: [Double] = [], observedModel: String? = nil, observedRoute: String? = nil,
        observedSpendMicroUSD: UInt64 = 0, status: Status = .planned, notes: String = ""
    ) {
        self.id = id
        self.createdAt = createdAt
        self.lens = lens
        self.hypothesis = hypothesis
        self.targetFile = targetFile
        self.baselineMs = baselineMs
        self.trialsMs = trialsMs
        self.observedModel = observedModel
        self.observedRoute = observedRoute
        self.observedSpendMicroUSD = observedSpendMicroUSD
        self.status = status
        self.notes = notes
    }

    public static func median(of samples: [Double]) -> Double? {
        let valid = samples.filter { $0.isFinite && $0 > 0 }.sorted()
        guard !valid.isEmpty else { return nil }
        let mid = valid.count / 2
        return valid.count.isMultiple(of: 2) ? (valid[mid - 1] + valid[mid]) / 2.0 : valid[mid]
    }

    public var validTrialsMs: [Double] { trialsMs.filter { $0.isFinite && $0 > 0 }.sorted() }
    public var medianMs: Double? { Self.median(of: trialsMs) }
    public var spreadMs: (min: Double, max: Double)? {
        let valid = validTrialsMs
        guard let lo = valid.first, let hi = valid.last else { return nil }
        return (lo, hi)
    }
    public func gapToOfficial(_ official: Double?, higherWins: Bool) -> Double? {
        guard let median = medianMs, let official, official.isFinite else { return nil }
        return higherWins ? (median - official) : (official - median)
    }
}

/// Cross-Cloak campaign brief preferences persisted locally (never auto-executes or spends funds).
public struct YukonCampaignPlan: Codable, Equatable, Sendable {
    public enum FundingRail: String, CaseIterable, Codable, Sendable {
        case tempoX402 = "Tempo x402", privacyPools = "Privacy Pools v2", railgun = "RAILGUN"
        case zcash = "Zcash Orchard", stealthPayout = "ERC-5564 Stealth"
    }

    public var budgetCapUSD = "10.00"
    public var stealthPrivateCloudOnly = true
    public var localHybridTriage = true
    public var fundingRail: FundingRail = .tempoX402
    public var syncKeyfleet = false
    public var logTechtree = true
    public var usePatchbayFixes = true
    public var requireHumanApproval = true
    public init() {}
}

/// Honest session attribution distilled from live `Door.requests` for the configured agent.
public struct YukonObservedAttribution: Equatable, Sendable {
    public let requestCount, promptTokens, completionTokens, cachedPromptTokens, teeVerifiedCount, secretsBlockedCount: Int
    public let models, routes: [String]
    public let chargedMicroUSD: UInt64

    public static let empty = YukonObservedAttribution(
        requestCount: 0, models: [], routes: [], promptTokens: 0, completionTokens: 0,
        cachedPromptTokens: 0, chargedMicroUSD: 0, teeVerifiedCount: 0, secretsBlockedCount: 0
    )

    public init(
        requestCount: Int, models: [String], routes: [String], promptTokens: Int, completionTokens: Int,
        cachedPromptTokens: Int, chargedMicroUSD: UInt64, teeVerifiedCount: Int, secretsBlockedCount: Int
    ) {
        self.requestCount = requestCount
        self.models = models
        self.routes = routes
        self.promptTokens = promptTokens
        self.completionTokens = completionTokens
        self.cachedPromptTokens = cachedPromptTokens
        self.chargedMicroUSD = chargedMicroUSD
        self.teeVerifiedCount = teeVerifiedCount
        self.secretsBlockedCount = secretsBlockedCount
    }

    public var hasTraffic: Bool { requestCount > 0 }
    public var modelSummary: String { models.isEmpty ? "Unknown" : models.joined(separator: ", ") }
    public var routeSummary: String { routes.isEmpty ? "Unobserved" : routes.joined(separator: ", ") }
}

public enum YukonExportKind: String, Sendable {
    case submissionNote = "Submission note"
    case discussionDraft = "GitHub Discussion draft"
    case trackBrief = "Track research brief"
}

/// Durable staged / proposed / approved / reconciling Yukon submission record from `cloak-core::yukon_ops`.
public struct YukonSubmissionOpDTO: Codable, Identifiable, Equatable, Sendable {
    public struct ApprovalSummary: Codable, Equatable, Sendable {
        public let expiresAtRfc3339: String
    }

    public let opId: UUID
    public let createdAt, updatedAt, phase, proposedBy: String
    public let trackId: UUID
    public let trackName, trackTitle, scopeLabel, candidateSha256: String
    public let manifestVerified: Bool
    public let totalBytes: Int
    public let files: [YukonCandidate.Entry]
    public let model, harness: String?
    public let publicNote: String
    public let approval: ApprovalSummary?
    public let approvalDigest: String?
    public let dispatchCount: Int
    public let remoteSubmissionId: UUID?
    public let officialScore, rejectionReason, promotionStatus, statusNote: String?
    public let nativeCliSubmitEnabled: Bool

    public var id: UUID { opId }
    public func isApprovalExpired(at now: Date) -> Bool {
        guard phase == "approved", let raw = approval?.expiresAtRfc3339, let exp = yukonDate(raw) else { return false }
        return exp <= now
    }
    public var phaseLabel: String {
        switch phase {
        case "staged": "Staged"
        case "pendingOwnerApproval": "Awaiting review"
        case "approved": "Approved locally"
        case "dispatched": "Dispatched"
        case "checkingSubmission": "Checking receipt"
        case "needsAttention": "Needs attention"
        case "accepted": "Accepted"
        case "rejected": "Rejected"
        case "promoted": "Promoted"
        case "cancelled": "Cancelled"
        case "withdrawn": "Withdrawn"
        default: "Unknown"
        }
    }
}

public func yukonDate(_ value: String) -> Date? {
    let parsed = (try? Date(value, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)))
        ?? (try? Date(value, strategy: .iso8601))
    return parsed.flatMap { $0.timeIntervalSince1970 >= 1_577_836_800 ? $0 : nil }
}
