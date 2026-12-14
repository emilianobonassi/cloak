import CloakControl
import CloakFFI
import Foundation

public enum SiwaDateParser {
    public static func parse(_ raw: String?) -> Date? {
        guard let raw, !raw.isEmpty else { return nil }
        if let dt = try? Date(raw, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)) {
            return dt
        }
        return try? Date(raw, strategy: Date.ISO8601FormatStyle())
    }

    public static func shortDisplay(_ raw: String?) -> String {
        guard let date = parse(raw) else { return raw ?? "Unknown" }
        return date.formatted(date: .abbreviated, time: .shortened)
    }

    public static func remainingDisplay(until raw: String?, now: Date = .now) -> String {
        guard let expires = parse(raw) else { return "No expiry" }
        let delta = expires.timeIntervalSince(now)
        if delta <= 0 { return "Expired" }
        let minutes = Int((delta / 60).rounded(.up))
        if minutes < 60 { return "\(minutes)m left" }
        let hours = minutes / 60
        let remMin = minutes % 60
        if hours < 24 { return remMin == 0 ? "\(hours)h left" : "\(hours)h \(remMin)m left" }
        let days = hours / 24
        return "\(days)d left"
    }
}

public enum SiwaJSONValue: Codable, Equatable, Sendable {
    case null
    case bool(Bool)
    case int(Int64)
    case double(Double)
    case string(String)
    case array([SiwaJSONValue])
    case object([String: SiwaJSONValue])

    public init(from decoder: any Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let i = try? c.decode(Int64.self) { self = .int(i) }
        else if let d = try? c.decode(Double.self) { self = .double(d) }
        else if let s = try? c.decode(String.self) { self = .string(s) }
        else if let arr = try? c.decode([SiwaJSONValue].self) { self = .array(arr) }
        else if let obj = try? c.decode([String: SiwaJSONValue].self) { self = .object(obj) }
        else { self = .null }
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .null: try c.encodeNil()
        case .bool(let v): try c.encode(v)
        case .int(let v): try c.encode(v)
        case .double(let v): try c.encode(v)
        case .string(let v): try c.encode(v)
        case .array(let v): try c.encode(v)
        case .object(let v): try c.encode(v)
        }
    }

    public var prettyPrinted: String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(self), let text = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return text
    }
}

public struct SiwaGrantCallerDTO: Codable, Equatable, Hashable, Sendable {
    public let kind: String
    public let id: String?

    public init(kind: String, id: String? = nil) {
        self.kind = kind
        self.id = id
    }

    public var displayLabel: String {
        switch kind {
        case "nativeChat":
            return "Cloak on this Mac"
        case "app":
            if let id, !id.isEmpty {
                return "Connected App (\(id.prefix(8))…)"
            }
            return "Connected App"
        default:
            return kind
        }
    }
}

public struct SiwaPairingRecordDTO: Codable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String { "\(audience)|\(serviceOrigin)" }
    public let audience: String
    public let serviceOrigin: String
    public let pairingLabel: String
    public let agentName: String?
    public let accountHandle: String?
    public let pairedAt: String
}

public struct SiwaAgentRecordDTO: Codable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String { agentId }
    public let agentId: String
    public let name: String
    public let address: String
    public let chainId: UInt64
    public let subject: String
    public let custody: String
    public let custodyLabel: String
    public let secretBacking: String
    public let status: String
    public let pairings: [SiwaPairingRecordDTO]
    public let createdAt: String
    public let updatedAt: String

    public var isActive: Bool { status == "active" }
    public var isPaused: Bool { status == "paused" }
    public var isRevoked: Bool { status == "revoked" }

    public var statusDisplayLabel: String {
        switch status {
        case "active": "Active"
        case "paused": "Paused"
        case "revoked": "Revoked"
        default: status.capitalized
        }
    }

    public var shortAddress: String {
        guard address.count >= 12 else { return address }
        return "\(address.prefix(6))…\(address.suffix(4))"
    }

    public var regentsPairing: SiwaPairingRecordDTO? {
        pairings.first { $0.audience.caseInsensitiveCompare("regents") == .orderedSame }
    }

    public var isPairedOnRegents: Bool { regentsPairing != nil }

    public var pairingSummaryLabel: String {
        if let pairing = regentsPairing {
            return pairing.pairingLabel.isEmpty ? SiwaHonestyCopy.pairedBadge : pairing.pairingLabel
        }
        return "Not paired on Regents"
    }
}

