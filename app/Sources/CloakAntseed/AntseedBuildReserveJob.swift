import CloakControl
import Foundation

/// Lifecycle states of the serving yield lease (coupled to a canonical `DeviceReservation`).
public enum AntseedServingYieldState: String, Codable, Equatable, Sendable {
    case inactive, drainingStop = "draining_stop", yieldedHeld = "yielded_held"
    case stopUnconfirmed = "stop_unconfirmed", cancelledByOwner = "cancelled_by_owner"
    case resumeEvaluating = "resume_evaluating", resumed, resumeBlocked = "resume_blocked"
}

public enum AntseedServingTargetKind: String, Codable, Equatable, Sendable {
    case colony, seller
}

/// Exact reasons conditional serving resume can be blocked (every failure is surfaced explicitly).
public enum AntseedResumeBlockReason: String, Codable, Equatable, Hashable, Sendable {
    case reservationTimedOut = "reservation_timed_out"
    case competingReservationActive = "competing_reservation_active"
    case ownerCancelledDuringYield = "owner_cancelled_during_yield"
    case grantRevokedOrExpired = "grant_revoked_or_expired"
    case grantDigestChanged = "grant_digest_changed"
    case agentPausedOrRevoked = "agent_paused_or_revoked"
    case postureOfflineOrLocalOnly = "posture_offline_or_local_only"
    case postureTorUnsupported = "posture_tor_unsupported"
    case hostOnBattery = "host_on_battery"
    case hostLowPowerMode = "host_low_power_mode"
    case hostHighThermal = "host_high_thermal"
    case hostQuietHours = "host_quiet_hours"
    case hostInsufficientRAM = "host_insufficient_ram"
    case competingDarkbloomServing = "competing_darkbloom_serving"
    case competingLocalMLXOrTraining = "competing_local_mlx_or_training"
    case servingTargetIntegrityChanged = "serving_target_integrity_changed"
    case servingProcessConflict = "serving_process_conflict"
    case servingNotOwnedBeforeYield = "serving_not_owned_before_yield"
    case appRestartedRequiresOwnerReview = "app_restarted_requires_owner_review"
    case terminatedByQuit = "terminated_by_quit"
}

public struct AntseedHostConditions: Codable, Equatable, Sendable {
    public let onBattery, pauseOnBattery, lowPowerMode: Bool
    public let thermalSeriousOrCritical, pauseOnHighThermal, inQuietHours: Bool
    public let ramHeadroomSufficient, darkbloomServingActive, localInferenceOrTrainingActive: Bool

    public init(
        onBattery: Bool = false, pauseOnBattery: Bool = true, lowPowerMode: Bool = false,
        thermalSeriousOrCritical: Bool = false, pauseOnHighThermal: Bool = true,
        inQuietHours: Bool = false, ramHeadroomSufficient: Bool = true,
        darkbloomServingActive: Bool = false, localInferenceOrTrainingActive: Bool = false
    ) {
        self.onBattery = onBattery
        self.pauseOnBattery = pauseOnBattery
        self.lowPowerMode = lowPowerMode
        self.thermalSeriousOrCritical = thermalSeriousOrCritical
        self.pauseOnHighThermal = pauseOnHighThermal
        self.inQuietHours = inQuietHours
        self.ramHeadroomSufficient = ramHeadroomSufficient
        self.darkbloomServingActive = darkbloomServingActive
        self.localInferenceOrTrainingActive = localInferenceOrTrainingActive
    }

    public func blockingReasons() -> [AntseedResumeBlockReason] {
        var reasons: [AntseedResumeBlockReason] = []
        if onBattery && pauseOnBattery { reasons.append(.hostOnBattery) }
        if lowPowerMode { reasons.append(.hostLowPowerMode) }
        if thermalSeriousOrCritical && pauseOnHighThermal { reasons.append(.hostHighThermal) }
        if inQuietHours { reasons.append(.hostQuietHours) }
        if !ramHeadroomSufficient { reasons.append(.hostInsufficientRAM) }
        if darkbloomServingActive { reasons.append(.competingDarkbloomServing) }
        if localInferenceOrTrainingActive { reasons.append(.competingLocalMLXOrTraining) }
        return reasons
    }
}

public struct AntseedPreYieldSnapshot: Codable, Equatable, Sendable {
    public let servingKind: AntseedServingTargetKind
    public let originalGrantID: UUID?
    public let originalGrantDigest: String?
    public let targetConfigDigest: String
    public let workerIdentityDigest: String?
    public let preYieldPostureHash: String
    public let wasRunningByOwner: Bool

