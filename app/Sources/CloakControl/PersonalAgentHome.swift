import CloakFFI
import CryptoKit
import Foundation

// MARK: - Canonical 8-Object Personal Agent Home Contracts (Shared Leaf Target: CloakControl)
// Interlocked with Rust `core/crates/cloak-core/src/agent_home.rs` and Stage 5 Antseed (`CloakAntseed`).

public enum CapabilityScope: String, CaseIterable, Codable, Hashable, Identifiable, Sendable {
    case readLibraryFiles, readAiProfile, readMemory, readProjects, writeDrafts
    case readPackHandoffs, writePackHandoffs, operateLocalAi, operateWorkService, reserveDevice
    case readFinancialInfo, externalPublication, modifySecurityPosture

    public var id: Self { self }
    public static let hardBlockedScopes: [CapabilityScope] = [
        .readFinancialInfo,
        .externalPublication,
        .modifySecurityPosture,
    ]
    public var isHardBlocked: Bool { Self.hardBlockedScopes.contains(self) }
}

public enum AgentPrincipalKind: String, CaseIterable, Codable, Hashable, Sendable {
    case owner, localApp, confinedHelper, sealedVmRunner, remoteMcpLease, localRoutine
}

/// Object 1: Canonical caller principal (avoids collision with `CloakChat.Agent`).
public struct AgentPrincipal: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let principalId: UUID
    public let kind: AgentPrincipalKind
    public let label: String
    public let parentPrincipalId: UUID?
    public let harnessId: String?
    public var id: UUID { principalId }

    public init(
        principalId: UUID = UUID(),
        kind: AgentPrincipalKind,
        label: String,
        parentPrincipalId: UUID? = nil,
        harnessId: String? = nil
    ) {
        self.principalId = principalId
        self.kind = kind
        self.label = label
        self.parentPrincipalId = parentPrincipalId
        self.harnessId = harnessId
    }
}

public enum NetworkRequirement: String, CaseIterable, Codable, Hashable, Sendable {
    case none, loopbackOnly, torRequired, externalAllowed
}

public enum ReversibilityClass: String, CaseIterable, Codable, Hashable, Sendable {
    case readOnly, locallyReversible, compensatable, irreversible
}

public enum RiskTier: String, CaseIterable, Codable, Hashable, Comparable, Sendable {
    case tier0Read, tier1LocalWrite, tier2ExternalOrSpend, tier3CustodyOrIrreversible

    private var rank: Int {
        switch self {
        case .tier0Read: 0
        case .tier1LocalWrite: 1
        case .tier2ExternalOrSpend: 2
        case .tier3CustodyOrIrreversible: 3
        }
    }
    public static func < (lhs: RiskTier, rhs: RiskTier) -> Bool { lhs.rank < rhs.rank }
}

/// Six orthogonal policy dimensions (D1–D6), shared by `PolicySnapshot` and `PersonalAgentHomeClient`.
public struct PolicyDimensions: Codable, Equatable, Hashable, Sendable {
    public var securityProfile = "localOnly"
    public var appsPaused = false
    public var offlineSessionEnforced = false
    public var torRunning = false
    public var requireTorForCloud = true
    public var requireTorForWork = true
    public var coverTrafficEnabled = false
    public var localRewriterRequired = false
    public var allowHttpsProvisioning = false
    public var allowP2pDownload = false
    public var allowP2pSeeding = false
    public var servingEnabled = false
    public var activeDeviceReservations: [String] = []
    public var firewallLevel = "standard"
    public var neuralPiiFailClosed = true
    public var globalPrivateTermsDigest = ""
    public var spendDailyRemainingMicroUsd: UInt64?

    public init(
        securityProfile: String = "localOnly",
        offlineSessionEnforced: Bool = false,
        torRunning: Bool = false,
        appsPaused: Bool = false,
        servingEnabled: Bool = false,
        requireTorForWork: Bool = true
    ) {
        self.securityProfile = securityProfile
        self.offlineSessionEnforced = offlineSessionEnforced
        self.torRunning = torRunning
        self.appsPaused = appsPaused
        self.servingEnabled = servingEnabled
        self.requireTorForWork = requireTorForWork
    }
}

/// Authoritative RFC 8785 JCS posture digest produced strictly by Rust (`PolicyDimensions::canonical_hash`).
/// Swift consumes this type from Rust FFI responses and never forges an authorization hash locally.
public struct AuthoritativePolicyHash: Codable, Equatable, Hashable, Sendable {
    public let rawValue: String

    public init(fromRustWire rawValue: String) throws {
        guard rawValue.hasPrefix("sha256:"), rawValue.count == 71 else {
            throw PersonalAgentHomeError.invalidAuthoritativeHash(rawValue)
        }
        self.rawValue = rawValue
    }

    public init(from decoder: any Decoder) throws {
        let single = try decoder.singleValueContainer()
        let raw = try single.decode(String.self)
        try self.init(fromRustWire: raw)
    }

    public func encode(to encoder: any Encoder) throws {
        var single = encoder.singleValueContainer()
        try single.encode(rawValue)
    }
}