public struct SiwaActionGrantDTO: Codable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String { grantId }
    public let grantId: String
    public let agentId: String
    public let authenticatedCaller: SiwaGrantCallerDTO
    public let serviceAudience: String
    public let allowedOrigins: [String]
    public let allowedActions: [String]
    public let maxCalls: UInt32
    public let usedCalls: UInt32
    public let taskLabel: String?
    public let createdAt: String
    public let expiresAt: String?
    public let revokedAt: String?

    public var remainingCalls: UInt32 {
        maxCalls > usedCalls ? maxCalls - usedCalls : 0
    }

    public var isRevoked: Bool { revokedAt != nil }
    public var isExhausted: Bool { usedCalls >= maxCalls }

    public func isExpired(now: Date = .now) -> Bool {
        guard let exp = SiwaDateParser.parse(expiresAt) else { return false }
        return now >= exp
    }

    public func isActive(now: Date = .now) -> Bool {
        !isRevoked && !isExhausted && !isExpired(now: now)
    }

    public func statusLabel(now: Date = .now) -> String {
        if isRevoked { return "Revoked" }
        if isExpired(now: now) { return "Expired" }
        if isExhausted { return "Exhausted" }
        return "Active"
    }
}

public struct SiwaSigningAuditEntryDTO: Codable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String { entryId }
    public let entryId: String
    public let recordedAt: String
    public let agentId: String
    public let subject: String
    public let grantId: String?
    public let caller: SiwaGrantCallerDTO
    public let action: String
    public let method: String
    public let path: String
    public let authority: String
    public let decision: String
    public let refusalCode: String?
    public let httpStatus: UInt16?
    public let summary: String

    public var isRefusal: Bool {
        decision == "denied" || decision == "upstream_refused" || decision == "error"
    }
}

public struct SiwaLifecycleEventDTO: Codable, Equatable, Hashable, Sendable, Identifiable {
    public var id: String { eventId }
    public let eventId: String
    public let recordedAt: String
    public let agentId: String
    public let subject: String
    public let grantId: String?
    public let kind: String
    public let summary: String