    public init(
        servingKind: AntseedServingTargetKind, originalGrantID: UUID? = nil,
        originalGrantDigest: String? = nil, targetConfigDigest: String,
        workerIdentityDigest: String? = nil, preYieldPostureHash: String,
        wasRunningByOwner: Bool = true
    ) {
        self.servingKind = servingKind
        self.originalGrantID = originalGrantID
        self.originalGrantDigest = originalGrantDigest
        self.targetConfigDigest = targetConfigDigest
        self.workerIdentityDigest = workerIdentityDigest
        self.preYieldPostureHash = preYieldPostureHash
        self.wasRunningByOwner = wasRunningByOwner
    }
}

public struct AntseedResumeEvaluationInput: Sendable {
    public let explicitRelease: Bool
    public let otherActiveReservationsCount: Int
    public let grantStillActive: Bool
    public let currentGrantDigest: String?
    public let agentPausedOrRevoked: Bool
    public let posture: PolicySnapshot
    public let hostConditions: AntseedHostConditions
    public let currentTargetConfigDigest: String
    public let currentWorkerIdentityDigest: String?
    public let servingRoleCurrentlyClear: Bool
    public let hasVerifiedTorWrapper: Bool

    public init(
        explicitRelease: Bool = true, otherActiveReservationsCount: Int = 0,
        grantStillActive: Bool = true, currentGrantDigest: String? = nil,
        agentPausedOrRevoked: Bool = false, posture: PolicySnapshot,
        hostConditions: AntseedHostConditions = AntseedHostConditions(),
        currentTargetConfigDigest: String, currentWorkerIdentityDigest: String? = nil,
        servingRoleCurrentlyClear: Bool = true, hasVerifiedTorWrapper: Bool = false
    ) {
        self.explicitRelease = explicitRelease
        self.otherActiveReservationsCount = otherActiveReservationsCount
        self.grantStillActive = grantStillActive
        self.currentGrantDigest = currentGrantDigest
        self.agentPausedOrRevoked = agentPausedOrRevoked
        self.posture = posture
        self.hostConditions = hostConditions
        self.currentTargetConfigDigest = currentTargetConfigDigest
        self.currentWorkerIdentityDigest = currentWorkerIdentityDigest
        self.servingRoleCurrentlyClear = servingRoleCurrentlyClear
        self.hasVerifiedTorWrapper = hasVerifiedTorWrapper
    }
}

/// Durable serving yield lease coordinating pause, sleep/restart safety, TTL timeout,
/// and all 6 Safe Conditional Resume Predicates (projects 1:1 to `CloakControl.ServingYieldLease`).
public struct AntseedServingYieldLease: Codable, Equatable, Sendable {
    public let reservationID: UUID
    public let jobID: UUID
    public let createdAt: Date
    public let expiresAt: Date
    public private(set) var state: AntseedServingYieldState
    public let snapshot: AntseedPreYieldSnapshot
    public private(set) var ownerCancelledDuringYield: Bool
    public private(set) var sleptDuringYield: Bool
    public private(set) var timedOutByTTL: Bool
    public private(set) var terminatedByQuit: Bool
    public private(set) var interruptedByRestart: Bool
    public private(set) var blockedReasons: [AntseedResumeBlockReason]

    public init(
        reservationID: UUID = UUID(), jobID: UUID, createdAt: Date = .now,
        ttlSeconds: TimeInterval = 3600, snapshot: AntseedPreYieldSnapshot
    ) {
        let floored = Date(timeIntervalSince1970: floor(createdAt.timeIntervalSince1970))
        self.reservationID = reservationID
        self.jobID = jobID
        self.createdAt = floored
        self.expiresAt = floored.addingTimeInterval(floor(max(1, ttlSeconds)))
        self.state = .drainingStop
        self.snapshot = snapshot
        self.ownerCancelledDuringYield = false
        self.sleptDuringYield = false
        self.timedOutByTTL = false
        self.terminatedByQuit = false
        self.interruptedByRestart = false
        self.blockedReasons = []
    }

