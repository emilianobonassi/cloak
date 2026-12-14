import Foundation

enum IMDSection: String, CaseIterable, Identifiable, Sendable {
    case workers, request, activity, settings
    var id: Self { self }

    var title: String {
        switch self {
        case .workers: "Workers"
        case .request: "Request"
        case .activity: "Activity"
        case .settings: "Wallet & Settings"
        }
    }
}

enum IMDActivityFilter: String, CaseIterable, Identifiable, Sendable {
    case all = "Network", watching = "Watching", mine = "Mine"
    var id: Self { self }
}

enum IMDTone: String, Codable, Sendable {
    case ready, working, attention, blocked, off

    var tone: Tone {
        switch self {
        case .ready: .ready
        case .working: .working
        case .attention: .attention
        case .blocked: .blocked
        case .off: .off
        }
    }
}

enum IMDRoute: Hashable, Codable, Sendable {
    case workers, wallet(String), worker(UInt64), activity, job(UUID), goal(UUID)

    var section: IMDSection {
        switch self {
        case .workers, .wallet, .worker: .workers
        case .activity, .job, .goal: .activity
        }
    }

    var title: String {
        switch self {
        case .workers: "Workers"
        case .wallet: "Watched wallet"
        case .worker(let seat): "Seat #\(seat)"
        case .activity: "Activity"
        case .job: "Job"
        case .goal: "Goal"
        }
    }

    var isWatchTarget: Bool {
        switch self {
        case .wallet, .worker: true
        default: false
        }
    }

    /// Cross-tab safe lookup parser (SM-13 trailing `/` + R-1 cross-section routing + BU-14 cap).
    static func lookup(_ input: String) -> Self? {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, value.count <= 256 else { return nil }
        if value.utf8.count == 42,
           value.hasPrefix("0x") || value.hasPrefix("0X"),
           value.dropFirst(2).allSatisfy({ $0.isASCII && $0.isHexDigit }) {
            return .wallet("0x" + value.dropFirst(2).lowercased())
        }
        if value.hasPrefix("https://explorer.imd.fun/") {
            let rest = String(value.dropFirst("https://explorer.imd.fun/".count))
            guard !rest.contains("?"), !rest.contains("#") else { return nil }
            let clean = rest.hasSuffix("/") ? String(rest.dropLast()) : rest
            let parts = clean.split(separator: "/", omittingEmptySubsequences: false)
            guard parts.count == 2, let id = UUID(uuidString: String(parts[1])) else { return nil }
            if parts[0] == "jobs" { return .job(id) }
            if parts[0] == "goals" { return .goal(id) }
            return nil
        }
        if let id = UUID(uuidString: value) { return .job(id) }
        let seatRaw = value.hasPrefix("#") ? String(value.dropFirst()) : value
        if !seatRaw.isEmpty,
           seatRaw.allSatisfy({ $0.isASCII && $0.isNumber }),
           let seat = UInt64(seatRaw) {
            return .worker(seat)
        }
        return nil
    }

    private enum CodingKeys: String, CodingKey { case kind, value }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .kind) {
        case "workers": self = .workers
        case "wallet": self = .wallet(try c.decode(String.self, forKey: .value))
        case "worker": self = .worker(try c.decode(UInt64.self, forKey: .value))
        case "activity": self = .activity
        case "job": self = .job(try c.decode(UUID.self, forKey: .value))
        case "goal": self = .goal(try c.decode(UUID.self, forKey: .value))
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind, in: c, debugDescription: "Unknown IMDRoute kind"
            )
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .workers:
            try c.encode("workers", forKey: .kind)
        case .wallet(let addr):
            try c.encode("wallet", forKey: .kind)
            try c.encode(addr, forKey: .value)
        case .worker(let seat):
            try c.encode("worker", forKey: .kind)
            try c.encode(seat, forKey: .value)
        case .activity:
            try c.encode("activity", forKey: .kind)
        case .job(let id):
            try c.encode("job", forKey: .kind)
            try c.encode(id.uuidString.lowercased(), forKey: .value)
        case .goal(let id):
            try c.encode("goal", forKey: .kind)
            try c.encode(id.uuidString.lowercased(), forKey: .value)
        }
    }
}