/// Non-authoritative local UI preview digest (distinct from `AuthoritativePolicyHash`).
public struct LocalPreviewDigest: Equatable, Hashable, Sendable {
    public let rawValue: String
}

public enum PersonalAgentHomeError: Error, Equatable, Sendable {
    case encodingFailed(String)
    case invalidAuthoritativeHash(String)
}

/// Two-stage approval separation: `claimOrFund` can never authorize `finalPublish`.
public enum ApprovalStage: String, CaseIterable, Codable, Hashable, Sendable {
    case claimOrFund, finalPublish, execute, configure
}

/// Exact-effect approval contract matching Rust `approval_contract::ApprovalBindingV3` 1:1.
public struct ApprovalBindingV3: Codable, Equatable, Hashable, Sendable {
    public let schemaVersion: UInt32
    public let approvalId: UUID
    public let operationKind: String
    public let stage: ApprovalStage
    public let destination: String
    public let artifactOrArgsSha256: String
    public let maxCostMicroUsd: UInt64
    public let currency: String
    public let expiresAtRfc3339: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let challengeNonce: String
    public let approvingPrincipalId: UUID
    public let approvingDeviceId: String

    public init(
        schemaVersion: UInt32 = 3, approvalId: UUID = UUID(), operationKind: String, stage: ApprovalStage,
        destination: String, artifactOrArgsSha256: String, maxCostMicroUsd: UInt64, currency: String,
        expiresAtRfc3339: String, policyEpoch: UInt64, postureHash: String, challengeNonce: String,
        approvingPrincipalId: UUID, approvingDeviceId: String
    ) {
        self.schemaVersion = schemaVersion; self.approvalId = approvalId; self.operationKind = operationKind
        self.stage = stage; self.destination = destination; self.artifactOrArgsSha256 = artifactOrArgsSha256
        self.maxCostMicroUsd = maxCostMicroUsd; self.currency = currency; self.expiresAtRfc3339 = expiresAtRfc3339
        self.policyEpoch = policyEpoch; self.postureHash = postureHash; self.challengeNonce = challengeNonce
        self.approvingPrincipalId = approvingPrincipalId; self.approvingDeviceId = approvingDeviceId
    }
}

extension PolicyDimensions {
    /// Non-authoritative local UI preview digest over `PolicyDimensions`.
    /// Throws explicitly on JSON encoding failure instead of hashing empty `Data()`.
    /// Authoritative authorization hashes MUST come from Rust `PersonalAgentHomeClient.observePolicy(...)`.
    public func localPreviewDigest() throws -> LocalPreviewDigest {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        let encoded: Data
        do {
            encoded = try encoder.encode(self)
        } catch {
            throw PersonalAgentHomeError.encodingFailed(error.localizedDescription)
        }
        let digest = SHA256.hash(data: encoded).map { String(format: "%02x", $0) }.joined()
        return LocalPreviewDigest(rawValue: "preview-sha256:\(digest)")
    }
}

/// Object 2: 6-dimension PolicySnapshot + monotonic `policyEpoch` & Rust JCS `postureHash`.
/// Flattens `dimensions` on the wire to match Rust `#[serde(flatten)]` 1:1.
public struct PolicySnapshot: Codable, Equatable, Hashable, Sendable {
    public let policyEpoch: UInt64
    public let postureHash: String
    public let isAuthoritativeHash: Bool
    public let dimensions: PolicyDimensions
    public let hardBlockedScopes: [CapabilityScope]
    public let capturedAt: Date

    public var authoritativeHash: AuthoritativePolicyHash? {
        guard isAuthoritativeHash else { return nil }
        return try? AuthoritativePolicyHash(fromRustWire: postureHash)
    }

    public var securityProfile: String { dimensions.securityProfile }
    public var appsPaused: Bool { dimensions.appsPaused }
    public var offlineSessionEnforced: Bool { dimensions.offlineSessionEnforced }
    public var torRunning: Bool { dimensions.torRunning }
    public var servingEnabled: Bool { dimensions.servingEnabled }

    enum CodingKeys: String, CodingKey {
        case policyEpoch, postureHash, hardBlockedScopes, capturedAt
    }

    public init(
        policyEpoch: UInt64 = 1,
        postureHash: String = "",
        dimensions: PolicyDimensions = PolicyDimensions(),
        hardBlockedScopes: [CapabilityScope] = CapabilityScope.hardBlockedScopes,
        capturedAt: Date = .now
    ) {
        self.policyEpoch = policyEpoch
        self.dimensions = dimensions
        if postureHash.isEmpty {
            let preview = (try? dimensions.localPreviewDigest().rawValue) ?? ""
            precondition(!preview.isEmpty, "PolicyDimensions preview digest must not silently hash empty data")
            self.postureHash = preview
            self.isAuthoritativeHash = false
        } else {
            self.postureHash = postureHash
            self.isAuthoritativeHash = postureHash.hasPrefix("sha256:") && postureHash.count == 71
        }
        self.hardBlockedScopes = hardBlockedScopes
        self.capturedAt = capturedAt
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        policyEpoch = try c.decode(UInt64.self, forKey: .policyEpoch)
        let rawHash = try c.decode(String.self, forKey: .postureHash)
        postureHash = rawHash
        isAuthoritativeHash = rawHash.hasPrefix("sha256:") && rawHash.count == 71
        dimensions = try PolicyDimensions(from: decoder)
        hardBlockedScopes = try c.decodeIfPresent([CapabilityScope].self, forKey: .hardBlockedScopes) ?? CapabilityScope.hardBlockedScopes
        capturedAt = try c.decode(Date.self, forKey: .capturedAt)
    }