    public func toCanonicalLease(serviceId: String = "antseed", updatedAt: Date = .now) -> ServingYieldLease {
        ServingYieldLease(
            leaseId: reservationID,
            jobId: jobID,
            serviceId: serviceId,
            preYieldPostureHash: snapshot.preYieldPostureHash,
            ownerCancelledDuringYield: ownerCancelledDuringYield,
            sleptDuringYield: sleptDuringYield,
            state: state.rawValue,
            updatedAt: updatedAt
        )
    }

    public mutating func confirmStopped() { if state == .drainingStop { state = .yieldedHeld } }
    public mutating func markStopUnconfirmed() { if state == .drainingStop { state = .stopUnconfirmed } }
    public mutating func recordMacWillSleep() { sleptDuringYield = true }

    public mutating func recordOwnerManualStop() {
        ownerCancelledDuringYield = true
        state = .cancelledByOwner
        blockedReasons = [.ownerCancelledDuringYield]
    }

    public mutating func recordGracefulQuit() {
        terminatedByQuit = true
        state = .resumeBlocked
        blockedReasons = [.terminatedByQuit]
    }

    public mutating func reconcileAfterAppRestart() {
        interruptedByRestart = true
        state = .resumeBlocked
        blockedReasons = [.appRestartedRequiresOwnerReview]
    }

    @discardableResult
    public mutating func expireTTLIfNeeded(now: Date) -> Bool {
        guard state == .yieldedHeld, now >= expiresAt else { return false }
        timedOutByTTL = true
        state = .resumeBlocked
        blockedReasons = [.reservationTimedOut]
        return true
    }

    @discardableResult
    public mutating func evaluateConditionalResume(
        _ input: AntseedResumeEvaluationInput
    ) -> [AntseedResumeBlockReason] {
        var reasons: [AntseedResumeBlockReason] = []
        if terminatedByQuit { reasons.append(.terminatedByQuit) }
        if interruptedByRestart { reasons.append(.appRestartedRequiresOwnerReview) }
        if timedOutByTTL || !input.explicitRelease { reasons.append(.reservationTimedOut) }
        if !snapshot.wasRunningByOwner { reasons.append(.servingNotOwnedBeforeYield) }
        if state == .drainingStop || state == .stopUnconfirmed || !input.servingRoleCurrentlyClear {
            reasons.append(.servingProcessConflict)
        }
        if input.otherActiveReservationsCount > 0 { reasons.append(.competingReservationActive) }
        if ownerCancelledDuringYield || state == .cancelledByOwner { reasons.append(.ownerCancelledDuringYield) }
        if !input.grantStillActive { reasons.append(.grantRevokedOrExpired) }
        if let expectedDigest = snapshot.originalGrantDigest, input.currentGrantDigest != expectedDigest {
            reasons.append(.grantDigestChanged)
        }
        if input.agentPausedOrRevoked { reasons.append(.agentPausedOrRevoked) }

        switch input.posture.evaluateAntseedSubprocessAccess(hasVerifiedTorWrapper: input.hasVerifiedTorWrapper) {
        case .success: break
        case .failure(.offlineSessionEnforced), .failure(.localOnlyProfile):
            reasons.append(.postureOfflineOrLocalOnly)
        case .failure(.torRequiredNotRunning), .failure(.torUnsupportedForExternalAntseedCLI), .failure(.postureMutationForbidden):
            reasons.append(.postureTorUnsupported)
        }

        reasons.append(contentsOf: input.hostConditions.blockingReasons())
        if input.currentTargetConfigDigest != snapshot.targetConfigDigest {
            reasons.append(.servingTargetIntegrityChanged)
        }
        if let expectedID = snapshot.workerIdentityDigest, input.currentWorkerIdentityDigest != expectedID {
            reasons.append(.servingTargetIntegrityChanged)
        }

        var seen = Set<AntseedResumeBlockReason>()
        let unique = reasons.filter { seen.insert($0).inserted }
        state = unique.isEmpty ? .resumed : .resumeBlocked
        blockedReasons = unique
        return unique
    }
}

public extension WorkProposal {
    func isValidForAntseedExecution(
        currentPosture: PolicySnapshot,
        currentStateSnapshotHash: String,
        now: Date = .now
    ) -> Bool {
        now < expiresAt
            && currentPosture.policyEpoch == policyEpoch
            && currentPosture.postureHash == postureHash
            && currentStateSnapshotHash == stateSnapshotHash
    }
}

public struct AntseedBatchItem: Codable, Equatable, Sendable, Identifiable {
    public enum Status: String, Codable, Equatable, Sendable {
        case pending, completed, failed, ambiguous
    }

