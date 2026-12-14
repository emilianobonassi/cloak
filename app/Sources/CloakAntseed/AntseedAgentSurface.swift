import CloakControl
import CryptoKit
import Foundation

/// Machine-readable reason why Cloak's human-only `PolicySnapshot` blocked an Antseed operation.
public enum AntseedPostureBlock: String, Error, Codable, Equatable, Hashable, Sendable {
    case offlineSessionEnforced = "offline_session_enforced"
    case localOnlyProfile = "local_only_profile"
    case torRequiredNotRunning = "tor_required_not_running"
    case torUnsupportedForExternalAntseedCLI = "tor_unsupported_for_external_antseed_cli"
    case postureMutationForbidden = "modify_security_posture_forbidden"
}

/// Actual wire transport observed or authorized for an Antseed request.
public enum AntseedTransportMode: String, Codable, Equatable, Hashable, Sendable {
    case noneLocal = "none_local"
    case torSocks5 = "tor_socks5"
    case directPooledHTTPS = "direct_pooled_https"
    case directClearnetExternalCLI = "direct_clearnet_external_cli"
    case verifiedTorWrappedSubprocess = "verified_tor_wrapped_subprocess"
}

public extension PolicySnapshot {
    /// True when Antseed work network traffic must route through Tor (`anonCloud` or `requireTorForWork`).
    var antseedRequiresTor: Bool {
        securityProfile == "anonCloud" || dimensions.requireTorForWork
    }

    /// Evaluates whether Cloak may perform an Antscan marketplace HTTPS lookup under live `PolicySnapshot`.
    func evaluateAntseedAntscanAccess(requireTorOverride: Bool = false) -> Result<AntseedTransportMode, AntseedPostureBlock> {
        if offlineSessionEnforced { return .failure(.offlineSessionEnforced) }
        if securityProfile == "localOnly" { return .failure(.localOnlyProfile) }
        guard securityProfile == "anonCloud" || securityProfile == "privateCloud" else {
            return .failure(.localOnlyProfile)
        }
        if antseedRequiresTor || requireTorOverride {
            return torRunning ? .success(.torSocks5) : .failure(.torRequiredNotRunning)
        }
        return .success(.directPooledHTTPS)
    }

    /// Evaluates whether external Node.js `@antseed/cli` or `@antseed/provider-colony-pool`
    /// subprocesses may perform P2P or `wss://` traffic. Fails closed under `localOnly`,
    /// `offlineSessionEnforced`, `anonCloud`, `requireTorForWork == true`, or `grant.requireTor == true`.
    func evaluateAntseedSubprocessAccess(
        hasVerifiedTorWrapper: Bool = false,
        requireTorOverride: Bool = false
    ) -> Result<AntseedTransportMode, AntseedPostureBlock> {
        if offlineSessionEnforced { return .failure(.offlineSessionEnforced) }
        if securityProfile == "localOnly" { return .failure(.localOnlyProfile) }
        guard securityProfile == "anonCloud" || securityProfile == "privateCloud" else {
            return .failure(.localOnlyProfile)
        }
        if antseedRequiresTor || requireTorOverride {
            guard hasVerifiedTorWrapper else { return .failure(.torUnsupportedForExternalAntseedCLI) }
            return torRunning ? .success(.verifiedTorWrappedSubprocess) : .failure(.torRequiredNotRunning)
        }
        return .success(.directClearnetExternalCLI)
    }
}

/// Plane A — Non-financial operational health (`remoteSafe: true`).
/// Structurally omits owner wallet addresses, balances, deposits, stakes, earnings,
/// owner-backed allowance checks, and owner ETH gas status (`CapabilityScope.readFinancialInfo` hard block).
public struct AntseedOperationalHealthDTO: Codable, Equatable, Sendable {
    public let toolInstalled: Bool
    public let toolVersion: String?
    public let colonyWorkerInstalled: Bool
    public let buyerState: String
    public let sellerState: String
    public let colonyPhase: String
    public let peerCount: Int?
    public let availableModelIDs: [String]
    public let servingYieldState: AntseedServingYieldState
    public let activeDeviceReservation: Bool

