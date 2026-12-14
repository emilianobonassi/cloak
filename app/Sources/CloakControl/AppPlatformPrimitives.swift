import CoreGraphics
import Foundation

/// Declarative posture support for any Cloak sphere integration or app card.
public enum AppPostureSupport: String, Codable, Sendable {
    case localFirst
    case torSupported
    case privateCloudOnly

    /// Evaluates runnability against `SecurityProfile.rawValue` (`"localOnly"`, `"anonCloud"`, `"privateCloud"`).
    /// Fails closed on unknown or empty profile strings.
    public func isRunnable(profileRaw: String, offline: Bool) -> Bool {
        switch self {
        case .localFirst: true
        case .torSupported: !offline && (profileRaw == "anonCloud" || profileRaw == "privateCloud")
        case .privateCloudOnly: !offline && profileRaw == "privateCloud"
        }
    }
}

/// Deduplicated, sorted future deadline schedule capped for SwiftUI `TimelineView(.explicit(...))`.
/// Reusable across Yukon tracks, Taskmarket expiry windows, and Arkhai SCM escrow deadlines.
public enum DeadlineSchedule {
    public static let defaultCap = 256

    public static func dates(from candidates: [Date?], now: Date = .now, cap: Int = defaultCap) -> [Date] {
        guard cap > 0 else { return [] }
        let future = Set(
            candidates.compactMap { $0 }.filter {
                $0.timeIntervalSinceReferenceDate.isFinite && $0 > now && $0 < Date.distantFuture
            }
        )
        return Array(future.sorted().prefix(cap))
    }
}

/// Shared injectable-clock `Retry-After` backoff gate usable across Work/Cloud/Regents stores.
public struct RateLimitGate: Equatable, Sendable {
    public var retryAfter: Date?

    public init(retryAfter: Date? = nil) {
        self.retryAfter = retryAfter
    }

    public func isLimited(at now: Date = .now) -> Bool {
        guard let retryAfter else { return false }
        return retryAfter > now
    }

    public func remainingSeconds(at now: Date = .now) -> Int {
        guard let retryAfter, retryAfter > now else { return 0 }
        let delta = retryAfter.timeIntervalSince(now)
        guard delta.isFinite && delta > 0 else { return 0 }
        return Int(min(ceil(delta), Double(Int.max / 2)))
    }

    public mutating func apply(retryAfterSeconds: TimeInterval, at now: Date = .now) {
        let safeSeconds: TimeInterval
        if retryAfterSeconds.isNaN {
            safeSeconds = 60
        } else if !retryAfterSeconds.isFinite {
            safeSeconds = retryAfterSeconds > 0 ? 3600 : 1
        } else {
            safeSeconds = min(max(retryAfterSeconds, 1), 3600)
        }
        let next = now.addingTimeInterval(safeSeconds)
        if let existing = retryAfter, existing > next {
            retryAfter = existing
        } else {
            retryAfter = next
        }
    }

    public mutating func clearIfExpired(at now: Date = .now) {
        if let retryAfter, retryAfter <= now { self.retryAfter = nil }
    }
}

/// Authentic 13-block 5×3 pixel-grid Regents Crown geometry matching `app/AppIcon.icon/Assets/crown.svg`
/// with crisp optical spacing for monochrome sidebar, rail, and picker rendering.
public enum RegentsCrownGeometry {
    public static let blocks: [(col: Int, row: Int)] = [
        (0, 0), (2, 0), (4, 0),
        (0, 1), (1, 1), (2, 1), (3, 1), (4, 1),
        (0, 2), (1, 2), (2, 2), (3, 2), (4, 2),
    ]

    public static func blockRects(in rect: CGRect, gapRatio: CGFloat = 0.28) -> (rects: [CGRect], cornerRadius: CGFloat) {
        let cols: CGFloat = 5
        let rows: CGFloat = 3
        let unitW = rect.width / (cols + (cols - 1) * gapRatio)
        let unitH = rect.height / (rows + (rows - 1) * gapRatio)
        let cell = min(unitW, unitH)
        let gap = cell * gapRatio
        let totalW = cols * cell + (cols - 1) * gap
        let totalH = rows * cell + (rows - 1) * gap
        let ox = rect.midX - totalW / 2
        let oy = rect.midY - totalH / 2
        let rx = max(0.45, cell * 0.16)
        let rects = blocks.map { (c, r) in
            CGRect(
                x: ox + CGFloat(c) * (cell + gap),
                y: oy + CGFloat(r) * (cell + gap),
                width: cell,
                height: cell
            )
        }
        return (rects, rx)
    }
}

/// Cross-sphere agent proposal DTO aligned with `cloak-core::app_platform` and Personal Agent Home.
public struct PendingProposalItemDTO: Decodable, Identifiable, Equatable, Sendable {
    public let id: String
    public let domainId: String
    public let domainTitle: String
    public let sphere: String
    public let tabId: String
    public let targetId: String?
    public let title: String
    public let exactEffect: String
    public let proposedBy: String
    public let status: String
    public let createdAt: String
    public let costMicroUsd: UInt64?
    public let staleReason: String?
}

public struct PendingProposalsSnapshotDTO: Decodable, Equatable, Sendable {
    public let policyEpoch: UInt64
    public let postureHash: String
    public let pendingCount: Int
    public let staleCount: Int
    public let countsByDomain: [String: Int]
    public let items: [PendingProposalItemDTO]

    public init(
        policyEpoch: UInt64,
        postureHash: String,
        pendingCount: Int,
        staleCount: Int,
        countsByDomain: [String: Int],
        items: [PendingProposalItemDTO]
    ) {
        self.policyEpoch = policyEpoch
        self.postureHash = postureHash
        self.pendingCount = pendingCount
        self.staleCount = staleCount
        self.countsByDomain = countsByDomain
        self.items = items
    }

    public static let empty = PendingProposalsSnapshotDTO(
        policyEpoch: 0, postureHash: "", pendingCount: 0, staleCount: 0, countsByDomain: [:], items: []
    )
}