    public var id: Int { index }
    public let index: Int
    public let sourcePath: String
    public let promptDigest: String
    public let estimatedMaxMicroUSD: UInt64
    public var status: Status
    public var outputText: String?
    public var recipientUsed: AntseedRecipient?

    public init(
        index: Int, sourcePath: String, promptDigest: String, estimatedMaxMicroUSD: UInt64,
        status: Status = .pending, outputText: String? = nil, recipientUsed: AntseedRecipient? = nil
    ) {
        self.index = index
        self.sourcePath = sourcePath
        self.promptDigest = promptDigest
        self.estimatedMaxMicroUSD = estimatedMaxMicroUSD
        self.status = status
        self.outputText = outputText
        self.recipientUsed = recipientUsed
    }
}

/// Durable checkpoint for the Stage 5 flagship demo, using canonical `CloakControl.JobState`,
/// `PolicySnapshot`, `WorkProposal`, and `DurableJob.checkpointJSON`.
public struct AntseedBuildReserveBatchJob: Codable, Equatable, Sendable {
    public let jobID: UUID
    public let grantID: UUID
    public let callerAppID: UUID
    public let callerAppName: String
    public private(set) var state: JobState
    public private(set) var yieldLease: AntseedServingYieldLease?
    public private(set) var proposal: WorkProposal?
    public let recipients: PermittedRecipientSet
    public private(set) var items: [AntseedBatchItem]
    public private(set) var costTracker: AntseedBatchCostTracker
    public private(set) var savedOutputPath: String?
    public private(set) var savedOutputSHA256: String?
    public private(set) var failureReason: String?

    public init(
        jobID: UUID = UUID(), grantID: UUID, callerAppID: UUID, callerAppName: String,
        recipients: PermittedRecipientSet, items: [AntseedBatchItem],
        authorizedAllowanceMicroUSD: UInt64, estimatedPreFlightMicroUSD: UInt64
    ) {
        self.jobID = jobID
        self.grantID = grantID
        self.callerAppID = callerAppID
        self.callerAppName = callerAppName
        self.state = .drafted
        self.recipients = recipients
        self.items = items
        self.costTracker = AntseedBatchCostTracker(
            authorizedAllowanceMicroUSD: authorizedAllowanceMicroUSD,
            estimatedPreFlightMicroUSD: estimatedPreFlightMicroUSD
        )
    }

    public var completedItemCount: Int { items.filter { $0.status == .completed }.count }
    public var remainingItemCount: Int { items.filter { $0.status == .pending }.count }

    public mutating func beginYieldingServing(
        snapshot: AntseedPreYieldSnapshot, createdAt: Date = .now, ttlSeconds: TimeInterval = 3600
    ) {
        yieldLease = AntseedServingYieldLease(jobID: jobID, createdAt: createdAt, ttlSeconds: ttlSeconds, snapshot: snapshot)
        state = .rehearsing
    }

    public mutating func confirmServingYielded() { yieldLease?.confirmStopped() }

    public mutating func failServingStopUnconfirmed() {
        yieldLease?.markStopUnconfirmed()
        state = .stopUnconfirmed
        failureReason = "Serving worker is still alive after stop grace; Mac reservation denied."
    }

    @discardableResult
    public mutating func completePreFlight(
        posture: PolicySnapshot,
        disclosureClean: Bool,
        proposal: WorkProposal,
        needsHumanApproval: Bool,
        hasVerifiedTorWrapper: Bool = false
    ) -> Result<JobState, AntseedPostureBlock> {
        if case .failure(let block) = posture.evaluateAntseedSubprocessAccess(hasVerifiedTorWrapper: hasVerifiedTorWrapper) {
            state = .stopped
            failureReason = "Blocked by Cloak posture: \(block.rawValue)"
            return .failure(block)
        }
        guard disclosureClean else {
            state = .stopped
            failureReason = "Blocked by Privacy Shield disclosure pre-flight."
            return .success(state)
        }
        self.proposal = proposal
        state = needsHumanApproval ? .awaitingApproval : .running
        return .success(state)
    }

