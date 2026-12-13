import Foundation

/// Lifecycle states of the serving yield lease (coupled to a build `DeviceReservation`).
public enum AntseedServingYieldState: String, Codable, Equatable, Sendable {
    case inactive
    case drainingStop = "draining_stop"
    case yieldedHeld = "yielded_held"
    case stopUnconfirmed = "stop_unconfirmed"
    case cancelledByOwner = "cancelled_by_owner"
    case resumeEvaluating = "resume_evaluating"
    case resumed
    case resumeBlocked = "resume_blocked"
}

/// Which Cloak-owned Antseed serving role was yielded for a build reservation.
public enum AntseedServingTargetKind: String, Codable, Equatable, Sendable {
    case colony
    case seller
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
    case appRestartedRequiresOwnerReview = "app_restarted_requires_owner_review"
    case terminatedByQuit = "terminated_by_quit"
}

/// Fresh host QoS & mutual-exclusion snapshot evaluated before resuming serving.
public struct AntseedHostConditions: Codable, Equatable, Sendable {
    public let onBattery: Bool
    public let pauseOnBattery: Bool
    public let lowPowerMode: Bool
    public let thermalSeriousOrCritical: Bool
    public let pauseOnHighThermal: Bool
    public let inQuietHours: Bool
    public let ramHeadroomSufficient: Bool
    public let darkbloomServingActive: Bool
    public let localInferenceOrTrainingActive: Bool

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

/// Immutable snapshot captured when an approved serving job is yielded for a build.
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

/// Non-cached live inputs supplied when evaluating all 6 mandatory Safe Conditional Resume Predicates.
public struct AntseedResumeEvaluationInput: Sendable {
    public let explicitRelease: Bool
    public let otherActiveReservationsCount: Int
    public let grantStillActive: Bool
    public let currentGrantDigest: String?
    public let agentPausedOrRevoked: Bool
    public let posture: AntseedPostureSnapshot
    public let hostConditions: AntseedHostConditions
    public let currentTargetConfigDigest: String
    public let currentWorkerIdentityDigest: String?
    public let servingRoleCurrentlyClear: Bool
    public let hasVerifiedTorWrapper: Bool