    public func encode(to encoder: any Encoder) throws {
        try dimensions.encode(to: encoder)
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(policyEpoch, forKey: .policyEpoch)
        try c.encode(postureHash, forKey: .postureHash)
        try c.encode(hardBlockedScopes, forKey: .hardBlockedScopes)
        try c.encode(capturedAt, forKey: .capturedAt)
    }

    public func allowsNetwork(_ requirement: NetworkRequirement) -> Bool {
        switch requirement {
        case .none, .loopbackOnly: true
        case .torRequired: !offlineSessionEnforced && securityProfile != "localOnly" && torRunning
        case .externalAllowed: !offlineSessionEnforced && securityProfile == "privateCloud"
        }
    }

    public var allowsRemoteBridge: Bool { allowsNetwork(.externalAllowed) }
}

public typealias RuntimePosture = PolicySnapshot

public enum AgentResourceKind: String, CaseIterable, Codable, Hashable, Sendable {
    case contextPack, libraryFolder, inboxItem, handoffArtifact, modelArtifact, notebook, deviceSlot, externalService
}

/// Object 3: Typed handle referencing a Cloak resource without leaking host paths.
public struct AgentResource: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let resourceId: String
    public let kind: AgentResourceKind
    public let projectId: UUID?
    public let displayLabel: String
    public let contentSha256: String?
    public var id: String { resourceId }
}

/// Object 4: Bounded capability grant (strips hard-blocked scopes on construction and decode).
public struct AgentGrant: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let grantId: UUID
    public let parentGrantId: UUID?
    public let principalId: UUID
    public let projectId: UUID?
    public var scopes: Set<CapabilityScope>
    public var allowedOperations: [String] = []
    public var allowedFolders: [String] = []
    public var allowedOutputFolder: String?
    public var allowedRecipients: [String] = []
    public var requireTor = false
    public var budgetMicroUsd: UInt64?
    public var spentMicroUsd: UInt64 = 0
    public var maxSteps: UInt32 = 16
    public var usedSteps: UInt32 = 0
    public var maxConcurrency: UInt32 = 2
    public var expiresAt: Date?
    public var revokedAt: Date?
    public var remainingUses: UInt32?
    public var id: UUID { grantId }

    public init(
        grantId: UUID = UUID(),
        parentGrantId: UUID? = nil,
        principalId: UUID,
        projectId: UUID? = nil,
        scopes: Set<CapabilityScope>
    ) {
        self.grantId = grantId
        self.parentGrantId = parentGrantId
        self.principalId = principalId
        self.projectId = projectId
        self.scopes = scopes.filter { !$0.isHardBlocked }
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            grantId: try c.decode(UUID.self, forKey: .grantId),
            parentGrantId: try c.decodeIfPresent(UUID.self, forKey: .parentGrantId),
            principalId: try c.decode(UUID.self, forKey: .principalId),
            projectId: try c.decodeIfPresent(UUID.self, forKey: .projectId),
            scopes: Set(try c.decodeIfPresent([CapabilityScope].self, forKey: .scopes) ?? [])
        )
        allowedOperations = try c.decodeIfPresent([String].self, forKey: .allowedOperations) ?? []
        allowedFolders = try c.decodeIfPresent([String].self, forKey: .allowedFolders) ?? []
        allowedOutputFolder = try c.decodeIfPresent(String.self, forKey: .allowedOutputFolder)
        allowedRecipients = try c.decodeIfPresent([String].self, forKey: .allowedRecipients) ?? []
        requireTor = try c.decodeIfPresent(Bool.self, forKey: .requireTor) ?? false
        budgetMicroUsd = try c.decodeIfPresent(UInt64.self, forKey: .budgetMicroUsd)
        spentMicroUsd = try c.decodeIfPresent(UInt64.self, forKey: .spentMicroUsd) ?? 0
        maxSteps = try c.decodeIfPresent(UInt32.self, forKey: .maxSteps) ?? 16
        usedSteps = try c.decodeIfPresent(UInt32.self, forKey: .usedSteps) ?? 0
        maxConcurrency = try c.decodeIfPresent(UInt32.self, forKey: .maxConcurrency) ?? 2
        expiresAt = try c.decodeIfPresent(Date.self, forKey: .expiresAt)
        revokedAt = try c.decodeIfPresent(Date.self, forKey: .revokedAt)
        remainingUses = try c.decodeIfPresent(UInt32.self, forKey: .remainingUses)
    }
}

