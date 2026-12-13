import Foundation

/// Mirrors `CloakChat.SpendCostSource` without adding a `CloakChat` dependency to `CloakAntseed`.
public enum AntseedCostSource: String, Codable, Equatable, Sendable {
    case reported
    case estimated
    case unknown
}

/// Lifecycle state of one reserved per-attempt batch spend entry.
public enum AntseedAttemptOutcome: String, Codable, Equatable, Sendable {
    case reserved
    case settledPrimary = "settled_primary"
    case settledRetryOrFailover = "settled_retry_or_failover"
    case ambiguous
    case releasedNoCharge = "released_no_charge"
}

/// Deterministic error returned when a batch attempt violates allowance or reservation invariants.
public enum AntseedCostError: Error, Codable, Equatable, Sendable {
    case allowanceExhausted(requestedMicroUSD: UInt64, remainingMicroUSD: UInt64)
    case duplicateInFlight(idempotencyKey: String)
    case reservationNotFound(UUID)
    case reservationAlreadyFinalized(UUID)
}

/// Single attempt accounting entry tied to an idempotency key, exact recipient, and transport.
public struct AntseedAttemptRecord: Codable, Equatable, Sendable, Identifiable {
    public let id: UUID
    public let idempotencyKey: String
    public let itemIndex: Int
    public let attemptIndex: Int
    public let isFailover: Bool
    public let recipient: AntseedRecipient
    public let observedTransport: AntseedTransportMode
    public let reservedMaxMicroUSD: UInt64
    public var actualMicroUSD: UInt64?
    public var feeMicroUSD: UInt64
    public var costSource: AntseedCostSource?
    public var outcome: AntseedAttemptOutcome
    public var txHash: String?
    public var note: String?
}

/// Side-by-side observed end-to-end completion cost vs. pre-flight estimate.
public struct JobCostSummary: Codable, Equatable, Sendable {
    public let estimatedPreFlightMicroUSD: UInt64
    public let observedPrimaryMicroUSD: UInt64
    public let observedRetryFailoverMicroUSD: UInt64
    public let observedFeesMicroUSD: UInt64
    public let ambiguousHeldMicroUSD: UInt64
    public let observedEndToEndMicroUSD: UInt64
    public let deltaVsEstimateMicroUSD: Int64
    public let reportedCount: Int
    public let estimatedCount: Int
    public let unknownCount: Int
    public let ambiguousCount: Int
    public let attemptsTotal: Int
    public let retriesCount: Int
    public let failoversCount: Int
    public let feeNotes: [String]
}

/// Pure-Swift per-job spend tracker mirroring `SpendLedger` reserve/settle/markAmbiguous/release
/// semantics for durable checkpoints and Plane B task-allowance reporting.
public struct AntseedBatchCostTracker: Codable, Equatable, Sendable {
    public let authorizedAllowanceMicroUSD: UInt64
    public let estimatedPreFlightMicroUSD: UInt64
    public private(set) var attempts: [AntseedAttemptRecord]
    public private(set) var feeNotes: [String]

    public init(
        authorizedAllowanceMicroUSD: UInt64,
        estimatedPreFlightMicroUSD: UInt64,
        attempts: [AntseedAttemptRecord] = [],
        feeNotes: [String] = []
    ) {
        self.authorizedAllowanceMicroUSD = authorizedAllowanceMicroUSD
        self.estimatedPreFlightMicroUSD = estimatedPreFlightMicroUSD
        self.attempts = attempts
        self.feeNotes = feeNotes
    }

    public var reservedOpenMicroUSD: UInt64 {
        attempts.filter { $0.outcome == .reserved }.reduce(0) { Self.add($0, $1.reservedMaxMicroUSD) }
    }

    public var ambiguousHeldMicroUSD: UInt64 {
        attempts.filter { $0.outcome == .ambiguous }.reduce(0) { Self.add($0, $1.reservedMaxMicroUSD) }
    }

    public var observedSettledMicroUSD: UInt64 { summary().observedEndToEndMicroUSD }