struct IMDWatchEntry: Decodable, Identifiable, Equatable, Sendable {
    let kind, value: String
    let label: String?
    let addedAt: String

    var id: String { "\(kind):\(value)" }

    var route: IMDRoute? {
        if kind == "wallet" { return .wallet(value) }
        if kind == "seat", let seat = UInt64(value) { return .worker(seat) }
        return nil
    }
}

struct IMDCapabilityMatrix: Decodable, Equatable, Sendable {
    let publicReadsAllowed: Bool
    let unknownServerActions: [String]
    let summary: String
    let blockedReason: String?
}

struct IMDProgress: Decodable, Equatable, Sendable {
    let unit: String
    let accepted, total: UInt64
}

struct IMDFactRow: Decodable, Equatable, Sendable {
    let label, value: String
    let tone: IMDTone?
    let copyable: Bool
}

struct IMDListRow: Decodable, Equatable, Sendable {
    let title, detail, status: String
    let tone: IMDTone
    let target: IMDRoute?
    let fullTitle, middleTruncate: Bool
    let copyLabel, copyValue: String?

    static func simple(
        _ title: String, detail: String, status: String, tone: IMDTone, target: IMDRoute?
    ) -> Self {
        Self(
            title: title, detail: detail, status: status, tone: tone, target: target,
            fullTitle: false, middleTruncate: false, copyLabel: nil, copyValue: nil
        )
    }
}

struct IMDPageSection: Decodable, Equatable, Sendable {
    let title: String
    let headline: String?
    let progress: IMDProgress?
    let facts: [IMDFactRow]
    let rows: [IMDListRow]
    let collapsible: Bool
    let emptyText, footer: String?
}

struct IMDPageView: Decodable, Equatable, Sendable {
    let summary, draftContext: String
    let observedAt, workerState: String?
    let phaseMismatch: Bool
    let sections: [IMDPageSection]

    static func singleSection(title: String, rows: [IMDListRow], emptyText: String) -> Self {
        let sec = IMDPageSection(
            title: title, headline: nil, progress: nil, facts: [], rows: rows,
            collapsible: false, emptyText: emptyText, footer: nil
        )
        return Self(
            summary: title, draftContext: "", observedAt: nil, workerState: nil,
            phaseMismatch: false, sections: [sec]
        )
    }
}

struct IMDInspectReply: Decodable, Equatable, Sendable {
    let route: IMDRoute
    let page: IMDPageView
    let summary: String
    let previousSummary: String?
    let receivedAt, asOf: String
    let fromCache: Bool
    let versionProtocol: UInt64
    let versionCommit: String?
    let capabilities: IMDCapabilityMatrix
    let safeChatDraftFresh, safeChatDraftStale: String
}

struct IMDWorkspaceState: Decodable, Equatable, Sendable {
    let watchedCount: Int
    let capabilities: IMDCapabilityMatrix
    let watchlist: [IMDWatchEntry]
}

struct IMDDraftLeakScan: Decodable, Equatable, Sendable {
    let passed: Bool
    let secretCount, piiCount: Int
    let findings: [String]
    let advisoryDisclaimer: String
}

struct IMDDraftCheckReply: Decodable, Equatable, Sendable {
    let outputKind, draftCheckToken: String
    let disclosureScan: IMDDraftLeakScan
    let browserHandoffUrl: String
    let publicSourceUrl: String?
    let boundaryNotice: String
}

private let imdISOFractional = Date.ISO8601FormatStyle(includingFractionalSeconds: true)
private let imdISOStandard = Date.ISO8601FormatStyle()

func imdDate(_ value: String) -> Date? {
    let parsed = (try? imdISOFractional.parse(value)) ?? (try? imdISOStandard.parse(value))
    guard let parsed, parsed.timeIntervalSince1970 >= 1_577_836_800 else { return nil }
    return parsed
}