/// Object 5: Declarative operation descriptor registered by capability providers.
public struct OperationDescriptor: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let opId: String
    public let domain: String
    public let title: String
    public let requiredScopes: [CapabilityScope]
    public let networkRequirement: NetworkRequirement
    public let reversibility: ReversibilityClass
    public let riskTier: RiskTier
    public let disclosureScanRequired: Bool
    public let remoteSafe: Bool
    public let ownerAuthRequired: Bool
    public var id: String { opId }

    public init(
        opId: String,
        domain: String,
        title: String,
        requiredScopes: [CapabilityScope],
        networkRequirement: NetworkRequirement,
        reversibility: ReversibilityClass,
        riskTier: RiskTier,
        disclosureScanRequired: Bool = false,
        remoteSafe: Bool = false,
        ownerAuthRequired: Bool = false
    ) {
        self.opId = opId
        self.domain = domain
        self.title = title
        self.requiredScopes = requiredScopes
        self.networkRequirement = networkRequirement
        self.reversibility = reversibility
        self.riskTier = riskTier
        self.disclosureScanRequired = disclosureScanRequired
        self.remoteSafe = remoteSafe
        self.ownerAuthRequired = ownerAuthRequired
    }
}

public enum WorkProposalStatus: String, CaseIterable, Codable, Hashable, Sendable {
    case pending, approved, rejected, expired, stale
}

/// Object 6: Immutable rehearsed plan bound to exact `policyEpoch`, `postureHash`, and `proposalHash`.
public struct WorkProposal: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let proposalId: UUID
    public let principalId: UUID
    public let projectId: UUID?
    public let opId: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let stateSnapshotHash: String
    public let proposalHash: String
    public let plainEnglishSummary: String
    public let exactEffect: String
    public let reversibility: ReversibilityClass
    public let touchedResources: [AgentResource]
    public let secretCount: Int
    public let redactedTermCount: Int
    public let destinationLabel: String
    public let costCeilingMicroUsd: UInt64
    public let expiresAt: Date
    public var status: WorkProposalStatus
    public var id: UUID { proposalId }

    public init(
        proposalId: UUID = UUID(),
        principalId: UUID,
        projectId: UUID? = nil,
        opId: String,
        policyEpoch: UInt64,
        postureHash: String,
        stateSnapshotHash: String,
        proposalHash: String,
        plainEnglishSummary: String,
        exactEffect: String,
        reversibility: ReversibilityClass,
        touchedResources: [AgentResource] = [],
        secretCount: Int = 0,
        redactedTermCount: Int = 0,
        destinationLabel: String,
        costCeilingMicroUsd: UInt64,
        expiresAt: Date,
        status: WorkProposalStatus = .pending
    ) {
        self.proposalId = proposalId
        self.principalId = principalId
        self.projectId = projectId
        self.opId = opId
        self.policyEpoch = policyEpoch
        self.postureHash = postureHash
        self.stateSnapshotHash = stateSnapshotHash
        self.proposalHash = proposalHash
        self.plainEnglishSummary = plainEnglishSummary
        self.exactEffect = exactEffect
        self.reversibility = reversibility
        self.touchedResources = touchedResources
        self.secretCount = secretCount
        self.redactedTermCount = redactedTermCount
        self.destinationLabel = destinationLabel
        self.costCeilingMicroUsd = costCeilingMicroUsd
        self.expiresAt = Date(timeIntervalSince1970: floor(expiresAt.timeIntervalSince1970))
        self.status = status
    }
}

/// All 14 canonical durable job states (interlocked with Rust `JobJournal` and Antseed Stage 5).
public enum JobState: String, CaseIterable, Codable, Hashable, Sendable {
    case drafted, rehearsing, awaitingApproval, queued, running
    case stopRequested, stopped, stopUnconfirmed, suspendedOnSleep, reconciling
    case completed, partialCompleted, failed, cancelled
}

public enum JobStopResult: Equatable, Sendable {
    case stopped
    case stopUnconfirmed(reason: String)
}

public struct DeviceReservation: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let reservationId: UUID
    public let ownerJobId: UUID
    public let reason: String
    public let acquiredAt: Date
    public let expiresAt: Date
    public var releasedAt: Date?
    public var id: UUID { reservationId }
}

public struct ServingYieldLease: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let leaseId: UUID
    public let jobId: UUID
    public let serviceId: String
    public let preYieldPostureHash: String
    public var ownerCancelledDuringYield: Bool
    public var sleptDuringYield: Bool
    public var state: String
    public var updatedAt: Date
    public var id: UUID { leaseId }

    public init(
        leaseId: UUID = UUID(),
        jobId: UUID,
        serviceId: String,
        preYieldPostureHash: String,
        ownerCancelledDuringYield: Bool = false,
        sleptDuringYield: Bool = false,
        state: String,
        updatedAt: Date = .now
    ) {
        self.leaseId = leaseId
        self.jobId = jobId
        self.serviceId = serviceId
        self.preYieldPostureHash = preYieldPostureHash
        self.ownerCancelledDuringYield = ownerCancelledDuringYield
        self.sleptDuringYield = sleptDuringYield
        self.state = state
        self.updatedAt = updatedAt
    }
}