    @MainActor
    public static func project(
        mode: AntseedMode?,
        yieldState: AntseedServingYieldState = .inactive,
        activeDeviceReservation: Bool = false
    ) -> Self {
        guard let mode else {
            return Self(
                toolInstalled: false, toolVersion: nil, colonyWorkerInstalled: false,
                buyerState: "uninitialized", sellerState: "uninitialized", colonyPhase: "idle",
                peerCount: nil, availableModelIDs: [],
                servingYieldState: yieldState, activeDeviceReservation: activeDeviceReservation
            )
        }
        let version: String? = if case .ready(let tool) = mode.setup { tool.version } else { nil }
        return Self(
            toolInstalled: version != nil,
            toolVersion: version,
            colonyWorkerInstalled: mode.colony.installed,
            buyerState: runLabel(mode.buyer),
            sellerState: runLabel(mode.seller),
            colonyPhase: colonyLabel(mode.colony.phase),
            peerCount: mode.buyerStatus?.peerCount,
            availableModelIDs: mode.models.map(\.id),
            servingYieldState: yieldState,
            activeDeviceReservation: activeDeviceReservation
        )
    }

    private static func runLabel(_ run: AntseedMode.Run) -> String {
        switch run {
        case .off: "off"
        case .starting: "starting"
        case .on: "on"
        case .stopping: "stopping"
        case .outside: "outside"
        case .failed: "failed"
        }
    }

    private static func colonyLabel(_ phase: ColonyWorker.Phase) -> String {
        switch phase {
        case .idle: "idle"
        case .starting: "starting"
        case .connecting: "connecting"
        case .waiting: "waiting"
        case .sharing: "sharing"
        case .retrying: "retrying"
        case .stopping: "stopping"
        case .stopUnconfirmed: "stop_unconfirmed"
        case .stopped: "stopped"
        case .failed: "failed"
        }
    }
}

/// Plane B — Caller-scoped task allowance status derived strictly from the delegated `AgentGrant`.
/// Invariant to owner wallet balances and gas status.
public struct TaskAllowanceStatusDTO: Codable, Equatable, Sendable {
    public enum AllowanceCheck: String, Codable, Equatable, Sendable {
        case sufficient, insufficient
    }

    public let grantID: UUID
    public let jobID: UUID
    public let authorizedAllowanceMicroUSD: UInt64
    public let reservedMicroUSD: UInt64
    public let observedSpentMicroUSD: UInt64
    public let ambiguousHeldMicroUSD: UInt64
    public let remainingAllowanceMicroUSD: UInt64
    public let allowanceCheck: AllowanceCheck
    public let itemsCompleted: Int
    public let itemsRemaining: Int

    public init(
        grantID: UUID, jobID: UUID, authorizedAllowanceMicroUSD: UInt64,
        reservedMicroUSD: UInt64, observedSpentMicroUSD: UInt64,
        ambiguousHeldMicroUSD: UInt64, nextQuoteMicroUSD: UInt64,
        itemsCompleted: Int, itemsRemaining: Int
    ) {
        self.grantID = grantID
        self.jobID = jobID
        self.authorizedAllowanceMicroUSD = authorizedAllowanceMicroUSD
        self.reservedMicroUSD = reservedMicroUSD
        self.observedSpentMicroUSD = observedSpentMicroUSD
        self.ambiguousHeldMicroUSD = ambiguousHeldMicroUSD
        let (s1, ov1) = observedSpentMicroUSD.addingReportingOverflow(reservedMicroUSD)
        let (s2, ov2) = (ov1 ? UInt64.max : s1).addingReportingOverflow(ambiguousHeldMicroUSD)
        let totalHeld = ov2 ? UInt64.max : s2
        let remaining = authorizedAllowanceMicroUSD > totalHeld ? (authorizedAllowanceMicroUSD - totalHeld) : 0
        self.remainingAllowanceMicroUSD = remaining
        self.allowanceCheck = remaining >= nextQuoteMicroUSD ? .sufficient : .insufficient
        self.itemsCompleted = max(0, itemsCompleted)
        self.itemsRemaining = max(0, itemsRemaining)
    }
}