    public var displayTitle: String {
        switch kind {
        case "identity_created": "Identity created"
        case "identity_paused": "Local signing paused"
        case "identity_resumed": "Local signing resumed"
        case "identity_revoked": "Identity permanently revoked"
        case "grant_created": "Access grant approved"
        case "grant_revoked": "Access grant revoked"
        case "pairing_recorded": "Regents pairing confirmed"
        case "pairing_cleared": "Regents pairing cleared"
        default: kind.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

public struct SiwaServiceActionInfoDTO: Codable, Equatable, Hashable, Sendable, Identifiable {
    public let id: String
    public let code: String
    public let product: String
    public let productTitle: String
    public let title: String
    public let method: String
    public let path: String
    public let audience: String
    public let consequential: Bool
    public let requiresBody: Bool
    public let defaultBodyTemplate: String?
    public let summary: String

    public init(
        id: String,
        code: String,
        product: String,
        productTitle: String,
        title: String,
        method: String,
        path: String,
        audience: String,
        consequential: Bool,
        requiresBody: Bool,
        defaultBodyTemplate: String?,
        summary: String
    ) {
        self.id = id
        self.code = code
        self.product = product
        self.productTitle = productTitle
        self.title = title
        self.method = method
        self.path = path
        self.audience = audience
        self.consequential = consequential
        self.requiresBody = requiresBody
        self.defaultBodyTemplate = defaultBodyTemplate
        self.summary = summary
    }
}

public struct SiwaActionExecutionResultDTO: Codable, Equatable, Sendable {
    public let agentId: String
    public let subject: String
    public let grantId: String
    public let action: String
    public let method: String
    public let url: String
    public let httpStatus: UInt16
    public let responseBody: SiwaJSONValue
    public let remainingCalls: UInt32
}

public struct SiwaStatusResultDTO: Codable, Equatable, Sendable {
    public let agent: SiwaAgentRecordDTO
    public let status: String
}

public struct SiwaSnapshotDTO: Codable, Equatable, Sendable {
    public let agents: [SiwaAgentRecordDTO]
    public let grants: [SiwaActionGrantDTO]
    public let auditEntries: [SiwaSigningAuditEntryDTO]
    public let lifecycleEvents: [SiwaLifecycleEventDTO]
    public let actionCatalog: [SiwaServiceActionInfoDTO]
    public let defaultOrigin: String
    public let defaultAudience: String

    public static let empty = SiwaSnapshotDTO(
        agents: [],
        grants: [],
        auditEntries: [],
        lifecycleEvents: [],
        actionCatalog: [],
        defaultOrigin: "https://regents.sh",
        defaultAudience: "regents"
    )

    public func actionInfo(for code: String) -> SiwaServiceActionInfoDTO? {
        actionCatalog.first { $0.code == code || $0.id == code }
    }

    public func grants(for agentId: String) -> [SiwaActionGrantDTO] {
        grants.filter { $0.agentId == agentId }
            .sorted { ($0.createdAt) > ($1.createdAt) }
    }

    public func activityRows(for agentId: String? = nil, filter: SiwaActivityFilter = .all) -> [SiwaActivityRow] {
        let auditRows: [SiwaActivityRow] = auditEntries
            .filter { agentId == nil || $0.agentId == agentId }
            .map { entry in
                let info = actionInfo(for: entry.action)
                let title = info.map { "\($0.productTitle) · \($0.title)" } ?? entry.action.replacingOccurrences(of: "_", with: " ").capitalized
                let category: SiwaActivityRow.Category = entry.isRefusal ? .refusal : .signing
                let badge: String = switch entry.decision {
                case "allowed": entry.httpStatus.map { "HTTP \($0)" } ?? "Signed"
                case "denied": "Refused"
                case "upstream_refused": entry.httpStatus.map { "Upstream \($0)" } ?? "Upstream refused"
                case "error": "Transport error"
                default: entry.decision.capitalized
                }
                return SiwaActivityRow(
                    id: "audit:\(entry.entryId)",
                    recordedAt: entry.recordedAt,
                    agentId: entry.agentId,
                    category: category,
                    title: title,
                    subtitle: "\(entry.method) \(entry.path)",
                    summary: entry.summary,
                    badge: badge,
                    refusalCode: entry.refusalCode
                )
            }

        let lifecycleRows: [SiwaActivityRow] = lifecycleEvents
            .filter { agentId == nil || $0.agentId == agentId }
            .map { ev in
                SiwaActivityRow(
                    id: "life:\(ev.eventId)",
                    recordedAt: ev.recordedAt,
                    agentId: ev.agentId,
                    category: .lifecycle,
                    title: ev.displayTitle,
                    subtitle: ev.subject,
                    summary: ev.summary,
                    badge: "Lifecycle",
                    refusalCode: nil
                )
            }

        return (auditRows + lifecycleRows)
            .filter { filter.matches($0.category) }
            .sorted { lhs, rhs in
                let lDate = SiwaDateParser.parse(lhs.recordedAt) ?? .distantPast
                let rDate = SiwaDateParser.parse(rhs.recordedAt) ?? .distantPast
                if lDate != rDate { return lDate > rDate }
                return lhs.id > rhs.id
            }
    }
}

public enum SiwaActivityFilter: String, CaseIterable, Identifiable, Sendable {
    case all = "All"
    case signing = "Signed"
    case refusals = "Refusals"
    case lifecycle = "Lifecycle"

    public var id: String { rawValue }

    public func matches(_ category: SiwaActivityRow.Category) -> Bool {
        switch self {
        case .all: true
        case .signing: category == .signing
        case .refusals: category == .refusal
        case .lifecycle: category == .lifecycle
        }
    }
}

public struct SiwaActivityRow: Equatable, Identifiable, Sendable {
    public enum Category: Equatable, Sendable { case signing, refusal, lifecycle }
    public let id: String
    public let recordedAt: String
    public let agentId: String
    public let category: Category
    public let title: String
    public let subtitle: String
    public let summary: String
    public let badge: String
    public let refusalCode: String?
}

/// Honest product copy separating custody, pairing evidence, local pause, and permanent revocation.
public enum SiwaHonestyCopy {
    public static let pairedBadge = "Paired with a Regents account"
    public static let pairingNonConsentNote = "Pairing proves this agent is linked to your Regents account. It does not approve individual actions or spending."
    public static let pauseExplanation = "Pausing immediately stops this Mac from signing new requests and clears cached receipts. Permissions already granted on remote services stay active until disconnected there."
    public static let revokeExplanation = "Revoking permanently erases this agent’s sealed signing key on this Mac and revokes all local Cloak grants. This cannot be undone."
    public static let routineGrantNote = "Routine read requests inside this grant proceed quietly. Actions outside this grant are refused until you approve them."
    public static let consequentialBiometricNote = "Because this grant includes consequential writes, Touch ID or your Mac password is required to approve it."
}

/// Pure, testable value model for the Step 3 native grant approval sheet.
public struct SiwaGrantDraft: Equatable, Sendable {
    public static let callLimitOptions: [Int] = [1, 5, 25, 100]
    public static let durationOptions: [(label: String, minutes: Int)] = [
        ("15 minutes", 15),
        ("1 hour", 60),
        ("8 hours", 480),
        ("24 hours", 1440),
    ]

    public var selectedActionCodes: Set<String>
    public var maxCalls: Int
    public var ttlMinutes: Int
    public var taskLabel: String

    public init(
        selectedActionCodes: Set<String> = ["regents_check_in"],
        maxCalls: Int = 25,
        ttlMinutes: Int = 60,
        taskLabel: String = ""
    ) {
        self.selectedActionCodes = selectedActionCodes
        self.maxCalls = maxCalls
        self.ttlMinutes = ttlMinutes
        self.taskLabel = taskLabel
    }

    public mutating func toggle(_ code: String) {
        if selectedActionCodes.contains(code) {
            selectedActionCodes.remove(code)
        } else {
            selectedActionCodes.insert(code)
        }
    }

    public func selectedActions(from catalog: [SiwaServiceActionInfoDTO]) -> [SiwaServiceActionInfoDTO] {
        catalog.filter { selectedActionCodes.contains($0.code) }
    }

    public func hasConsequentialWrites(in catalog: [SiwaServiceActionInfoDTO]) -> Bool {
        selectedActions(from: catalog).contains { $0.consequential }
    }

    public func canApprove(in catalog: [SiwaServiceActionInfoDTO]) -> Bool {
        !selectedActions(from: catalog).isEmpty && (1...10_000).contains(maxCalls) && (1...43_200).contains(ttlMinutes)
    }

    public func productTitles(in catalog: [SiwaServiceActionInfoDTO]) -> [String] {
        var seen = Set<String>()
        var out: [String] = []
        for item in selectedActions(from: catalog) where seen.insert(item.productTitle).inserted {
            out.append(item.productTitle)
        }
        return out
    }

    public var durationLabel: String {
        Self.durationOptions.first(where: { $0.minutes == ttlMinutes })?.label ?? "\(ttlMinutes) minutes"
    }

    public func approvalHeadline(agentName: String, catalog: [SiwaServiceActionInfoDTO]) -> String {
        let products = productTitles(in: catalog)
        let target = products.isEmpty ? "Regents" : products.joined(separator: ", ")
        return "\(agentName) wants to act on \(target)"
    }

    public func approvalSummaryLines(agentName: String, catalog: [SiwaServiceActionInfoDTO]) -> [String] {
        let chosen = selectedActions(from: catalog)
        let reads = chosen.filter { !$0.consequential }.map(\.title)
        let writes = chosen.filter(\.consequential).map(\.title)
        var lines: [String] = []
        if !reads.isEmpty {
            lines.append("Allowed reads: \(reads.joined(separator: ", ")).")
        }
        if !writes.isEmpty {
            lines.append("Consequential writes: \(writes.joined(separator: ", ")).")
        }
        lines.append("Limits: up to \(maxCalls) \(maxCalls == 1 ? "call" : "calls"), expires in \(durationLabel).")
        let stillBlocked = writes.isEmpty
            ? "Requires another approval: any consequential write, publishing, or spending funds."
            : "Requires another approval: any action not checked above."
        lines.append(stillBlocked)
        return lines
    }

    public func biometricReason(agentName: String, catalog: [SiwaServiceActionInfoDTO]) -> String {
        let writes = selectedActions(from: catalog).filter(\.consequential).map(\.title)
        let joined = writes.prefix(3).joined(separator: ", ")
        return "approve consequential SIWA write access for \(agentName) (\(joined))"
    }
}

public enum SiwaIdentityBridge {
    private struct SnapshotReq: Encodable, Sendable { let dataDir: String; let auditLimit: Int }
    private struct CreateReq: Encodable, Sendable { let dataDir, name: String; let chainId: UInt64? }
    private struct AgentReq: Encodable, Sendable { let dataDir, agentId: String }
    private struct RevokeGrantReq: Encodable, Sendable { let dataDir, grantId: String }
    private struct CreateGrantReq: Encodable, Sendable {
        let dataDir, agentId: String
        let callerAppId: String?
        let actions: [String]
        let maxCalls: UInt32
        let ttlMinutes: UInt64?
        let taskLabel: String?
        let origin: String?
    }
    private struct PairReq: Encodable, Sendable {
        let dataDir, agentId, code, securityProfile: String
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy: String?
    }
    private struct StatusReq: Encodable, Sendable {
        let dataDir, agentId, securityProfile: String
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy: String?
    }
    private struct ExecReq: Encodable, Sendable {
        let dataDir, agentId, grantId: String
        let callerAppId: String?
        let action: String
        let bodyJson: String?
        let securityProfile: String
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy: String?
    }

    @concurrent
    public static func snapshot(dataDir: String, auditLimit: Int = 100) async throws -> SiwaSnapshotDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke("siwa.snapshot", params: SnapshotReq(dataDir: dataDir, auditLimit: auditLimit))
    }

    @concurrent
    public static func createIdentity(dataDir: String, name: String, chainId: UInt64? = nil) async throws -> SiwaAgentRecordDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke("siwa.create_identity", params: CreateReq(dataDir: dataDir, name: name, chainId: chainId))
    }

    @concurrent
    public static func pauseIdentity(dataDir: String, agentId: String) async throws -> SiwaAgentRecordDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke("siwa.pause_identity", params: AgentReq(dataDir: dataDir, agentId: agentId))
    }