/// Object 7: Crash-safe durable job persisted in `<data_dir>/jobs/journal.json`.
public struct DurableJob: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let jobId: UUID
    public var parentJobId: UUID?
    public var proposalId: UUID?
    public var grantId: UUID?
    public let principalId: UUID
    public var projectId: UUID?
    public let opId: String
    public var state: JobState
    public var spendReservationIds: [UUID] = []
    public var deviceReservationId: UUID?
    public var outputResourceIds: [String] = []
    public var stopRequestedAt: Date?
    public var stopConfirmedAt: Date?
    public var stopUnconfirmedReason: String?
    private var checkpointJson: RawJSONBox?
    public let createdAt: Date
    public var updatedAt: Date
    public var id: UUID { jobId }

    public var checkpointJSON: Data? {
        get { checkpointJson?.data }
        set { checkpointJson = newValue.map(RawJSONBox.init) }
    }

    public init(
        jobId: UUID = UUID(),
        principalId: UUID,
        projectId: UUID? = nil,
        opId: String,
        state: JobState,
        checkpointJSON: Data? = nil,
        createdAt: Date = .now,
        updatedAt: Date = .now
    ) {
        self.jobId = jobId
        self.principalId = principalId
        self.projectId = projectId
        self.opId = opId
        self.state = state
        self.checkpointJson = checkpointJSON.map(RawJSONBox.init)
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }
}

public enum ReceiptVisibilityPolicy: String, CaseIterable, Codable, Hashable, Sendable {
    case publicStreamAllowed, privateLocalEncryptedOnly, merchantScopedRedacted
}

public struct ExecutionReceiptPayload: Codable, Equatable, Hashable, Sendable {
    public let receiptId: UUID
    public let jobId: UUID
    public let proposalId: UUID?
    public let principalId: UUID
    public let projectId: UUID?
    public let opId: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let secretCount: Int
    public let redactedTermCount: Int
    public let costMicroUsd: UInt64
    public let outputDigests: [String]
    public let visibility: ReceiptVisibilityPolicy
    public let recordedAt: Date
}

/// Object 8: Ed25519-signed execution receipt persisted under `<data_dir>/job-records/`.
public struct ExecutionReceiptRecord: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let payload: ExecutionReceiptPayload
    public let payloadDigest: String
    public let signerKeyId: String
    public let publicKeyB64: String
    public let signatureB64: String
    public var id: UUID { payload.receiptId }
}

// MARK: - Stage 2 Project Context Packs & Handoffs

public struct HandoffArtifactRecord: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let artifactId: UUID
    public let fileName: String
    public let relativePath: String
    public let sha256: String
    public let title: String
    public let createdByPrincipal: String
    public let createdByHarness: String?
    public let createdAt: Date
    public let bytes: Int
    public let receiptId: UUID
    public var id: UUID { artifactId }
}

public struct ProjectContextPack: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let projectId: UUID
    public var name: String
    public var packVersion: UInt64 = 1
    public var packSha256 = ""
    public var approvedFolders: [String] = []
    public var outputFolder: String?
    public var privateTerms: [String] = []
    public var localNotes = ""
    public var allowedProviders: [String] = []
    public var maxTaskCostMicroUsd: UInt64?
    public var handoffArtifacts: [HandoffArtifactRecord] = []
    public var updatedAt: Date
    public var id: UUID { projectId }

    public init(
        projectId: UUID = UUID(),
        name: String,
        approvedFolders: [String] = [],
        outputFolder: String? = nil,
        privateTerms: [String] = [],
        localNotes: String = "",
        updatedAt: Date = .now
    ) {
        self.projectId = projectId
        self.name = name
        self.approvedFolders = approvedFolders
        self.outputFolder = outputFolder
        self.privateTerms = privateTerms
        self.localNotes = localNotes
        self.updatedAt = updatedAt
    }
}

public struct HandoffCommitOutcome: Codable, Equatable, Sendable {
    public let pack: ProjectContextPack
    public let artifact: HandoffArtifactRecord
    public let job: DurableJob
    public let receipt: ExecutionReceiptRecord
}

public struct VerifiedHandoffReadResult: Codable, Equatable, Sendable {
    public let artifact: HandoffArtifactRecord
    public let content: String
    public let verifiedSha256: String
    public let secretCount: Int
    public let privateTermHits: Int
}

public struct StagedHandoffPreview: Codable, Equatable, Sendable {
    public let proposal: WorkProposal
    public let title: String
    public let content: String
    public let contentSha256: String
    public let proposer: AgentPrincipal
    public let verified: Bool
}

public struct VerifiedReceiptEntry: Codable, Equatable, Identifiable, Sendable {
    public let receipt: ExecutionReceiptRecord
    public let verified: Bool
    public var id: UUID { receipt.payload.receiptId }
}

public enum SiwaGrantProposalStatus: String, CaseIterable, Codable, Hashable, Sendable {
    case pending, approved, denied
}

public struct SiwaGrantCallerRef: Codable, Equatable, Hashable, Sendable {
    public let kind: String
    public let id: UUID?
}

public struct SiwaGrantProposalRecord: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let proposalId: UUID
    public let agentId: UUID
    public let agentName: String
    public let authenticatedCaller: SiwaGrantCallerRef
    public let serviceAudience: String
    public let allowedOrigins: [String]
    public let allowedActions: [String]
    public let maxCalls: UInt32
    public let ttlMinutes: UInt64?
    public let taskLabel: String?
    public let policyEpoch: UInt64
    public let proposalHash: String
    public var status: SiwaGrantProposalStatus
    public let createdAt: Date
    public let resolvedAt: Date?
    public let approvedGrantId: UUID?
    public let denialReason: String?
    public var id: UUID { proposalId }
}