    @discardableResult
    public mutating func approveProposal(
        currentPosture: PolicySnapshot,
        currentStateSnapshotHash: String,
        now: Date = .now
    ) -> Bool {
        guard state == .awaitingApproval,
              var prop = proposal,
              prop.isValidForAntseedExecution(
                currentPosture: currentPosture,
                currentStateSnapshotHash: currentStateSnapshotHash,
                now: now
              ) else {
            proposal?.status = .stale
            state = .cancelled
            failureReason = "Proposal invalidated by posture drift, state drift, or expiry."
            return false
        }
        prop.status = .approved
        proposal = prop
        state = .running
        return true
    }

    public mutating func reserveAttempt(
        itemIndex: Int, attemptIndex: Int, recipient: AntseedRecipient,
        posture: PolicySnapshot, maxMicroUSD: UInt64, hasVerifiedTorWrapper: Bool = false
    ) -> Result<UUID, Error> {
        guard state == .running else {
            return .failure(AntseedFailure("Job not running", detail: "Current state: \(state.rawValue)"))
        }
        let transport: AntseedTransportMode
        switch posture.evaluateAntseedSubprocessAccess(hasVerifiedTorWrapper: hasVerifiedTorWrapper) {
        case .success(let mode): transport = mode
        case .failure(let block):
            state = .stopped
            failureReason = "Blocked by Cloak posture: \(block.rawValue)"
            return .failure(block)
        }
        guard recipients.permits(recipient) else {
            return .failure(AntseedFailure("Recipient not permitted", detail: recipient.displayName))
        }
        let key = "\(jobID.uuidString):\(itemIndex):\(attemptIndex)"
        switch costTracker.reserve(
            idempotencyKey: key, itemIndex: itemIndex, attemptIndex: attemptIndex,
            isFailover: recipients.isFailover(recipient), recipient: recipient,
            transport: transport, maxMicroUSD: maxMicroUSD
        ) {
        case .success(let reservationID): return .success(reservationID)
        case .failure(let err):
            if case .allowanceExhausted = err {
                state = .partialCompleted
                failureReason = "Task allowance exhausted before next worst-case item quote."
            }
            return .failure(err)
        }
    }

    @discardableResult
    public mutating func recordItemSuccess(
        itemIndex: Int, reservationID: UUID, recipient: AntseedRecipient,
        outputText: String, actualMicroUSD: UInt64?, feeMicroUSD: UInt64 = 0,
        costSource: AntseedCostSource, isPrimarySuccess: Bool? = nil, txHash: String? = nil
    ) -> Result<Void, AntseedCostError> {
        let inferredPrimary = isPrimarySuccess ?? {
            guard let attempt = costTracker.attempts.first(where: { $0.id == reservationID }) else { return true }
            return attempt.attemptIndex == 0 && !attempt.isFailover
        }()
        let settleResult = costTracker.settle(
            reservationID: reservationID, actualMicroUSD: actualMicroUSD, feeMicroUSD: feeMicroUSD,
            costSource: costSource, isPrimarySuccess: inferredPrimary, txHash: txHash
        )
        guard case .success = settleResult else { return settleResult }
        if let idx = items.firstIndex(where: { $0.index == itemIndex }) {
            items[idx].status = .completed
            items[idx].outputText = outputText
            items[idx].recipientUsed = recipient
        }
        return .success(())
    }

    public mutating func markRecipientExhausted(itemIndex: Int) {
        if let idx = items.firstIndex(where: { $0.index == itemIndex }), items[idx].status == .pending {
            items[idx].status = .failed
        }
        state = completedItemCount > 0 ? .partialCompleted : .failed
        failureReason = "All permitted recipients failed; human approval required before adding new recipients."
    }

    public mutating func recordOutputsSaved(path: String, sha256: String) {
        savedOutputPath = path
        savedOutputSHA256 = sha256
        if remainingItemCount == 0 && items.allSatisfy({ $0.status == .completed }) {
            state = .completed
        } else if completedItemCount > 0 {
            state = .partialCompleted
        }
    }

    public mutating func handleMacWillSleep() {
        let openIndices = Set(costTracker.attempts.filter { $0.outcome == .reserved }.map(\.itemIndex))
        costTracker.markAllOpenAmbiguous(reason: "Interrupted by macOS sleep; outcome unknown.")
        for idx in items.indices where openIndices.contains(items[idx].index) && items[idx].status == .pending {
            items[idx].status = .ambiguous
        }
        yieldLease?.recordMacWillSleep()
        if state == .running { state = .suspendedOnSleep }
    }