    public init(
        explicitRelease: Bool = true, otherActiveReservationsCount: Int = 0,
        grantStillActive: Bool = true, currentGrantDigest: String? = nil,
        agentPausedOrRevoked: Bool = false, posture: AntseedPostureSnapshot,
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
/// and 6-predicate conditional resume.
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
        reservationID: UUID = UUID(),
        jobID: UUID,
        createdAt: Date = .now,
        ttlSeconds: TimeInterval = 3600,
        snapshot: AntseedPreYieldSnapshot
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

    public mutating func confirmStopped() {
        if state == .drainingStop { state = .yieldedHeld }
    }

    public mutating func markStopUnconfirmed() {
        if state == .drainingStop { state = .stopUnconfirmed }
    }

    public mutating func recordOwnerManualStop() {
        ownerCancelledDuringYield = true
        state = .cancelledByOwner
        blockedReasons = [.ownerCancelledDuringYield]
    }

    public mutating func recordMacWillSleep() { sleptDuringYield = true }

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

    /// Clears a stale lock when TTL elapses without explicit release -> `.resumeBlocked(.reservationTimedOut)`.
    @discardableResult
    public mutating func expireTTLIfNeeded(now: Date) -> Bool {
        guard state == .yieldedHeld, now >= expiresAt else { return false }
        timedOutByTTL = true
        state = .resumeBlocked
        blockedReasons = [.reservationTimedOut]
        return true
    }

    /// Evaluates all 6 mandatory Safe Conditional Resume Predicates on live inputs.
    @discardableResult
    public mutating func evaluateConditionalResume(
        _ input: AntseedResumeEvaluationInput
    ) -> [AntseedResumeBlockReason] {
        var reasons: [AntseedResumeBlockReason] = []
        if terminatedByQuit { reasons.append(.terminatedByQuit) }
        if interruptedByRestart { reasons.append(.appRestartedRequiresOwnerReview) }
        if timedOutByTTL || !input.explicitRelease { reasons.append(.reservationTimedOut) }
        if state == .stopUnconfirmed || !input.servingRoleCurrentlyClear { reasons.append(.servingProcessConflict) }
        if input.otherActiveReservationsCount > 0 { reasons.append(.competingReservationActive) }
        if ownerCancelledDuringYield || state == .cancelledByOwner { reasons.append(.ownerCancelledDuringYield) }
        if !input.grantStillActive { reasons.append(.grantRevokedOrExpired) }
        if let expectedDigest = snapshot.originalGrantDigest, input.currentGrantDigest != expectedDigest {
            reasons.append(.grantDigestChanged)
        }
        if input.agentPausedOrRevoked { reasons.append(.agentPausedOrRevoked) }

        switch input.posture.evaluateExternalSubprocessAccess(hasVerifiedTorWrapper: input.hasVerifiedTorWrapper) {
        case .success:
            break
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

/// Canonical durable job states matching `CloakControl.JobState` (Stages 1–4 contract).
public enum AntseedJobState: String, Codable, Equatable, Sendable {
    case drafted, rehearsing
    case awaitingApproval = "awaiting_approval"
    case queued, running
    case stopRequested = "stop_requested"
    case stopped
    case stopUnconfirmed = "stop_unconfirmed"
    case suspendedOnSleep = "suspended_on_sleep"
    case reconciling, completed
    case partialCompleted = "partial_completed"
    case failed, cancelled
}

/// Single prompt item in a bounded Antseed inference batch.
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

/// Immutable pre-flight rehearsal artifact (maps 1:1 to `CloakControl.WorkProposal`).
public struct AntseedProposalSnapshot: Codable, Equatable, Sendable {
    public let proposalID: UUID
    public let proposalHash: String
    public let stateSnapshotHash: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let permittedSources: [String]
    public let recipients: PermittedRecipientSet
    public let estimatedPreFlightMicroUSD: UInt64
    public let authorizedAllowanceMicroUSD: UInt64
    public let outputDestination: String
    public let confidentialityDisclosure: String
    public let expiresAt: Date

    public init(
        proposalID: UUID = UUID(), proposalHash: String, stateSnapshotHash: String,
        posture: AntseedPostureSnapshot, permittedSources: [String], recipients: PermittedRecipientSet,
        estimatedPreFlightMicroUSD: UInt64, authorizedAllowanceMicroUSD: UInt64,
        outputDestination: String, expiresAt: Date
    ) {
        self.proposalID = proposalID
        self.proposalHash = proposalHash
        self.stateSnapshotHash = stateSnapshotHash
        self.policyEpoch = posture.policyEpoch
        self.postureHash = posture.postureHash
        self.permittedSources = permittedSources
        self.recipients = recipients
        self.estimatedPreFlightMicroUSD = estimatedPreFlightMicroUSD
        self.authorizedAllowanceMicroUSD = authorizedAllowanceMicroUSD
        self.outputDestination = outputDestination
        self.confidentialityDisclosure =
            "Encrypted in transit; serving worker decrypts plaintext prompt. Colony pools observe routing and usage accounting metadata."
        self.expiresAt = Date(timeIntervalSince1970: floor(expiresAt.timeIntervalSince1970))
    }

    public func isValidForExecution(
        currentPosture: AntseedPostureSnapshot,
        currentStateSnapshotHash: String,
        now: Date = .now
    ) -> Bool {
        now < expiresAt
            && currentPosture.policyEpoch == policyEpoch
            && currentPosture.postureHash == postureHash
            && currentStateSnapshotHash == stateSnapshotHash
    }
}

/// Durable parent checkpoint for the Stage 5 flagship demo.
/// Serializes cleanly into `DurableJob.checkpointJSON`.
public struct AntseedBuildReserveBatchJob: Codable, Equatable, Sendable {
    public let jobID: UUID
    public let grantID: UUID
    public let callerAppID: UUID
    public let callerAppName: String
    public private(set) var state: AntseedJobState
    public private(set) var yieldLease: AntseedServingYieldLease?
    public private(set) var proposal: AntseedProposalSnapshot?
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
        snapshot: AntseedPreYieldSnapshot,
        createdAt: Date = .now,
        ttlSeconds: TimeInterval = 3600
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
        posture: AntseedPostureSnapshot,
        disclosureClean: Bool,
        proposal: AntseedProposalSnapshot,
        needsHumanApproval: Bool,
        hasVerifiedTorWrapper: Bool = false
    ) -> Result<AntseedJobState, AntseedPostureBlock> {
        if case .failure(let block) = posture.evaluateExternalSubprocessAccess(hasVerifiedTorWrapper: hasVerifiedTorWrapper) {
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
        currentPosture: AntseedPostureSnapshot,
        currentStateSnapshotHash: String,
        now: Date = .now
    ) -> Bool {
        guard state == .awaitingApproval,
              let proposal,
              proposal.isValidForExecution(currentPosture: currentPosture, currentStateSnapshotHash: currentStateSnapshotHash, now: now) else {
            state = .cancelled
            failureReason = "Proposal invalidated by posture drift, state drift, or expiry."
            return false
        }
        state = .running
        return true
    }

    public func nextPermittedRecipient(
        excluding attemptedKeys: Set<String>,
        washFlaggedAddresses: Set<String> = [],
        liveSellerAddressByPeerID: [String: String]? = nil
    ) -> AntseedRecipient? {
        recipients.nextPermittedCandidate(
            excluding: attemptedKeys,
            washFlaggedAddresses: washFlaggedAddresses,
            liveSellerAddressByPeerID: liveSellerAddressByPeerID
        )
    }

    public mutating func reserveAttempt(
        itemIndex: Int,
        attemptIndex: Int,
        recipient: AntseedRecipient,
        posture: AntseedPostureSnapshot,
        maxMicroUSD: UInt64,
        hasVerifiedTorWrapper: Bool = false
    ) -> Result<UUID, Error> {
        guard state == .running else {
            return .failure(AntseedFailure("Job not running", detail: "Current state: \(state.rawValue)"))
        }
        let transport: AntseedTransportMode
        switch posture.evaluateExternalSubprocessAccess(hasVerifiedTorWrapper: hasVerifiedTorWrapper) {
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

    public mutating func recordItemSuccess(
        itemIndex: Int,
        reservationID: UUID,
        recipient: AntseedRecipient,
        outputText: String,
        actualMicroUSD: UInt64?,
        feeMicroUSD: UInt64 = 0,
        costSource: AntseedCostSource,
        txHash: String? = nil
    ) {
        _ = costTracker.settle(
            reservationID: reservationID, actualMicroUSD: actualMicroUSD, feeMicroUSD: feeMicroUSD,
            costSource: costSource, isPrimarySuccess: true, txHash: txHash
        )
        if let idx = items.firstIndex(where: { $0.index == itemIndex }) {
            items[idx].status = .completed
            items[idx].outputText = outputText
            items[idx].recipientUsed = recipient
        }
    }

    public mutating func recordItemRetryCharge(
        reservationID: UUID,
        actualMicroUSD: UInt64?,
        feeMicroUSD: UInt64 = 0,
        costSource: AntseedCostSource,
        note: String
    ) {
        _ = costTracker.settle(
            reservationID: reservationID, actualMicroUSD: actualMicroUSD, feeMicroUSD: feeMicroUSD,
            costSource: costSource, isPrimarySuccess: false, note: note
        )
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
        posture: AntseedPostureSnapshot,
        grantStillActive: Bool,
        clockRollbackDetected: Bool = false,
        hasVerifiedTorWrapper: Bool = false
    ) -> AntseedJobState {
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
        if case .failure(let block) = posture.evaluateExternalSubprocessAccess(hasVerifiedTorWrapper: hasVerifiedTorWrapper) {
            state = .stopped
            failureReason = "Posture changed during sleep: \(block.rawValue)"
            return state
        }
        state = remainingItemCount > 0 ? .running : (completedItemCount > 0 ? .partialCompleted : .completed)
        return state
    }

    public mutating func handleGracefulQuit() {
        costTracker.markAllOpenAmbiguous(reason: "Interrupted by Cloak quit; outcome unknown.")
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

    public static func decodeCheckpointJSON(_ data: Data) throws -> AntseedBuildReserveBatchJob {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try decoder.decode(AntseedBuildReserveBatchJob.self, from: data)
    }
}