public struct SiwaApprovedGrantSummary: Codable, Equatable, Hashable, Sendable {
    public let grantId: UUID
    public let agentId: UUID
    public let maxCalls: UInt32
    public let expiresAt: Date?
}

public struct SiwaGrantApprovalOutcome: Codable, Equatable, Sendable {
    public let proposal: SiwaGrantProposalRecord
    public let grant: SiwaApprovedGrantSummary
}

public struct StagedHandoffApproveRequest: Encodable, Sendable {
    public let dataDir: String
    public let proposalId: UUID
    public let expectedProposalHash: String
    public let approver: AgentPrincipal
    public let livePolicy: PolicySnapshot

    public init(
        dataDir: String,
        proposalId: UUID,
        expectedProposalHash: String,
        approver: AgentPrincipal,
        livePolicy: PolicySnapshot
    ) {
        self.dataDir = dataDir
        self.proposalId = proposalId
        self.expectedProposalHash = expectedProposalHash
        self.approver = approver
        self.livePolicy = livePolicy
    }
}

// MARK: - Provider & Work Inbox Interlock Protocols (Locked with Antseed Stage 5)

public struct CapabilityContext: Sendable {
    public let principal: AgentPrincipal
    public let policy: PolicySnapshot
    public var grant: AgentGrant?
    public var projectPack: ProjectContextPack?
    public let dataDir: URL
}

public struct CapabilityExecutionResult: Sendable {
    public let job: DurableJob
    public let outputJSON: Data
    public let receipt: ExecutionReceiptRecord?

    public init(job: DurableJob, outputJSON: Data, receipt: ExecutionReceiptRecord? = nil) {
        self.job = job
        self.outputJSON = outputJSON
        self.receipt = receipt
    }
}

/// Non-eager capability provider protocol implemented by domain modules (e.g. `CloakAntseed`).
public protocol CloakCapabilityProvider: Sendable {
    var domain: String { get }
    static var staticDescriptors: [OperationDescriptor] { get }
    func rehearse(opId: String, argumentsJSON: Data, context: CapabilityContext) async throws -> WorkProposal
    func execute(job: DurableJob, proposal: WorkProposal?, argumentsJSON: Data, context: CapabilityContext) async throws -> CapabilityExecutionResult
    func reconcile(job: DurableJob, context: CapabilityContext) async throws -> JobState
    func stop(job: DurableJob) async -> JobStopResult
}

public protocol WorkInboxSubmitting: Sendable {
    func submitProposal(_ proposal: WorkProposal) async throws
    func reportAttention(jobId: UUID, summary: String, actionHint: String) async
}

// MARK: - Detached Async FFI Facade (Zero @MainActor Blocking I/O)

public struct HandoffCommitRequest: Encodable, Sendable {
    public let dataDir: String
    public let proposalId: UUID
    public let expectedProposalHash: String
    public let approver: AgentPrincipal
    public let proposer: AgentPrincipal
    public let livePolicy: PolicySnapshot
    public let title: String
    public let content: String
}

public enum PersonalAgentHomeClient {
    private struct ProjectReq: Encodable, Sendable { let dataDir: String; let projectId: UUID }
    private struct JobReq: Encodable, Sendable { let dataDir: String; let jobId: UUID }

    public static func observePolicy(dataDir: String, dimensions: PolicyDimensions) async throws -> PolicySnapshot {
        struct Req: Encodable, Sendable { let dataDir: String; let dimensions: PolicyDimensions }
        return try await CloakFFI.invokeDetached("agent_home.policy_snapshot", params: Req(dataDir: dataDir, dimensions: dimensions))
    }

    public static func listPacks(dataDir: String) async throws -> [ProjectContextPack] {
        try await CloakFFI.invokeDetached("agent_home.pack_list", params: CloakFFIDataDirParams(dataDir: dataDir))
    }

    public static func upsertPack(dataDir: String, pack: ProjectContextPack) async throws -> ProjectContextPack {
        struct Req: Encodable, Sendable { let dataDir: String; let pack: ProjectContextPack }
        return try await CloakFFI.invokeDetached("agent_home.pack_upsert", params: Req(dataDir: dataDir, pack: pack))
    }

    public static func deletePack(dataDir: String, projectId: UUID) async throws -> Bool {
        struct Resp: Decodable, Sendable { let deleted: Bool }
        let resp: Resp = try await CloakFFI.invokeDetached("agent_home.pack_delete", params: ProjectReq(dataDir: dataDir, projectId: projectId))
        return resp.deleted
    }

    public static func readVerifiedHandoff(dataDir: String, projectId: UUID, artifactId: UUID) async throws -> VerifiedHandoffReadResult {
        struct Req: Encodable, Sendable { let dataDir: String; let projectId: UUID; let artifactId: UUID }
        return try await CloakFFI.invokeDetached("agent_home.handoff_read_verified", params: Req(dataDir: dataDir, projectId: projectId, artifactId: artifactId))
    }

