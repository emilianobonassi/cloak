import Foundation

public struct YukonDetailLine: Codable, Equatable, Sendable {
    public let text: String
    public let mono: Bool

    public init(text: String, mono: Bool) {
        self.text = text
        self.mono = mono
    }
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
    public let summaryLines: [String]
    public let ruleLines: [YukonDetailLine]

    public var labinius: Bool { pilot == "arm" || pilot == "x86" }
    public var isArmPilot: Bool { pilot == "arm" }
    public var deadline: Date? { closesAt.flatMap(yukonDate) }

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
    public let createdAt, promotionStatus, score: String?
    public let details: [YukonDetailLine]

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

    public init(receipt: YukonReceipt, savedAt: Date, lastSeenAt: Date, missingSince: Date? = nil) {
        self.receipt = receipt
        self.savedAt = savedAt
        self.lastSeenAt = lastSeenAt
        self.missingSince = missingSince
    }
}

public struct YukonLeaderboard: Codable, Equatable, Sendable {
    public let leaderIds: [UUID]
    public let unrankedReason: String?
    public let evalKey: String

    public init(leaderIds: [UUID], unrankedReason: String? = nil, evalKey: String) {
        self.leaderIds = leaderIds
        self.unrankedReason = unrankedReason
        self.evalKey = evalKey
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

public func yukonDate(_ value: String) -> Date? {
    let parsed = (try? Date(value, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)))
        ?? (try? Date(value, strategy: .iso8601))
    return parsed.flatMap { $0.timeIntervalSince1970 > 0 ? $0 : nil }
}