    public var remainingAllowanceMicroUSD: UInt64 {
        let committed = Self.add(Self.add(observedSettledMicroUSD, reservedOpenMicroUSD), ambiguousHeldMicroUSD)
        return authorizedAllowanceMicroUSD > committed ? (authorizedAllowanceMicroUSD - committed) : 0
    }

    public mutating func addFeeNote(_ note: String) {
        let trimmed = note.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty, !feeNotes.contains(trimmed) { feeNotes.append(trimmed) }
    }

    /// Reserves worst-case spend for one attempt with deterministic idempotency.
    public mutating func reserve(
        idempotencyKey: String,
        itemIndex: Int,
        attemptIndex: Int,
        isFailover: Bool,
        recipient: AntseedRecipient,
        transport: AntseedTransportMode,
        maxMicroUSD: UInt64
    ) -> Result<UUID, AntseedCostError> {
        if let existing = attempts.first(where: { $0.idempotencyKey == idempotencyKey }) {
            if existing.outcome == .reserved || existing.outcome == .ambiguous {
                return .failure(.duplicateInFlight(idempotencyKey: idempotencyKey))
            }
            return .failure(.reservationAlreadyFinalized(existing.id))
        }
        let remaining = remainingAllowanceMicroUSD
        guard remaining >= maxMicroUSD else {
            return .failure(.allowanceExhausted(requestedMicroUSD: maxMicroUSD, remainingMicroUSD: remaining))
        }
        let entry = AntseedAttemptRecord(
            id: UUID(), idempotencyKey: idempotencyKey, itemIndex: itemIndex, attemptIndex: attemptIndex,
            isFailover: isFailover, recipient: recipient, observedTransport: transport,
            reservedMaxMicroUSD: maxMicroUSD, actualMicroUSD: nil, feeMicroUSD: 0,
            costSource: nil, outcome: .reserved, txHash: nil, note: nil
        )
        attempts.append(entry)
        return .success(entry.id)
    }

    /// Settles a reserved or ambiguous attempt with honest `AntseedCostSource` attribution.
    @discardableResult
    public mutating func settle(
        reservationID: UUID,
        actualMicroUSD: UInt64?,
        feeMicroUSD: UInt64 = 0,
        costSource: AntseedCostSource,
        isPrimarySuccess: Bool,
        txHash: String? = nil,
        note: String? = nil
    ) -> Result<Void, AntseedCostError> {
        guard let idx = attempts.firstIndex(where: { $0.id == reservationID }) else {
            return .failure(.reservationNotFound(reservationID))
        }
        guard attempts[idx].outcome == .reserved || attempts[idx].outcome == .ambiguous else {
            return .failure(.reservationAlreadyFinalized(reservationID))
        }
        attempts[idx].actualMicroUSD = actualMicroUSD ?? attempts[idx].reservedMaxMicroUSD
        attempts[idx].feeMicroUSD = feeMicroUSD
        attempts[idx].costSource = costSource
        attempts[idx].outcome = isPrimarySuccess ? .settledPrimary : .settledRetryOrFailover
        attempts[idx].txHash = txHash
        attempts[idx].note = note
        return .success(())
    }

    @discardableResult
    public mutating func markAmbiguous(reservationID: UUID, reason: String) -> Result<Void, AntseedCostError> {
        guard let idx = attempts.firstIndex(where: { $0.id == reservationID }) else {
            return .failure(.reservationNotFound(reservationID))
        }
        guard attempts[idx].outcome == .reserved else {
            return .failure(.reservationAlreadyFinalized(reservationID))
        }
        attempts[idx].outcome = .ambiguous
        attempts[idx].note = reason
        return .success(())
    }

    public mutating func markAllOpenAmbiguous(reason: String) {
        for idx in attempts.indices where attempts[idx].outcome == .reserved {
            attempts[idx].outcome = .ambiguous
            attempts[idx].note = reason
        }
    }

    @discardableResult
    public mutating func releaseNoCharge(reservationID: UUID, reason: String) -> Result<Void, AntseedCostError> {
        guard let idx = attempts.firstIndex(where: { $0.id == reservationID }) else {
            return .failure(.reservationNotFound(reservationID))
        }
        guard attempts[idx].outcome == .reserved || attempts[idx].outcome == .ambiguous else {
            return .failure(.reservationAlreadyFinalized(reservationID))
        }
        attempts[idx].actualMicroUSD = 0
        attempts[idx].feeMicroUSD = 0
        attempts[idx].outcome = .releasedNoCharge
        attempts[idx].note = reason
        return .success(())
    }