/// Explicit recipient & prompt-confidentiality disclosure for an Antseed peer or Colony pool.
public struct AntseedRecipient: Codable, Equatable, Hashable, Sendable {
    public enum Kind: String, Codable, Equatable, Hashable, Sendable {
        case directPeer = "direct_peer", colonyPool = "colony_pool"
    }

    public enum ConfidentialityClass: String, Codable, Equatable, Hashable, Sendable {
        case plaintextWorker = "plaintext_worker", verifiedTEE = "verified_tee"
    }

    public let kind: Kind
    public let service: String
    public let peerID: String?
    public let sellerAddress: String?
    public let poolURL: String?
    public let displayName: String
    public let region: String?
    public let confidentiality: ConfidentialityClass
    public let metadataObservers: [String]

    public init(
        kind: Kind, service: String, peerID: String? = nil, sellerAddress: String? = nil,
        poolURL: String? = nil, displayName: String, region: String? = nil,
        confidentiality: ConfidentialityClass = .plaintextWorker, metadataObservers: [String]
    ) {
        self.kind = kind
        self.service = service.trimmingCharacters(in: .whitespacesAndNewlines)
        self.peerID = peerID?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.sellerAddress = sellerAddress?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.poolURL = poolURL.map(ColonyPlan.normalizedPoolURL)
        self.displayName = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        self.region = region
        self.confidentiality = confidentiality
        self.metadataObservers = metadataObservers
    }

    public var canonicalKey: String {
        switch kind {
        case .directPeer: "peer:\(peerID ?? ""):\(sellerAddress ?? ""):\(service)"
        case .colonyPool: "pool:\(poolURL ?? ""):\(service)"
        }
    }

    public static func fromOffering(_ offering: AntseedMarket.Offering) -> Self {
        let trimmed = offering.sellerName.trimmingCharacters(in: .whitespacesAndNewlines)
        let shown = trimmed.isEmpty ? offering.sellerAddress : trimmed
        return Self(
            kind: .directPeer, service: offering.service, peerID: offering.peerId,
            sellerAddress: offering.sellerAddress, displayName: shown, region: offering.region,
            confidentiality: .plaintextWorker,
            metadataObservers: [
                "Serving worker (\(shown)) decrypts and reads plaintext prompt",
                "Antseed P2P discovery & Base L2 settlement channel observers",
            ]
        )
    }

    public static func fromColonyPool(poolURL: String, service: String, displayName: String) -> Self {
        let normalized = ColonyPlan.normalizedPoolURL(poolURL)
        return Self(
            kind: .colonyPool, service: service, poolURL: normalized, displayName: displayName,
            confidentiality: .plaintextWorker,
            metadataObservers: [
                "Colony pool operator (\(normalized)) observes routing, timing, and usage accounting metadata",
                "Assigned Colony worker decrypts and reads plaintext prompt",
            ]
        )
    }
}

/// Human-approved recipient boundary. Failover is strictly restricted to `permittedFailover`.
public struct PermittedRecipientSet: Codable, Equatable, Sendable {
    public let primary: [AntseedRecipient]
    public let permittedFailover: [AntseedRecipient]
    public let allowPoolWorkerRotation: Bool
    public let requireNoWashFlag: Bool

    public init(
        primary: [AntseedRecipient],
        permittedFailover: [AntseedRecipient] = [],
        allowPoolWorkerRotation: Bool = false,
        requireNoWashFlag: Bool = true
    ) {
        self.primary = primary
        self.permittedFailover = permittedFailover
        self.allowPoolWorkerRotation = allowPoolWorkerRotation
        self.requireNoWashFlag = requireNoWashFlag
    }

