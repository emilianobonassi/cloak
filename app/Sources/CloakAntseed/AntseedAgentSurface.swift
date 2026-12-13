import Foundation

/// Mirrors Cloak's global `SecurityProfile` without pulling `RegentsCloak` into `CloakAntseed`.
public enum AntseedSecurityProfile: String, Codable, Equatable, Hashable, Sendable {
    case localOnly = "local_only"
    case anonCloud = "anon_cloud"
    case privateCloud = "private_cloud"
}

/// Machine-readable reason why Cloak's human-only posture blocked an Antseed operation.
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

/// Frozen, human-only security posture snapshot (1:1 mirror of `PolicySnapshot`).
/// Programmatic agents may read this posture but can never mutate any dimension.
public struct AntseedPostureSnapshot: Codable, Equatable, Hashable, Sendable {
    public let policyEpoch: UInt64
    public let postureHash: String
    public let securityProfile: AntseedSecurityProfile
    public let offlineSessionEnforced: Bool
    public let tokenTor: Bool
    public let torSocket: String?

    public init(
        policyEpoch: UInt64 = 1,
        postureHash: String = "",
        securityProfile: AntseedSecurityProfile,
        offlineSessionEnforced: Bool = false,
        tokenTor: Bool = false,
        torSocket: String? = nil
    ) {
        self.policyEpoch = policyEpoch
        self.securityProfile = securityProfile
        self.offlineSessionEnforced = offlineSessionEnforced
        self.tokenTor = tokenTor
        let trimmed = torSocket?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.torSocket = (trimmed?.isEmpty == false) ? trimmed : nil
        self.postureHash = postureHash.isEmpty
            ? "\(policyEpoch):\(securityProfile.rawValue):offline=\(offlineSessionEnforced):tor=\(tokenTor):sock=\(self.torSocket != nil)"
            : postureHash
    }

    public var effectiveProfile: AntseedSecurityProfile {
        offlineSessionEnforced ? .localOnly : securityProfile
    }

    public var requiresTor: Bool {
        effectiveProfile == .anonCloud || tokenTor
    }

    /// Evaluates whether Cloak may perform an Antscan marketplace HTTPS lookup.
    public func evaluateAntscanAccess() -> Result<AntseedTransportMode, AntseedPostureBlock> {
        if offlineSessionEnforced { return .failure(.offlineSessionEnforced) }
        if effectiveProfile == .localOnly { return .failure(.localOnlyProfile) }
        if requiresTor {
            return torSocket != nil ? .success(.torSocks5) : .failure(.torRequiredNotRunning)
        }
        return .success(.directPooledHTTPS)
    }

    /// Evaluates whether external Node.js `@antseed/cli` or `@antseed/provider-colony-pool`
    /// subprocesses may perform P2P or `wss://` network traffic.
    /// Fails closed under `LocalOnly`, `offlineSessionEnforced`, `AnonCloud`, or `tokenTor == true`
    /// with zero per-service clearnet bypass.
    public func evaluateExternalSubprocessAccess(
        hasVerifiedTorWrapper: Bool = false
    ) -> Result<AntseedTransportMode, AntseedPostureBlock> {
        if offlineSessionEnforced { return .failure(.offlineSessionEnforced) }
        if effectiveProfile == .localOnly { return .failure(.localOnlyProfile) }
        if requiresTor {
            guard hasVerifiedTorWrapper else { return .failure(.torUnsupportedForExternalAntseedCLI) }
            return torSocket != nil ? .success(.verifiedTorWrappedSubprocess) : .failure(.torRequiredNotRunning)
        }
        return .success(.directClearnetExternalCLI)
    }
}