    public func summary() -> JobCostSummary {
        var primary: UInt64 = 0
        var retryFailover: UInt64 = 0
        var fees: UInt64 = 0
        var ambiguous: UInt64 = 0
        var reported = 0
        var estimated = 0
        var unknown = 0
        var ambiguousCount = 0
        var retries = 0
        var failovers = 0

        for entry in attempts {
            if entry.attemptIndex > 0 { retries += 1 }
            if entry.isFailover { failovers += 1 }
            switch entry.outcome {
            case .settledPrimary:
                primary = Self.add(primary, entry.actualMicroUSD ?? entry.reservedMaxMicroUSD)
                fees = Self.add(fees, entry.feeMicroUSD)
            case .settledRetryOrFailover:
                retryFailover = Self.add(retryFailover, entry.actualMicroUSD ?? entry.reservedMaxMicroUSD)
                fees = Self.add(fees, entry.feeMicroUSD)
            case .ambiguous:
                ambiguous = Self.add(ambiguous, entry.reservedMaxMicroUSD)
                ambiguousCount += 1
            case .reserved, .releasedNoCharge:
                continue
            }
            if entry.outcome == .settledPrimary || entry.outcome == .settledRetryOrFailover {
                switch entry.costSource ?? .unknown {
                case .reported: reported += 1
                case .estimated: estimated += 1
                case .unknown: unknown += 1
                }
            }
        }

        let endToEnd = Self.add(Self.add(primary, retryFailover), fees)
        let delta: Int64 = if endToEnd >= estimatedPreFlightMicroUSD {
            Int64(min(endToEnd - estimatedPreFlightMicroUSD, UInt64(Int64.max)))
        } else {
            -Int64(min(estimatedPreFlightMicroUSD - endToEnd, UInt64(Int64.max)))
        }

        return JobCostSummary(
            estimatedPreFlightMicroUSD: estimatedPreFlightMicroUSD,
            observedPrimaryMicroUSD: primary,
            observedRetryFailoverMicroUSD: retryFailover,
            observedFeesMicroUSD: fees,
            ambiguousHeldMicroUSD: ambiguous,
            observedEndToEndMicroUSD: endToEnd,
            deltaVsEstimateMicroUSD: delta,
            reportedCount: reported,
            estimatedCount: estimated,
            unknownCount: unknown,
            ambiguousCount: ambiguousCount,
            attemptsTotal: attempts.count,
            retriesCount: retries,
            failoversCount: failovers,
            feeNotes: feeNotes
        )
    }

    /// Deduplicated ordered list of every recipient actually contacted across primary, retries, and failovers.
    public func actualRecipientsContacted() -> [AntseedRecipient] {
        var seen = Set<String>()
        return attempts
            .filter { $0.outcome != .releasedNoCharge }
            .map(\.recipient)
            .filter { seen.insert($0.canonicalKey).inserted }
    }

    public func allowanceStatus(
        grantID: UUID,
        jobID: UUID,
        nextQuoteMicroUSD: UInt64,
        itemsCompleted: Int,
        itemsRemaining: Int
    ) -> TaskAllowanceStatusDTO {
        TaskAllowanceStatusDTO(
            grantID: grantID, jobID: jobID,
            authorizedAllowanceMicroUSD: authorizedAllowanceMicroUSD,
            reservedMicroUSD: reservedOpenMicroUSD,
            observedSpentMicroUSD: observedSettledMicroUSD,
            ambiguousHeldMicroUSD: ambiguousHeldMicroUSD,
            nextQuoteMicroUSD: nextQuoteMicroUSD,
            itemsCompleted: itemsCompleted,
            itemsRemaining: itemsRemaining
        )
    }

    private static func add(_ lhs: UInt64, _ rhs: UInt64) -> UInt64 {
        let (sum, overflow) = lhs.addingReportingOverflow(rhs)
        return overflow ? UInt64.max : sum
    }
}