    public var orderedCandidates: [AntseedRecipient] {
        var seen = Set<String>()
        return (primary + permittedFailover).filter { seen.insert($0.canonicalKey).inserted }
    }

    public func isFailover(_ recipient: AntseedRecipient) -> Bool {
        let primaryKeys = Set(primary.map(\.canonicalKey))
        let failoverKeys = Set(permittedFailover.map(\.canonicalKey))
        return !primaryKeys.contains(recipient.canonicalKey) && failoverKeys.contains(recipient.canonicalKey)
    }

    public func permits(_ recipient: AntseedRecipient) -> Bool {
        if recipient.kind == .colonyPool && !allowPoolWorkerRotation { return false }
        return orderedCandidates.contains { $0.canonicalKey == recipient.canonicalKey }
    }

    public func nextPermittedCandidate(
        excluding attemptedKeys: Set<String>,
        washFlaggedAddresses: Set<String> = [],
        liveSellerAddressByPeerID: [String: String]? = nil
    ) -> AntseedRecipient? {
        let normalizedWash = Set(washFlaggedAddresses.map { $0.lowercased() })
        for candidate in orderedCandidates where !attemptedKeys.contains(candidate.canonicalKey) {
            if candidate.kind == .colonyPool {
                if allowPoolWorkerRotation { return candidate }
                continue
            }
            guard let pinnedAddr = candidate.sellerAddress, !pinnedAddr.isEmpty else { continue }
            if requireNoWashFlag && normalizedWash.contains(pinnedAddr) { continue }
            if let liveMap = liveSellerAddressByPeerID,
               let peerID = candidate.peerID,
               let observedAddr = liveMap[peerID]?.lowercased(),
               observedAddr != pinnedAddr {
                continue
            }
            return candidate
        }
        return nil
    }
}

/// Canonical `CloakCapabilityProvider` descriptor registry for Antseed (zero shadow DTOs).
public struct AntseedCapabilityProvider: CloakCapabilityProvider {
    public let domain = "antseed"

    public static let forbiddenPostureOpPrefixes = [
        "set_security_profile",
        "toggle_offline",
        "toggle_tor",
        "set_spend_policy",
        "modify_security_posture",
    ]

    public static func isForbiddenPostureMutation(_ opID: String) -> Bool {
        let lower = opID.lowercased()
        return forbiddenPostureOpPrefixes.contains { lower.contains($0) }
    }

    public static let staticDescriptors: [OperationDescriptor] = [
        OperationDescriptor(
            opId: "antseed.health", domain: "antseed", title: "Antseed Operational Health",
            requiredScopes: [.readProjects], networkRequirement: .none,
            reversibility: .readOnly, riskTier: .tier0Read, remoteSafe: true
        ),
        OperationDescriptor(
            opId: "antseed.market_search", domain: "antseed", title: "Antscan Market Search",
            requiredScopes: [.readProjects], networkRequirement: .torRequired,
            reversibility: .readOnly, riskTier: .tier0Read, remoteSafe: true
        ),
        OperationDescriptor(
            opId: "antseed.job_status", domain: "antseed", title: "Antseed Batch Job Status",
            requiredScopes: [.readProjects], networkRequirement: .none,
            reversibility: .readOnly, riskTier: .tier0Read, remoteSafe: true
        ),
        OperationDescriptor(
            opId: "antseed.reserve_and_prepare_batch", domain: "antseed", title: "Reserve Mac & Prepare Antseed Batch",
            requiredScopes: [.operateWorkService, .reserveDevice], networkRequirement: .externalAllowed,
            reversibility: .compensatable, riskTier: .tier2ExternalOrSpend,
            disclosureScanRequired: true, remoteSafe: false, ownerAuthRequired: false
        ),
        OperationDescriptor(
            opId: "antseed.release_reservation", domain: "antseed", title: "Release Antseed Build Reservation",
            requiredScopes: [.reserveDevice], networkRequirement: .none,
            reversibility: .locallyReversible, riskTier: .tier1LocalWrite, remoteSafe: false
        ),
        OperationDescriptor(
            opId: "antseed.propose_action", domain: "antseed", title: "Propose Antseed Action",
            requiredScopes: [.operateWorkService], networkRequirement: .externalAllowed,
            reversibility: .irreversible, riskTier: .tier3CustodyOrIrreversible,
            remoteSafe: true, ownerAuthRequired: true
        ),
    ]