/// Plane A — Non-financial operational health (`remoteSafe: true`).
/// Structurally omits owner wallet addresses, balances, deposits, stakes, earnings,
/// owner-backed allowance checks, and owner ETH gas status (`PermissionCenter` hard block).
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

    /// Non-eager projection from an optional `AntseedMode` (`madeAntseedMode`).
    @MainActor
    public static func project(
        mode: AntseedMode?,
        yieldState: AntseedServingYieldState = .inactive,
        activeDeviceReservation: Bool = false
    ) -> AntseedOperationalHealthDTO {
        guard let mode else {
            return AntseedOperationalHealthDTO(
                toolInstalled: false, toolVersion: nil, colonyWorkerInstalled: false,
                buyerState: "uninitialized", sellerState: "uninitialized", colonyPhase: "idle",
                peerCount: nil, availableModelIDs: [],
                servingYieldState: yieldState, activeDeviceReservation: activeDeviceReservation
            )
        }
        let version: String? = if case .ready(let tool) = mode.setup { tool.version } else { nil }
        return AntseedOperationalHealthDTO(
            toolInstalled: version != nil,
            toolVersion: version,
            colonyWorkerInstalled: mode.colony.installed,
            buyerState: Self.runLabel(mode.buyer),
            sellerState: Self.runLabel(mode.seller),
            colonyPhase: Self.colonyLabel(mode.colony.phase),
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

/// Plane B — Caller-scoped task allowance status.
/// Derived strictly from the caller's delegated `Grant` allowance; invariant to owner wallet balances.
public struct TaskAllowanceStatusDTO: Codable, Equatable, Sendable {
    public enum AllowanceCheck: String, Codable, Equatable, Sendable {
        case sufficient
        case insufficient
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
        grantID: UUID,
        jobID: UUID,
        authorizedAllowanceMicroUSD: UInt64,
        reservedMicroUSD: UInt64,
        observedSpentMicroUSD: UInt64,
        ambiguousHeldMicroUSD: UInt64,
        nextQuoteMicroUSD: UInt64,
        itemsCompleted: Int,
        itemsRemaining: Int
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
        case directPeer = "direct_peer"
        case colonyPool = "colony_pool"
    }

    public enum ConfidentialityClass: String, Codable, Equatable, Hashable, Sendable {
        case plaintextWorker = "plaintext_worker"
        case verifiedTEE = "verified_tee"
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
        kind: Kind,
        service: String,
        peerID: String? = nil,
        sellerAddress: String? = nil,
        poolURL: String? = nil,
        displayName: String,
        region: String? = nil,
        confidentiality: ConfidentialityClass = .plaintextWorker,
        metadataObservers: [String]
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

    public var routeString: String {
        guard kind == .directPeer, let peerID, !peerID.isEmpty else { return service }
        return "\(peerID)@\(service)"
    }

    public static func fromOffering(_ offering: AntseedMarket.Offering) -> AntseedRecipient {
        let trimmed = offering.sellerName.trimmingCharacters(in: .whitespacesAndNewlines)
        let shown = trimmed.isEmpty ? offering.sellerAddress : trimmed
        return AntseedRecipient(
            kind: .directPeer,
            service: offering.service,
            peerID: offering.peerId,
            sellerAddress: offering.sellerAddress,
            displayName: shown,
            region: offering.region,
            confidentiality: .plaintextWorker,
            metadataObservers: [
                "Serving worker (\(shown)) decrypts and reads plaintext prompt",
                "Antseed P2P discovery & Base L2 settlement channel observers",
            ]
        )
    }

    public static func fromColonyPool(poolURL: String, service: String, displayName: String) -> AntseedRecipient {
        let normalized = ColonyPlan.normalizedPoolURL(poolURL)
        return AntseedRecipient(
            kind: .colonyPool,
            service: service,
            poolURL: normalized,
            displayName: displayName,
            confidentiality: .plaintextWorker,
            metadataObservers: [
                "Colony pool operator (\(normalized)) observes routing, timing, and usage accounting metadata",
                "Assigned Colony worker decrypts and reads plaintext prompt",
            ]
        )
    }
}

/// Human-approved recipient boundary. Failover is strictly restricted to `permittedFailover`
/// so Cloak never silently sends a prompt to an unapproved reader.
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

    /// Selects the next eligible recipient strictly within `primary + permittedFailover`.
    /// Rejects wash-flagged sellers and peers whose pinned `sellerAddress` drifted.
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

/// Non-eager static operation metadata mirroring `CloakControl.OperationDescriptor`.
public struct AntseedOperationSpec: Codable, Equatable, Sendable {
    public enum EffectClass: String, Codable, Equatable, Sendable {
        case observe, draft, operate, propose
    }

    public enum NetworkRequirement: String, Codable, Equatable, Sendable {
        case none, outboundHTTPS, externalSubprocess, valueMovingProposalOnly
    }

    public let opID: String
    public let domain: String
    public let effectClass: EffectClass
    public let networkRequirement: NetworkRequirement
    public let remoteSafe: Bool
    public let ownerAuthRequired: Bool
    public let disclosureScanRequired: Bool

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

    public static let staticDescriptors: [AntseedOperationSpec] = [
        .init(opID: "antseed.health", domain: "antseed", effectClass: .observe, networkRequirement: .none, remoteSafe: true, ownerAuthRequired: false, disclosureScanRequired: false),
        .init(opID: "antseed.market_search", domain: "antseed", effectClass: .observe, networkRequirement: .outboundHTTPS, remoteSafe: true, ownerAuthRequired: false, disclosureScanRequired: false),
        .init(opID: "antseed.job_status", domain: "antseed", effectClass: .observe, networkRequirement: .none, remoteSafe: true, ownerAuthRequired: false, disclosureScanRequired: false),
        .init(opID: "antseed.reserve_and_prepare_batch", domain: "antseed", effectClass: .operate, networkRequirement: .externalSubprocess, remoteSafe: false, ownerAuthRequired: false, disclosureScanRequired: true),
        .init(opID: "antseed.release_reservation", domain: "antseed", effectClass: .operate, networkRequirement: .none, remoteSafe: false, ownerAuthRequired: false, disclosureScanRequired: false),
        .init(opID: "antseed.propose_action", domain: "antseed", effectClass: .propose, networkRequirement: .valueMovingProposalOnly, remoteSafe: true, ownerAuthRequired: true, disclosureScanRequired: false),
    ]
}