    @discardableResult
    public mutating func handleMacDidWake(
        posture: PolicySnapshot, grantStillActive: Bool,
        clockRollbackDetected: Bool = false, hasVerifiedTorWrapper: Bool = false
    ) -> JobState {
        guard state == .suspendedOnSleep else { return state }
        state = .reconciling
        if clockRollbackDetected {
            state = .stopped
            failureReason = "SpendLedger clock rollback detected on wake."
            return state
        }
        guard grantStillActive else {
            state = .stopped
            failureReason = "Grant expired or revoked during sleep."
            return state
        }
        if case .failure(let block) = posture.evaluateAntseedSubprocessAccess(hasVerifiedTorWrapper: hasVerifiedTorWrapper) {
            state = .stopped
            failureReason = "Posture changed during sleep: \(block.rawValue)"
            return state
        }
        state = remainingItemCount > 0 ? .running : (completedItemCount > 0 ? .partialCompleted : .completed)
        return state
    }

    public mutating func handleGracefulQuit() {
        let openIndices = Set(costTracker.attempts.filter { $0.outcome == .reserved }.map(\.itemIndex))
        costTracker.markAllOpenAmbiguous(reason: "Interrupted by Cloak quit; outcome unknown.")
        for idx in items.indices where openIndices.contains(items[idx].index) && items[idx].status == .pending {
            items[idx].status = .ambiguous
        }
        yieldLease?.recordGracefulQuit()
        if state == .running || state == .suspendedOnSleep {
            state = completedItemCount > 0 ? .partialCompleted : .stopped
        }
    }

    public mutating func reconcileAfterAppRestart() {
        costTracker.markAllOpenAmbiguous(reason: "Interrupted by unexpected Cloak restart; outcome unknown.")
        let ambiguousIndices = Set(costTracker.attempts.filter { $0.outcome == .ambiguous }.map(\.itemIndex))
        for idx in items.indices where items[idx].status == .pending && ambiguousIndices.contains(items[idx].index) {
            items[idx].status = .ambiguous
        }
        yieldLease?.reconcileAfterAppRestart()
        if [.running, .rehearsing, .suspendedOnSleep, .stopRequested].contains(state) {
            state = .reconciling
        }
        failureReason = "Cloak reopened. Review partial outputs and resume serving manually if desired."
    }

    public mutating func recordOwnerManualServingStop() { yieldLease?.recordOwnerManualStop() }

    @discardableResult
    public mutating func expireReservationTTLIfNeeded(now: Date) -> Bool {
        yieldLease?.expireTTLIfNeeded(now: now) ?? false
    }

    @discardableResult
    public mutating func releaseBuildReservation(
        input: AntseedResumeEvaluationInput
    ) -> (shouldResumeServing: Bool, blockedReasons: [AntseedResumeBlockReason]) {
        guard var lease = yieldLease else { return (false, []) }
        let reasons = lease.evaluateConditionalResume(input)
        yieldLease = lease
        return (reasons.isEmpty, reasons)
    }

    public func allowanceStatus(nextQuoteMicroUSD: UInt64) -> TaskAllowanceStatusDTO {
        costTracker.allowanceStatus(
            grantID: grantID, jobID: jobID, nextQuoteMicroUSD: nextQuoteMicroUSD,
            itemsCompleted: completedItemCount, itemsRemaining: remainingItemCount
        )
    }

    public func encodeCheckpointJSON() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        encoder.dateEncodingStrategy = .iso8601
        return try encoder.encode(self)
    }

    public static func decodeCheckpointJSON(_ data: Data) throws -> Self {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try decoder.decode(Self.self, from: data)
    }

    /// Projects this batch job into a canonical `CloakControl.DurableJob` for Rust `agent_home` persistence.
    public func toDurableJob(projectId: UUID? = nil) throws -> DurableJob {
        var durable = DurableJob(
            jobId: jobID,
            principalId: callerAppID,
            projectId: projectId,
            opId: "antseed.reserve_and_prepare_batch",
            state: state,
            checkpointJSON: try encodeCheckpointJSON()
        )
        durable.proposalId = proposal?.proposalId
        durable.grantId = grantID
        durable.deviceReservationId = yieldLease?.reservationID
        return durable
    }

    public static func fromDurableJob(_ durable: DurableJob) throws -> Self {
        guard let data = durable.checkpointJSON else {
            throw AntseedFailure("Missing checkpointJSON", detail: durable.jobId.uuidString)
        }
        return try decodeCheckpointJSON(data)
    }
}