    public init() {}

    /// Live state-snapshot hash bound to `WorkProposal` so Project Context Pack drift invalidates execution.
    public static func liveStateSnapshotHash(for context: CapabilityContext) -> String {
        context.projectPack?.packSha256 ?? "antseed-state"
    }

    /// Deterministic SHA-256 proposal hash binding principal, project, policy epoch/posture, live state, opId, and exact arguments.
    public static func computeProposalHash(opId: String, argumentsJSON: Data, context: CapabilityContext) -> String {
        let projectTag = context.projectPack?.projectId.uuidString ?? "none"
        let stateHash = liveStateSnapshotHash(for: context)
        let argsDigest = SHA256.hash(data: argumentsJSON).map { String(format: "%02x", $0) }.joined()
        let canonical = [
            "v1",
            context.principal.principalId.uuidString,
            projectTag,
            String(context.policy.policyEpoch),
            context.policy.postureHash,
            stateHash,
            opId,
            argsDigest,
        ].joined(separator: "\u{1F}")
        let digest = SHA256.hash(data: Data(canonical.utf8)).map { String(format: "%02x", $0) }.joined()
        return "sha256:\(digest)"
    }

    /// Full lattice authority check mirroring Rust `agent_home::evaluate_authority_inner`.
    private func validateDispatch(opId: String, context: CapabilityContext, now: Date = .now) throws -> OperationDescriptor {
        guard !Self.isForbiddenPostureMutation(opId) else { throw AntseedPostureBlock.postureMutationForbidden }
        guard let desc = Self.staticDescriptors.first(where: { $0.opId == opId }) else {
            throw AntseedFailure("Unknown Antseed operation", detail: opId)
        }
        let isLocalTeardown = desc.networkRequirement == .none && opId == "antseed.release_reservation"
        if context.policy.appsPaused && context.principal.kind != .owner && !isLocalTeardown {
            throw AntseedFailure("Connected apps are paused by owner", detail: opId)
        }
        if context.principal.kind == .remoteMcpLease {
            guard context.policy.allowsRemoteBridge else {
                throw AntseedFailure("Remote MCP Bridge blocked by current security posture", detail: opId)
            }
            guard desc.remoteSafe else {
                throw AntseedFailure("Operation not permitted over Remote MCP", detail: opId)
            }
        }
        var requireTorOverride = false
        if context.principal.kind != .owner {
            guard let grant = context.grant else {
                throw AntseedFailure("Explicit AgentGrant required", detail: opId)
            }
            guard grant.principalId == context.principal.principalId else {
                throw AntseedFailure("Grant principal mismatch", detail: opId)
            }
            guard grant.revokedAt == nil, grant.expiresAt.map({ now < $0 }) ?? true else {
                throw AntseedFailure("Grant revoked or expired", detail: opId)
            }
            guard grant.remainingUses.map({ $0 > 0 }) ?? true else {
                throw AntseedFailure("Grant remaining uses exhausted", detail: opId)
            }
            guard grant.usedSteps < grant.maxSteps else {
                throw AntseedFailure("Grant step ceiling reached", detail: opId)
            }
            guard grant.allowedOperations.isEmpty || grant.allowedOperations.contains(opId) else {
                throw AntseedFailure("Operation outside grant allowlist", detail: opId)
            }
            if let boundProject = grant.projectId {
                guard context.projectPack?.projectId == boundProject else {
                    throw AntseedFailure("Grant project mismatch", detail: opId)
                }
            }
            let missing = desc.requiredScopes.filter { $0.isHardBlocked || !grant.scopes.contains($0) }
            guard missing.isEmpty else {
                throw AntseedFailure("Missing required scope", detail: missing.map(\.rawValue).joined(separator: ", "))
            }
            requireTorOverride = grant.requireTor
        }
        switch desc.networkRequirement {
        case .none, .loopbackOnly:
            break
        case .torRequired:
            if case .failure(let block) = context.policy.evaluateAntseedAntscanAccess(requireTorOverride: requireTorOverride) {
                throw block
            }
        case .externalAllowed:
            if case .failure(let block) = context.policy.evaluateAntseedSubprocessAccess(requireTorOverride: requireTorOverride) {
                throw block
            }
        }
        return desc
    }