    @concurrent
    public static func resumeIdentity(dataDir: String, agentId: String) async throws -> SiwaAgentRecordDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke("siwa.resume_identity", params: AgentReq(dataDir: dataDir, agentId: agentId))
    }

    @concurrent
    public static func revokeIdentity(dataDir: String, agentId: String) async throws -> SiwaAgentRecordDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke("siwa.revoke_identity", params: AgentReq(dataDir: dataDir, agentId: agentId))
    }

    @concurrent
    public static func createGrant(
        dataDir: String,
        agentId: String,
        callerAppId: String? = nil,
        actions: [String],
        maxCalls: UInt32,
        ttlMinutes: UInt64?,
        taskLabel: String?,
        origin: String? = nil
    ) async throws -> SiwaActionGrantDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke(
            "siwa.create_grant",
            params: CreateGrantReq(
                dataDir: dataDir, agentId: agentId, callerAppId: callerAppId,
                actions: actions, maxCalls: maxCalls, ttlMinutes: ttlMinutes,
                taskLabel: taskLabel, origin: origin
            )
        )
    }

    @concurrent
    public static func revokeGrant(dataDir: String, grantId: String) async throws -> SiwaActionGrantDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke("siwa.revoke_grant", params: RevokeGrantReq(dataDir: dataDir, grantId: grantId))
    }

    @concurrent
    public static func pairWithRegents(
        dataDir: String,
        agentId: String,
        code: String,
        securityProfile: String,
        offlineSessionEnforced: Bool,
        viaTor: Bool,
        torSocksProxy: String?
    ) async throws -> SiwaAgentRecordDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke(
            "siwa.pair_with_regents",
            params: PairReq(
                dataDir: dataDir, agentId: agentId, code: code,
                securityProfile: securityProfile, offlineSessionEnforced: offlineSessionEnforced,
                viaTor: viaTor, torSocksProxy: torSocksProxy
            )
        )
    }

    @concurrent
    public static func regentsStatus(
        dataDir: String,
        agentId: String,
        securityProfile: String,
        offlineSessionEnforced: Bool,
        viaTor: Bool,
        torSocksProxy: String?
    ) async throws -> SiwaStatusResultDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke(
            "siwa.regents_status",
            params: StatusReq(
                dataDir: dataDir, agentId: agentId,
                securityProfile: securityProfile, offlineSessionEnforced: offlineSessionEnforced,
                viaTor: viaTor, torSocksProxy: torSocksProxy
            )
        )
    }

    @concurrent
    public static func executeAction(
        dataDir: String,
        agentId: String,
        grantId: String,
        callerAppId: String? = nil,
        action: String,
        bodyJson: String? = nil,
        securityProfile: String,
        offlineSessionEnforced: Bool,
        viaTor: Bool,
        torSocksProxy: String?
    ) async throws -> SiwaActionExecutionResultDTO {
        try Task.checkCancellation()
        return try CloakFFI.invoke(
            "siwa.execute_action",
            params: ExecReq(
                dataDir: dataDir, agentId: agentId, grantId: grantId,
                callerAppId: callerAppId, action: action, bodyJson: bodyJson,
                securityProfile: securityProfile, offlineSessionEnforced: offlineSessionEnforced,
                viaTor: viaTor, torSocksProxy: torSocksProxy
            )
        )
    }
}