    public static func listProposals(dataDir: String) async throws -> [WorkProposal] {
        try await CloakFFI.invokeDetached("agent_home.proposal_list", params: CloakFFIDataDirParams(dataDir: dataDir))
    }

    public static func inspectStagedHandoff(dataDir: String, proposalId: UUID) async throws -> StagedHandoffPreview {
        struct Req: Encodable, Sendable { let dataDir: String; let proposalId: UUID }
        return try await CloakFFI.invokeDetached("agent_home.proposal_draft", params: Req(dataDir: dataDir, proposalId: proposalId))
    }

    public static func approveStagedHandoff(_ request: StagedHandoffApproveRequest) async throws -> HandoffCommitOutcome {
        try await CloakFFI.invokeDetached("agent_home.proposal_approve_handoff", params: request)
    }

    public static func denyProposal(dataDir: String, proposalId: UUID, approver: AgentPrincipal, reason: String? = nil) async throws -> WorkProposal {
        struct Req: Encodable, Sendable { let dataDir: String; let proposalId: UUID; let approver: AgentPrincipal; let reason: String? }
        return try await CloakFFI.invokeDetached("agent_home.proposal_deny", params: Req(dataDir: dataDir, proposalId: proposalId, approver: approver, reason: reason))
    }

    public static func commitHandoff(_ request: HandoffCommitRequest) async throws -> HandoffCommitOutcome {
        try await CloakFFI.invokeDetached("agent_home.handoff_commit", params: request)
    }

    public static func listJobs(dataDir: String) async throws -> [DurableJob] {
        try await CloakFFI.invokeDetached("agent_home.job_list", params: CloakFFIDataDirParams(dataDir: dataDir))
    }

    public static func upsertJob(dataDir: String, job: DurableJob) async throws -> DurableJob {
        struct Req: Encodable, Sendable { let dataDir: String; let job: DurableJob }
        return try await CloakFFI.invokeDetached("agent_home.job_upsert", params: Req(dataDir: dataDir, job: job))
    }

    public static func requestStopJob(dataDir: String, jobId: UUID) async throws -> DurableJob {
        try await CloakFFI.invokeDetached("agent_home.job_request_stop", params: JobReq(dataDir: dataDir, jobId: jobId))
    }

    public static func confirmStopJob(dataDir: String, jobId: UUID) async throws -> DurableJob {
        try await CloakFFI.invokeDetached("agent_home.job_confirm_stop", params: JobReq(dataDir: dataDir, jobId: jobId))
    }

    public static func listReceipts(dataDir: String, limit: Int = 50) async throws -> [VerifiedReceiptEntry] {
        struct Req: Encodable, Sendable { let dataDir: String; let limit: Int }
        return try await CloakFFI.invokeDetached("agent_home.receipt_list", params: Req(dataDir: dataDir, limit: limit))
    }

    public static func listSiwaGrantProposals(dataDir: String, agentId: UUID? = nil) async throws -> [SiwaGrantProposalRecord] {
        struct Req: Encodable, Sendable { let dataDir: String; let agentId: UUID? }
        return try await CloakFFI.invokeDetached("agent_home.siwa_grant_proposals", params: Req(dataDir: dataDir, agentId: agentId))
    }

    public static func approveSiwaGrantProposal(
        dataDir: String,
        proposalId: UUID,
        expectedProposalHash: String,
        livePolicyEpoch: UInt64,
        expectedPolicyEpoch: UInt64? = nil
    ) async throws -> SiwaGrantApprovalOutcome {
        struct Req: Encodable, Sendable {
            let dataDir: String
            let proposalId: UUID
            let expectedProposalHash: String
            let livePolicyEpoch: UInt64
            let expectedPolicyEpoch: UInt64?
        }
        return try await CloakFFI.invokeDetached(
            "agent_home.siwa_grant_approve",
            params: Req(
                dataDir: dataDir,
                proposalId: proposalId,
                expectedProposalHash: expectedProposalHash,
                livePolicyEpoch: livePolicyEpoch,
                expectedPolicyEpoch: expectedPolicyEpoch
            )
        )
    }

    public static func denySiwaGrantProposal(dataDir: String, proposalId: UUID, reason: String? = nil) async throws -> SiwaGrantProposalRecord {
        struct Req: Encodable, Sendable { let dataDir: String; let proposalId: UUID; let reason: String? }
        return try await CloakFFI.invokeDetached("agent_home.siwa_grant_deny", params: Req(dataDir: dataDir, proposalId: proposalId, reason: reason))
    }

    public static func approveHandoffQueued(_ request: StagedHandoffApproveRequest) async throws -> StoredApprovalBinding {
        try await CloakFFI.invokeDetached("agent_home.proposal_approve_queued", params: request)
    }

    public static func executeQueuedHandoff(dataDir: String, approvalId: UUID, livePolicy: PolicySnapshot) async throws -> HandoffCommitOutcome {
        struct Req: Encodable, Sendable { let dataDir: String; let approvalId: UUID; let livePolicy: PolicySnapshot }
        return try await CloakFFI.invokeDetached("agent_home.proposal_execute_queued", params: Req(dataDir: dataDir, approvalId: approvalId, livePolicy: livePolicy))
    }