    public func rehearse(opId: String, argumentsJSON: Data, context: CapabilityContext) async throws -> WorkProposal {
        let desc = try validateDispatch(opId: opId, context: context)
        let stateHash = Self.liveStateSnapshotHash(for: context)
        let proposalHash = Self.computeProposalHash(opId: opId, argumentsJSON: argumentsJSON, context: context)
        return WorkProposal(
            principalId: context.principal.principalId,
            projectId: context.projectPack?.projectId,
            opId: opId,
            policyEpoch: context.policy.policyEpoch,
            postureHash: context.policy.postureHash,
            stateSnapshotHash: stateHash,
            proposalHash: proposalHash,
            plainEnglishSummary: "Rehearsed \(desc.title) (plaintext serving worker; no silent failover).",
            exactEffect: "Execute bounded Antseed operation \(opId) strictly under approved recipient & spend limits.",
            reversibility: desc.reversibility,
            destinationLabel: desc.networkRequirement == .none ? "Local Cloak state only" : "Antseed permitted recipient set",
            costCeilingMicroUsd: context.grant?.budgetMicroUsd ?? 0,
            expiresAt: Date().addingTimeInterval(600)
        )
    }

    public func execute(job: DurableJob, proposal: WorkProposal?, argumentsJSON: Data, context: CapabilityContext) async throws -> CapabilityExecutionResult {
        let desc = try validateDispatch(opId: job.opId, context: context)
        guard job.principalId == context.principal.principalId else {
            throw AntseedFailure("Job principal mismatch", detail: job.jobId.uuidString)
        }
        if let jobProject = job.projectId {
            guard jobProject == context.projectPack?.projectId else {
                throw AntseedFailure("Job project mismatch", detail: job.jobId.uuidString)
            }
        }
        if desc.ownerAuthRequired || desc.riskTier >= .tier2ExternalOrSpend {
            let liveStateHash = Self.liveStateSnapshotHash(for: context)
            let expectedProposalHash = Self.computeProposalHash(opId: job.opId, argumentsJSON: argumentsJSON, context: context)
            guard let proposal,
                  proposal.opId == job.opId,
                  proposal.principalId == context.principal.principalId,
                  proposal.projectId == context.projectPack?.projectId,
                  proposal.status == .approved,
                  proposal.proposalHash == expectedProposalHash,
                  proposal.isValidForAntseedExecution(
                    currentPosture: context.policy,
                    currentStateSnapshotHash: liveStateHash
                  ) else {
                throw AntseedFailure("Valid approved WorkProposal matching exact arguments, principal, project, and live state required", detail: job.opId)
            }
        }
        return CapabilityExecutionResult(job: job, outputJSON: Data("{}".utf8), receipt: nil)
    }

    public func reconcile(job: DurableJob, context: CapabilityContext) async throws -> JobState {
        guard let checkpoint = job.checkpointJSON,
              var batch = try? AntseedBuildReserveBatchJob.decodeCheckpointJSON(checkpoint) else {
            return .reconciling
        }
        batch.reconcileAfterAppRestart()
        return batch.state
    }

    public func stop(job: DurableJob) async -> JobStopResult {
        .stopped
    }
}
