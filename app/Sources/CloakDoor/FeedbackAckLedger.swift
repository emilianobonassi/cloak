import CloakChat
import Foundation

public struct FeedbackAckRecord: Codable, Equatable, Identifiable, Sendable, CustomDebugStringConvertible {
    public let id: String
    public let statusToken: String
    public let kind: String
    public let preview: String
    public let sentAt: Date
    public var acknowledgedAt: Date?
    public var acknowledgmentNote: String?
    public var patchbayThreadURL: String?
    public var dismissedAt: Date?

    public init(
        id: String,
        statusToken: String,
        kind: String,
        preview: String,
        sentAt: Date = Date(),
        acknowledgedAt: Date? = nil,
        acknowledgmentNote: String? = nil,
        patchbayThreadURL: String? = nil,
        dismissedAt: Date? = nil
    ) {
        self.id = id
        self.statusToken = statusToken
        self.kind = kind
        self.preview = preview
        self.sentAt = sentAt
        self.acknowledgedAt = acknowledgedAt
        self.acknowledgmentNote = acknowledgmentNote
        self.patchbayThreadURL = patchbayThreadURL
        self.dismissedAt = dismissedAt
    }

    public var isAcknowledged: Bool {
        acknowledgedAt != nil
    }

    public var validatedPatchbayURL: URL? {
        FeedbackStatusUpdate.validatePatchbayURL(patchbayThreadURL)
    }

    public var debugDescription: String {
        "FeedbackAckRecord(id: \(id), kind: \(kind), acknowledged: \(isAcknowledged), "
            + "dismissed: \(dismissedAt != nil), statusToken: [redacted])"
    }
}

/// Pure, testable state reducer for locally tracked feedback receipts and their
/// acknowledgement notifications. Strictly suppresses both polling and UI
/// notifications whenever Cloak is not in `.privateCloud` (e.g. Local-only or
/// Strict Offline Session).
public enum FeedbackAckLedger {
    public static let maxStoredRecords = 20
    public static let maxAcknowledgmentNoteCharacters = 500
    public static let retentionSeconds: TimeInterval = 60 * 24 * 60 * 60
    public static let postAckPatchbayPollSeconds: TimeInterval = 14 * 24 * 60 * 60

    public static func recordSubmission(
        records: [FeedbackAckRecord],
        receipt: FeedbackSubmissionReceipt,
        kind: FeedbackKind,
        preview: String,
        now: Date = Date()
    ) -> [FeedbackAckRecord] {
        guard let token = receipt.statusToken?.trimmingCharacters(in: .whitespacesAndNewlines),
              !token.isEmpty,
              !receipt.id.isEmpty
        else {
            return prune(records, now: now)
        }

        let cleanPreview = String(
            preview
                .components(separatedBy: .whitespacesAndNewlines)
                .filter { !$0.isEmpty }
                .joined(separator: " ")
                .prefix(90)
        )
        let entry = FeedbackAckRecord(
            id: receipt.id,
            statusToken: token,
            kind: kind.rawValue,
            preview: cleanPreview.isEmpty ? "Screenshot submission" : cleanPreview,
            sentAt: now
        )
        let withoutDuplicate = records.filter { $0.id != receipt.id }
        return prune([entry] + withoutDuplicate, now: now)
    }

    public static func queryItems(
        from records: [FeedbackAckRecord],
        securityProfile: SecurityProfile,
        includeDismissed: Bool = false,
        now: Date = Date()
    ) -> [FeedbackStatusQueryItem] {
        guard securityProfile == .privateCloud else {
            return []
        }
        return prune(records, now: now)
            .filter { record in
                if !record.isAcknowledged {
                    return true
                }
                if !includeDismissed && record.dismissedAt != nil {
                    return false
                }
                if record.patchbayThreadURL == nil && now.timeIntervalSince(record.sentAt) <= postAckPatchbayPollSeconds {
                    return true
                }
                return false
            }
            .prefix(FeedbackSubmitter.maxStatusQueryItems)
            .map { FeedbackStatusQueryItem(id: $0.id, token: $0.statusToken) }
    }

    public static func apply(
        updates: [FeedbackStatusUpdate],
        to records: [FeedbackAckRecord],
        now: Date = Date()
    ) -> [FeedbackAckRecord] {
        guard !updates.isEmpty else {
            return prune(records, now: now)
        }
        let byID = Dictionary(updates.map { ($0.id, $0) }, uniquingKeysWith: { _, latest in latest })
        let updated = records.map { record -> FeedbackAckRecord in
            guard let update = byID[record.id] else {
                return record
            }
            var copy = record
            if update.acknowledged {
                if copy.acknowledgedAt == nil {
                    copy.acknowledgedAt = update.acknowledgedAt.flatMap(parseISO8601) ?? now
                }
                let trimmedNote = update.acknowledgmentNote?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .prefix(maxAcknowledgmentNoteCharacters)
                copy.acknowledgmentNote = (trimmedNote?.isEmpty == false) ? trimmedNote.map(String.init) : nil
            }
            if let validURL = update.validatedPatchbayURL {
                copy.patchbayThreadURL = validURL.absoluteString
            }
            return copy
        }
        return prune(updated, now: now)
    }

    private static func parseISO8601(_ raw: String) -> Date? {
        let standard = ISO8601DateFormatter()
        if let date = standard.date(from: raw) {
            return date
        }
        standard.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return standard.date(from: raw)
    }

    public static func visibleNotifications(
        in records: [FeedbackAckRecord],
        securityProfile: SecurityProfile
    ) -> [FeedbackAckRecord] {
        guard securityProfile == .privateCloud else {
            return []
        }
        return records.filter { $0.isAcknowledged && $0.dismissedAt == nil }
    }

    public static func dismiss(
        id: String,
        in records: [FeedbackAckRecord],
        now: Date = Date()
    ) -> [FeedbackAckRecord] {
        records.map { record in
            guard record.id == id else {
                return record
            }
            var copy = record
            copy.dismissedAt = now
            return copy
        }
    }

    public static func prune(
        _ records: [FeedbackAckRecord],
        now: Date = Date()
    ) -> [FeedbackAckRecord] {
        let cutoff = now.addingTimeInterval(-retentionSeconds)
        return Array(
            records
                .filter { $0.sentAt >= cutoff }
                .sorted { $0.sentAt > $1.sentAt }
                .prefix(maxStoredRecords)
        )
    }
}