    public static func recordApprovalBinding(
        dataDir: String,
        binding: ApprovalBindingV3,
        livePolicy: PolicySnapshot,
        nowRfc3339: String? = nil
    ) async throws -> StoredApprovalBinding {
        struct Req: Encodable, Sendable { let dataDir: String; let binding: ApprovalBindingV3; let livePolicy: PolicySnapshot; let nowRfc3339: String? }
        return try await CloakFFI.invokeDetached("approval.record", params: Req(dataDir: dataDir, binding: binding, livePolicy: livePolicy, nowRfc3339: nowRfc3339))
    }

    public static func revalidateAndConsumeApproval(
        dataDir: String,
        approvalId: UUID,
        livePolicy: PolicySnapshot,
        effect: ApprovalExecutionEffect,
        executionReceiptId: String? = nil,
        nowRfc3339: String? = nil
    ) async throws -> ApprovalExecutionProof {
        struct Req: Encodable, Sendable {
            let dataDir: String; let approvalId: UUID; let livePolicy: PolicySnapshot
            let effect: ApprovalExecutionEffect; let executionReceiptId: String?; let nowRfc3339: String?
        }
        return try await CloakFFI.invokeDetached(
            "approval.revalidate_and_consume",
            params: Req(dataDir: dataDir, approvalId: approvalId, livePolicy: livePolicy, effect: effect, executionReceiptId: executionReceiptId, nowRfc3339: nowRfc3339)
        )
    }

    public static func listApprovalBindings(dataDir: String) async throws -> [StoredApprovalBinding] {
        try await CloakFFI.invokeDetached("approval.list", params: CloakFFIDataDirParams(dataDir: dataDir))
    }

    public static func inspectApprovalBinding(dataDir: String, approvalId: UUID) async throws -> StoredApprovalBinding? {
        struct Req: Encodable, Sendable { let dataDir: String; let approvalId: UUID }
        return try await CloakFFI.invokeDetached("approval.inspect", params: Req(dataDir: dataDir, approvalId: approvalId))
    }

    public static func revokeApprovalBinding(dataDir: String, approvalId: UUID) async throws -> StoredApprovalBinding {
        struct Req: Encodable, Sendable { let dataDir: String; let approvalId: UUID }
        return try await CloakFFI.invokeDetached("approval.revoke", params: Req(dataDir: dataDir, approvalId: approvalId))
    }
}

public enum ApprovalBindingState: String, CaseIterable, Codable, Hashable, Sendable {
    case approvedUnused, consumed, revoked, rejectedStale
}

public struct ApprovalExecutionEffect: Codable, Equatable, Hashable, Sendable {
    public let operationKind: String
    public let stage: ApprovalStage
    public let destination: String
    public let artifactOrArgsSha256: String
    public let actualCostMicroUsd: UInt64
    public let currency: String

    public init(
        operationKind: String, stage: ApprovalStage, destination: String,
        artifactOrArgsSha256: String, actualCostMicroUsd: UInt64, currency: String
    ) {
        self.operationKind = operationKind; self.stage = stage; self.destination = destination
        self.artifactOrArgsSha256 = artifactOrArgsSha256; self.actualCostMicroUsd = actualCostMicroUsd
        self.currency = currency
    }
}

public struct StoredApprovalBinding: Codable, Equatable, Hashable, Sendable {
    public let binding: ApprovalBindingV3
    public let approvalDigest: String
    public let state: ApprovalBindingState
    public let recordedAt: String
    public let consumedAt: String?
    public let executionReceiptId: String?
    public let lastRejectionCode: String?
    public let lastRejectionReason: String?
    public let lastCheckedAt: String?
}

public struct ApprovalExecutionProof: Codable, Equatable, Hashable, Sendable {
    public let approvalId: UUID
    public let approvalDigest: String
    public let operationKind: String
    public let stage: ApprovalStage
    public let destination: String
    public let artifactOrArgsSha256: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let consumedAt: String
    public let executionReceiptId: String?
}

private struct RawJSONBox: Codable, Equatable, Hashable, Sendable {
    let data: Data
    init(_ data: Data) { self.data = data }
    init(from decoder: any Decoder) throws {
        let val = try AnyJSONValue(from: decoder).foundation
        self.data = try JSONSerialization.data(withJSONObject: val, options: [.fragmentsAllowed, .sortedKeys])
    }
    func encode(to encoder: any Encoder) throws {
        try CloakFFIRawValue(String(decoding: data, as: UTF8.self)).encode(to: encoder)
    }
}

private struct AnyJSONValue: Decodable {
    let foundation: Any
    init(from decoder: any Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { foundation = NSNull() }
        else if let b = try? c.decode(Bool.self) { foundation = b }
        else if let i = try? c.decode(Int64.self) { foundation = i }
        else if let d = try? c.decode(Double.self) { foundation = d }
        else if let s = try? c.decode(String.self) { foundation = s }
        else if let a = try? c.decode([AnyJSONValue].self) { foundation = a.map(\.foundation) }
        else { foundation = try c.decode([String: AnyJSONValue].self).mapValues(\.foundation) }
    }
}
