@testable import CloakAntseed
@testable import CloakControl
import Foundation
import Testing

private func costFailure(_ result: Result<Void, AntseedCostError>) -> AntseedCostError? {
    if case .failure(let err) = result { return err }
    return nil
}

private enum Stage5Fixtures {
    static let peerA = AntseedRecipient(
        kind: .directPeer,
        service: "qwen3.5-9b",
        peerID: "peer-aaa",
        sellerAddress: "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        displayName: "Peer A",
        region: "us-east",
        confidentiality: .plaintextWorker,
        metadataObservers: ["Serving worker (Peer A) decrypts plaintext prompt", "Base L2 settlement"]
    )

    static let peerB = AntseedRecipient(
        kind: .directPeer,
        service: "qwen3.5-9b",
        peerID: "peer-bbb",
        sellerAddress: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        displayName: "Peer B (Failover)",
        region: "eu-west",
        confidentiality: .plaintextWorker,
        metadataObservers: ["Serving worker (Peer B) decrypts plaintext prompt", "Base L2 settlement"]
    )

    static let peerUnapproved = AntseedRecipient(
        kind: .directPeer,
        service: "qwen3.5-9b",
        peerID: "peer-ccc",
        sellerAddress: "0xcccccccccccccccccccccccccccccccccccccccc",
        displayName: "Peer C (Unapproved)",
        confidentiality: .plaintextWorker,
        metadataObservers: ["Unapproved worker"]
    )

    static let colonyPool = AntseedRecipient.fromColonyPool(
        poolURL: "wss://colony.example.com:443/",
        service: "qwen3.5-9b",
        displayName: "Example Colony Pool"
    )

    static let privateCloudDirect = PolicySnapshot(
        policyEpoch: 4,
        dimensions: PolicyDimensions(
            securityProfile: "privateCloud",
            offlineSessionEnforced: false,
            torRunning: false,
            requireTorForWork: false
        )
    )

    static let preYieldSnapshot = AntseedPreYieldSnapshot(
        servingKind: .colony,
        originalGrantID: UUID(uuidString: "11111111-1111-1111-1111-111111111111")!,
        originalGrantDigest: "grant-digest-v1",
        targetConfigDigest: "colony-plan-digest-v1",
        workerIdentityDigest: "inode:12345:mtime:1700000000",
        preYieldPostureHash: privateCloudDirect.postureHash,
        wasRunningByOwner: true
    )

    static func makeProposal(
        posture: PolicySnapshot = privateCloudDirect,
        proposalHash: String = "prop-1",
        stateSnapshotHash: String = "state-1",
        costCeilingMicroUsd: UInt64 = 100_000,
        expiresAt: Date = Date().addingTimeInterval(600)
    ) -> WorkProposal {
        WorkProposal(
            principalId: UUID(uuidString: "22222222-2222-2222-2222-222222222222")!,
            opId: "antseed.reserve_and_prepare_batch",
            policyEpoch: posture.policyEpoch,
            postureHash: posture.postureHash,
            stateSnapshotHash: stateSnapshotHash,
            proposalHash: proposalHash,
            plainEnglishSummary: "Run bounded Antseed batch against permitted peers (plaintext worker).",
            exactEffect: "Send scrubbed items strictly to approved recipients within grant allowance.",
            reversibility: .compensatable,
            destinationLabel: "Peer A / Peer B",
            costCeilingMicroUsd: costCeilingMicroUsd,
            expiresAt: expiresAt
        )
    }

    static func makeHealthyResumeInput(
        explicitRelease: Bool = true,
        otherActiveReservationsCount: Int = 0,
        grantStillActive: Bool = true,
        currentGrantDigest: String? = "grant-digest-v1",
        agentPausedOrRevoked: Bool = false,
        posture: PolicySnapshot = privateCloudDirect,
        hostConditions: AntseedHostConditions = AntseedHostConditions(),
        currentTargetConfigDigest: String = "colony-plan-digest-v1",
        currentWorkerIdentityDigest: String? = "inode:12345:mtime:1700000000",
        servingRoleCurrentlyClear: Bool = true,
        hasVerifiedTorWrapper: Bool = false
    ) -> AntseedResumeEvaluationInput {
        AntseedResumeEvaluationInput(
            explicitRelease: explicitRelease,
            otherActiveReservationsCount: otherActiveReservationsCount,
            grantStillActive: grantStillActive,
            currentGrantDigest: currentGrantDigest,
            agentPausedOrRevoked: agentPausedOrRevoked,
            posture: posture,
            hostConditions: hostConditions,
            currentTargetConfigDigest: currentTargetConfigDigest,
            currentWorkerIdentityDigest: currentWorkerIdentityDigest,
            servingRoleCurrentlyClear: servingRoleCurrentlyClear,
            hasVerifiedTorWrapper: hasVerifiedTorWrapper
        )
    }

    static func makeJob(
        recipients: PermittedRecipientSet = PermittedRecipientSet(primary: [peerA], permittedFailover: [peerB]),
        itemCount: Int = 2,
        allowanceMicroUSD: UInt64 = 100_000,
        estimatedMicroUSD: UInt64 = 40_000
    ) -> AntseedBuildReserveBatchJob {
        let items = (0..<itemCount).map { idx in
            AntseedBatchItem(
                index: idx,
                sourcePath: "/approved/project/file-\(idx).swift",
                promptDigest: "sha256-item-\(idx)",
                estimatedMaxMicroUSD: 20_000
            )
        }
        return AntseedBuildReserveBatchJob(
            grantID: UUID(uuidString: "11111111-1111-1111-1111-111111111111")!,
            callerAppID: UUID(uuidString: "22222222-2222-2222-2222-222222222222")!,
            callerAppName: "Claude Code",
            recipients: recipients,
            items: items,
            authorizedAllowanceMicroUSD: allowanceMicroUSD,
            estimatedPreFlightMicroUSD: estimatedMicroUSD
        )
    }
}

// MARK: - 1. AntseedFinancialIsolationTests

@Suite("AntseedFinancialIsolationTests")
struct AntseedFinancialIsolationTests {
    @MainActor
    @Test("Plane A operational health strips all owner wallet, balance, stake, earnings, and gas oracles")
    func planeAStripsAllFinancialFieldsAndOracles() async throws {
        let sentinelAddress = "0xdeadbeef0000000000000000000000000000beef"
        let tool = Antseed.Tool(binary: URL(filePath: "/usr/local/bin/antseed"), version: "0.1.278", path: "/usr/local/bin")
        let commands: [String: String] = [
            "buyer identity list --json": #"[{"name":"default","address":"\#(sentinelAddress)"}]"#,
            "buyer balance --json": #"{"address":"\#(sentinelAddress)","walletUSDC":"987654.321","depositsAvailable":"111111.11","depositsReserved":"222222.22"}"#,
            "ants status --json": #"{"phase":"live","wallet":{"address":"\#(sentinelAddress)","ants":"555555000000000000000000","eth":"314159000000000000","totalActiveStake":"444444000000000000000000"},"rewards":{"total":"12345000000000000000"}}"#,
            "ants positions --json": #"{"positions":[{"id":7,"agentId":42,"amount":"444444000000000000000000","state":"active"}]}"#,
            "ants pools --json": #"{"pools":[{"agentId":42,"yourStake":"444444000000000000000000"}]}"#,
            "seller status --json": #"{"state":"running","earningsToday":"777.88","walletAddress":"\#(sentinelAddress)","health":{"running":true,"gas":{"depleted":true,"balanceEth":0.00012}}}"#,
        ]
        let marketJSON = #"{"status":"live","updatedAt":1760000000000,"totals":{"activePeers":1,"activeOfferings":1,"uniqueServices":1,"sellerCount":1},"sellers":[],"offerings":[]}"#
        let market = try JSONDecoder().decode(AntseedMarket.self, from: Data(marketJSON.utf8))
        let mode = AntseedMode(parts: AntseedMode.Parts(
            find: { .ready(tool) },
            run: { _, args, _ in .init(status: 0, stdout: commands[args.joined(separator: " ")] ?? "{}", stderr: "") },
            fetchMarket: { market }
        ))
        await mode.recheck()
        await mode.refreshBalance()
        await mode.refreshAnts()

        #expect(mode.balance?.walletUSDC == "987654.321")
        #expect(mode.ants?.wallet?.totalActiveStake == "444444000000000000000000")

        let dto = AntseedOperationalHealthDTO.project(mode: mode, yieldState: .yieldedHeld, activeDeviceReservation: true)
        let data = try JSONEncoder().encode(dto)
        let json = String(decoding: data, as: UTF8.self).lowercased()

        for forbiddenValue in [sentinelAddress, "987654", "111111", "222222", "555555", "314159", "444444", "777.88"] {
            #expect(!json.contains(forbiddenValue))
        }
        for forbiddenKey in ["wallet", "usdc", "deposit", "stake", "earning", "allowancecheck", "gasstatus", "balanceeth", "colonyestimate"] {
            #expect(!json.contains(forbiddenKey))
        }
        #expect(dto.toolInstalled == true)
        #expect(dto.toolVersion == "0.1.278")
        #expect(dto.servingYieldState == .yieldedHeld)
        #expect(dto.activeDeviceReservation == true)
    }

    @MainActor
    @Test("Plane A projection handles nil AntseedMode non-eagerly")
    func planeANonEagerWhenNil() {
        let dto = AntseedOperationalHealthDTO.project(mode: nil)
        #expect(dto.toolInstalled == false)
        #expect(dto.buyerState == "uninitialized")
        #expect(dto.sellerState == "uninitialized")
        #expect(dto.colonyPhase == "idle")
    }

    @Test("Plane B allowanceCheck depends solely on Grant remaining allowance and is invariant to owner wallet balance")
    func planeBAllowanceCheckInvariantToOwnerWallet() throws {
        let grantID = UUID()
        let jobID = UUID()
        let sufficient = TaskAllowanceStatusDTO(
            grantID: grantID, jobID: jobID, authorizedAllowanceMicroUSD: 500_000,
            reservedMicroUSD: 0, observedSpentMicroUSD: 350_000, ambiguousHeldMicroUSD: 0,
            nextQuoteMicroUSD: 100_000, itemsCompleted: 3, itemsRemaining: 2
        )
        #expect(sufficient.remainingAllowanceMicroUSD == 150_000)
        #expect(sufficient.allowanceCheck == .sufficient)

        let insufficient = TaskAllowanceStatusDTO(
            grantID: grantID, jobID: jobID, authorizedAllowanceMicroUSD: 500_000,
            reservedMicroUSD: 0, observedSpentMicroUSD: 350_000, ambiguousHeldMicroUSD: 100_000,
            nextQuoteMicroUSD: 100_000, itemsCompleted: 3, itemsRemaining: 2
        )
        #expect(insufficient.remainingAllowanceMicroUSD == 50_000)
        #expect(insufficient.allowanceCheck == .insufficient)

        let overflowed = TaskAllowanceStatusDTO(
            grantID: grantID, jobID: jobID, authorizedAllowanceMicroUSD: 500_000,
            reservedMicroUSD: UInt64.max, observedSpentMicroUSD: 10, ambiguousHeldMicroUSD: 10,
            nextQuoteMicroUSD: 1, itemsCompleted: 0, itemsRemaining: 1
        )
        #expect(overflowed.remainingAllowanceMicroUSD == 0)
        #expect(overflowed.allowanceCheck == .insufficient)

        let json = String(decoding: try JSONEncoder().encode(sufficient), as: UTF8.self).lowercased()
        #expect(!json.contains("wallet"))
        #expect(!json.contains("gasstatus"))
    }
}

// MARK: - 2. AntseedPostureImmutabilityTests

@Suite("AntseedPostureImmutabilityTests")
struct AntseedPostureImmutabilityTests {
    @Test("Canonical OperationDescriptor catalog exposes zero posture-mutating verbs and blocks hard-blocked scopes")
    func staticDescriptorsNeverMutatePosture() {
        let descriptors = AntseedCapabilityProvider.staticDescriptors
        #expect(descriptors.count == 6)
        for op in descriptors {
            #expect(!AntseedCapabilityProvider.isForbiddenPostureMutation(op.opId))
            #expect(op.requiredScopes.allSatisfy { !$0.isHardBlocked })
        }
        #expect(AntseedCapabilityProvider.isForbiddenPostureMutation("antseed.set_security_profile"))
        #expect(AntseedCapabilityProvider.isForbiddenPostureMutation("cloak.toggle_offline_session"))
        #expect(AntseedCapabilityProvider.isForbiddenPostureMutation("cloak.toggle_tor"))
        #expect(AntseedCapabilityProvider.isForbiddenPostureMutation("cloak.modify_security_posture"))

        let release = descriptors.first { $0.opId == "antseed.release_reservation" }
        #expect(release?.networkRequirement == NetworkRequirement.none)
        let propose = descriptors.first { $0.opId == "antseed.propose_action" }
        #expect(propose?.ownerAuthRequired == true)
        #expect(propose?.riskTier == .tier3CustodyOrIrreversible)
    }

    @Test("Canonical PolicySnapshot fails closed on Offline Session and LocalOnly")
    func offlineAndLocalOnlyFailClosed() {
        let localOnly = PolicySnapshot(dimensions: PolicyDimensions(securityProfile: "localOnly"))
        #expect(localOnly.evaluateAntseedAntscanAccess() == .failure(.localOnlyProfile))
        #expect(localOnly.evaluateAntseedSubprocessAccess() == .failure(.localOnlyProfile))

        let offlinePrivate = PolicySnapshot(
            dimensions: PolicyDimensions(securityProfile: "privateCloud", offlineSessionEnforced: true, requireTorForWork: false)
        )
        #expect(offlinePrivate.evaluateAntseedAntscanAccess() == .failure(.offlineSessionEnforced))
        #expect(offlinePrivate.evaluateAntseedSubprocessAccess() == .failure(.offlineSessionEnforced))
    }

    @Test("AntseedCapabilityProvider enforces full lattice authority, proposal arg/state/principal/project binding, and 17-dim PolicySnapshot hash")
    func capabilityProviderEnforcesPostureScopesAndProposals() async throws {
        let provider = AntseedCapabilityProvider()
        let principal = AgentPrincipal(kind: .localApp, label: "Claude Code")
        let otherPrincipal = AgentPrincipal(kind: .localApp, label: "Codex")
        let tempDir = FileManager.default.temporaryDirectory
        let localOnlyPolicy = PolicySnapshot(dimensions: PolicyDimensions(securityProfile: "localOnly"))
        let releaseGrant = AgentGrant(principalId: principal.principalId, scopes: [.reserveDevice])

        // 0. PolicySnapshot default hash binds all 17 dimensions (distinct dimensions never collide).
        let dimsA = PolicyDimensions(securityProfile: "privateCloud", requireTorForWork: false)
        var dimsB = dimsA
        dimsB.appsPaused = true
        var dimsC = dimsA
        dimsC.servingEnabled = true
        var dimsD = dimsA
        dimsD.spendDailyRemainingMicroUsd = 500_000
        let snapA = PolicySnapshot(policyEpoch: 1, dimensions: dimsA)
        let snapB = PolicySnapshot(policyEpoch: 1, dimensions: dimsB)
        let snapC = PolicySnapshot(policyEpoch: 1, dimensions: dimsC)
        let snapD = PolicySnapshot(policyEpoch: 1, dimensions: dimsD)
        #expect(snapA.postureHash.hasPrefix("preview-sha256:"))
        #expect(!snapA.isAuthoritativeHash)
        #expect(throws: PersonalAgentHomeError.self) {
            _ = try snapA.requireAuthoritativeHash()
        }
        let authSnap = PolicySnapshot(policyEpoch: 1, postureHash: "sha256:" + String(repeating: "a", count: 64), dimensions: dimsA)
        #expect(authSnap.isAuthoritativeHash)
        #expect((try? authSnap.requireAuthoritativeHash().rawValue) == authSnap.postureHash)
        let v3Binding = ApprovalBindingV3(
            approvalId: UUID(),
            operationKind: "cloak_pack_save_handoff",
            stage: .finalPublish,
            destination: "Pack Private Handoffs/notes.md",
            artifactOrArgsSha256: "sha256:" + String(repeating: "b", count: 64),
            maxCostMicroUsd: 0,
            currency: "NONE",
            expiresAtRfc3339: "2099-01-01T00:00:00Z",
            policyEpoch: 1,
            postureHash: authSnap.postureHash,
            challengeNonce: "nonce-1",
            approvingPrincipalId: principal.principalId,
            approvingDeviceId: "local-desktop"
        )
        let boundProp = WorkProposal(
            principalId: principal.principalId,
            opId: "cloak_pack_save_handoff",
            policyEpoch: 1,
            postureHash: authSnap.postureHash,
            stateSnapshotHash: "sha256:" + String(repeating: "c", count: 64),
            proposalHash: "sha256:" + String(repeating: "d", count: 64),
            plainEnglishSummary: "Save notes",
            exactEffect: "Save file",
            reversibility: .locallyReversible,
            destinationLabel: "Pack Private Handoffs/notes.md",
            costCeilingMicroUsd: 0,
            expiresAt: Date().addingTimeInterval(300),
            approvalBindingV3: v3Binding
        )
        #expect((try? boundProp.validateBindingV3ForApproval(livePolicy: authSnap, expectedStage: .finalPublish)) != nil)
        #expect(throws: PersonalAgentHomeError.self) {
            try boundProp.validateBindingV3ForApproval(livePolicy: authSnap, expectedStage: .claimOrFund)
        }
        #expect(throws: PersonalAgentHomeError.self) {
            try boundProp.validateBindingV3ForApproval(livePolicy: snapA, expectedStage: .finalPublish)
        }
        let legacyPreV3Prop = WorkProposal(
            principalId: principal.principalId,
            opId: "cloak_pack_save_handoff",
            policyEpoch: 1,
            postureHash: authSnap.postureHash,
            stateSnapshotHash: "sha256:" + String(repeating: "c", count: 64),
            proposalHash: "sha256:" + String(repeating: "d", count: 64),
            plainEnglishSummary: "Legacy pre-V3 handoff",
            exactEffect: "Save file",
            reversibility: .locallyReversible,
            destinationLabel: "Pack Private Handoffs/legacy.md",
            costCeilingMicroUsd: 0,
            expiresAt: Date().addingTimeInterval(300),
            approvalBindingV3: nil
        )
        #expect(legacyPreV3Prop.isLegacyPreV3Proposal)
        #expect(throws: PersonalAgentHomeError.self) {
            try legacyPreV3Prop.validateBindingV3ForApproval(livePolicy: authSnap, expectedStage: .finalPublish)
        }
        #expect(Set([snapA.postureHash, snapB.postureHash, snapC.postureHash, snapD.postureHash]).count == 4)

        // 1. Local teardown (`networkRequirement == .none`) succeeds under LocalOnly and even when appsPaused == true.
        let pausedPolicy = PolicySnapshot(policyEpoch: 2, dimensions: PolicyDimensions(securityProfile: "localOnly", appsPaused: true))
        let pausedCtx = CapabilityContext(principal: principal, policy: pausedPolicy, grant: releaseGrant, dataDir: tempDir)
        let releaseProp = try await provider.rehearse(opId: "antseed.release_reservation", argumentsJSON: Data("{}".utf8), context: pausedCtx)
        #expect(releaseProp.proposalHash.hasPrefix("sha256:"))

        // Non-teardown op fails closed when appsPaused == true.
        let readGrant = AgentGrant(principalId: principal.principalId, scopes: [.readProjects])
        let pausedHealthCtx = CapabilityContext(principal: principal, policy: pausedPolicy, grant: readGrant, dataDir: tempDir)
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.health", argumentsJSON: Data("{}".utf8), context: pausedHealthCtx)
        }

        // 2. Posture mutation, nil grant, Remote MCP under disallowed posture, grant.requireTor, and grant bounds all fail closed.
        let localCtx = CapabilityContext(principal: principal, policy: localOnlyPolicy, grant: releaseGrant, dataDir: tempDir)
        await #expect(throws: AntseedPostureBlock.postureMutationForbidden) {
            _ = try await provider.rehearse(opId: "antseed.set_security_profile", argumentsJSON: Data("{}".utf8), context: localCtx)
        }
        let ungrantedCtx = CapabilityContext(principal: principal, policy: localOnlyPolicy, grant: nil, dataDir: tempDir)
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.release_reservation", argumentsJSON: Data("{}".utf8), context: ungrantedCtx)
        }
        // Remote MCP lease MUST fail closed when allowsRemoteBridge == false, even for remoteSafe + .none op (`antseed.health`).
        let remotePrincipal = AgentPrincipal(kind: .remoteMcpLease, label: "Remote Agent")
        let remoteReadGrant = AgentGrant(principalId: remotePrincipal.principalId, scopes: [.readProjects])
        let remoteLocalOnlyCtx = CapabilityContext(principal: remotePrincipal, policy: localOnlyPolicy, grant: remoteReadGrant, dataDir: tempDir)
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.health", argumentsJSON: Data("{}".utf8), context: remoteLocalOnlyCtx)
        }
        let remoteWorkGrant = AgentGrant(principalId: remotePrincipal.principalId, scopes: [.operateWorkService, .reserveDevice])
        let remoteCloudCtx = CapabilityContext(principal: remotePrincipal, policy: Stage5Fixtures.privateCloudDirect, grant: remoteWorkGrant, dataDir: tempDir)
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.reserve_and_prepare_batch", argumentsJSON: Data("{}".utf8), context: remoteCloudCtx)
        }

        // grant.requireTor == true blocks clearnet externalAllowed ops and requires torRunning for market_search.
        var torGrant = AgentGrant(principalId: principal.principalId, scopes: [.readProjects, .operateWorkService, .reserveDevice])
        torGrant.requireTor = true
        let torGrantDirectCtx = CapabilityContext(principal: principal, policy: Stage5Fixtures.privateCloudDirect, grant: torGrant, dataDir: tempDir)
        await #expect(throws: AntseedPostureBlock.torUnsupportedForExternalAntseedCLI) {
            _ = try await provider.rehearse(opId: "antseed.reserve_and_prepare_batch", argumentsJSON: Data("{}".utf8), context: torGrantDirectCtx)
        }
        await #expect(throws: AntseedPostureBlock.torRequiredNotRunning) {
            _ = try await provider.rehearse(opId: "antseed.market_search", argumentsJSON: Data("{}".utf8), context: torGrantDirectCtx)
        }

        // Grant bounds: allowedOperations, remainingUses == 0, usedSteps >= maxSteps, and projectId mismatch all fail closed.
        var restrictedOpsGrant = AgentGrant(principalId: principal.principalId, scopes: [.readProjects])
        restrictedOpsGrant.allowedOperations = ["antseed.job_status"]
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.health", argumentsJSON: Data("{}".utf8), context: CapabilityContext(principal: principal, policy: Stage5Fixtures.privateCloudDirect, grant: restrictedOpsGrant, dataDir: tempDir))
        }
        var zeroUsesGrant = AgentGrant(principalId: principal.principalId, scopes: [.readProjects])
        zeroUsesGrant.remainingUses = 0
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.health", argumentsJSON: Data("{}".utf8), context: CapabilityContext(principal: principal, policy: Stage5Fixtures.privateCloudDirect, grant: zeroUsesGrant, dataDir: tempDir))
        }
        var maxedStepsGrant = AgentGrant(principalId: principal.principalId, scopes: [.readProjects])
        maxedStepsGrant.maxSteps = 4
        maxedStepsGrant.usedSteps = 4
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.health", argumentsJSON: Data("{}".utf8), context: CapabilityContext(principal: principal, policy: Stage5Fixtures.privateCloudDirect, grant: maxedStepsGrant, dataDir: tempDir))
        }
        let packA = ProjectContextPack(name: "Project A")
        var packB = ProjectContextPack(name: "Project B")
        packB.packSha256 = "sha256:pack-b-v1"
        let projectBoundGrant = AgentGrant(principalId: principal.principalId, projectId: packA.projectId, scopes: [.readProjects])
        await #expect(throws: Error.self) {
            _ = try await provider.rehearse(opId: "antseed.health", argumentsJSON: Data("{}".utf8), context: CapabilityContext(principal: principal, policy: Stage5Fixtures.privateCloudDirect, grant: projectBoundGrant, projectPack: packB, dataDir: tempDir))
        }

        // 3. Tier-2 external op requires exact matching argumentsJSON, approved status, live packSha256, and matching principal/project.
        let cloudPolicy = Stage5Fixtures.privateCloudDirect
        let workGrant = AgentGrant(principalId: principal.principalId, projectId: packB.projectId, scopes: [.operateWorkService, .reserveDevice])
        let cloudCtx = CapabilityContext(principal: principal, policy: cloudPolicy, grant: workGrant, projectPack: packB, dataDir: tempDir)
        let argsOK = Data("{\"n\":1}".utf8)
        let argsTampered = Data("{\"n\":999}".utf8)
        var batchProp = try await provider.rehearse(opId: "antseed.reserve_and_prepare_batch", argumentsJSON: argsOK, context: cloudCtx)
        let durableJob = DurableJob(principalId: principal.principalId, projectId: packB.projectId, opId: "antseed.reserve_and_prepare_batch", state: .running)

        // Unapproved proposal rejected.
        await #expect(throws: Error.self) {
            _ = try await provider.execute(job: durableJob, proposal: batchProp, argumentsJSON: argsOK, context: cloudCtx)
        }
        batchProp.status = .approved

        // Tampered argumentsJSON bait-and-switch rejected.
        await #expect(throws: Error.self) {
            _ = try await provider.execute(job: durableJob, proposal: batchProp, argumentsJSON: argsTampered, context: cloudCtx)
        }
        // Drifted ProjectContextPack packSha256 rejected (no tautology).
        var driftedPack = packB
        driftedPack.packSha256 = "sha256:pack-b-v2-mutated"
        let driftedCtx = CapabilityContext(principal: principal, policy: cloudPolicy, grant: workGrant, projectPack: driftedPack, dataDir: tempDir)
        await #expect(throws: Error.self) {
            _ = try await provider.execute(job: durableJob, proposal: batchProp, argumentsJSON: argsOK, context: driftedCtx)
        }
        // Cross-principal replay rejected.
        let otherGrant = AgentGrant(principalId: otherPrincipal.principalId, projectId: packB.projectId, scopes: [.operateWorkService, .reserveDevice])
        let otherCtx = CapabilityContext(principal: otherPrincipal, policy: cloudPolicy, grant: otherGrant, projectPack: packB, dataDir: tempDir)
        let otherJob = DurableJob(principalId: otherPrincipal.principalId, projectId: packB.projectId, opId: "antseed.reserve_and_prepare_batch", state: .running)
        await #expect(throws: Error.self) {
            _ = try await provider.execute(job: otherJob, proposal: batchProp, argumentsJSON: argsOK, context: otherCtx)
        }

        // Exact matching approved proposal succeeds.
        let result = try await provider.execute(job: durableJob, proposal: batchProp, argumentsJSON: argsOK, context: cloudCtx)
        #expect(result.job.jobId == durableJob.jobId)
    }
}

// MARK: - 3. AntseedTorBoundaryHonestyTests

@Suite("AntseedTorBoundaryHonestyTests")
struct AntseedTorBoundaryHonestyTests {
    @Test("AnonCloud and requireTorForWork fail closed on external Antseed subprocesses with zero clearnet bypass")
    func torOnlyFailsClosedOnExternalCLI() {
        let anonWithTor = PolicySnapshot(
            dimensions: PolicyDimensions(securityProfile: "anonCloud", offlineSessionEnforced: false, torRunning: true, requireTorForWork: false)
        )
        #expect(anonWithTor.evaluateAntseedAntscanAccess() == .success(.torSocks5))
        #expect(anonWithTor.evaluateAntseedSubprocessAccess() == .failure(.torUnsupportedForExternalAntseedCLI))

        let anonNoTor = PolicySnapshot(
            dimensions: PolicyDimensions(securityProfile: "anonCloud", offlineSessionEnforced: false, torRunning: false, requireTorForWork: false)
        )
        #expect(anonNoTor.evaluateAntseedAntscanAccess() == .failure(.torRequiredNotRunning))
        #expect(anonNoTor.evaluateAntseedSubprocessAccess() == .failure(.torUnsupportedForExternalAntseedCLI))

        let privateWithWorkTor = PolicySnapshot(
            dimensions: PolicyDimensions(securityProfile: "privateCloud", offlineSessionEnforced: false, torRunning: true, requireTorForWork: true)
        )
        #expect(privateWithWorkTor.evaluateAntseedAntscanAccess() == .success(.torSocks5))
        #expect(privateWithWorkTor.evaluateAntseedSubprocessAccess() == .failure(.torUnsupportedForExternalAntseedCLI))
        #expect(privateWithWorkTor.evaluateAntseedSubprocessAccess(hasVerifiedTorWrapper: true) == .success(.verifiedTorWrappedSubprocess))

        let privateTorMissing = PolicySnapshot(
            dimensions: PolicyDimensions(securityProfile: "privateCloud", offlineSessionEnforced: false, torRunning: false, requireTorForWork: true)
        )
        #expect(privateTorMissing.evaluateAntseedSubprocessAccess(hasVerifiedTorWrapper: true) == .failure(.torRequiredNotRunning))

        let direct = Stage5Fixtures.privateCloudDirect
        #expect(direct.evaluateAntseedAntscanAccess() == .success(.directPooledHTTPS))
        #expect(direct.evaluateAntseedSubprocessAccess() == .success(.directClearnetExternalCLI))
    }
}

// MARK: - 4. AntseedFailoverRecipientTests

@Suite("AntseedFailoverRecipientTests")
struct AntseedFailoverRecipientTests {
    @Test("Failover uses only previously permitted recipients and rejects wash-flagged or drifted sellers")
    func failoverRestrictedToPermittedSet() {
        let singleOnly = PermittedRecipientSet(primary: [Stage5Fixtures.peerA])
        #expect(singleOnly.nextPermittedCandidate(excluding: []) == Stage5Fixtures.peerA)
        #expect(singleOnly.nextPermittedCandidate(excluding: [Stage5Fixtures.peerA.canonicalKey]) == nil)
        #expect(!singleOnly.permits(Stage5Fixtures.peerB))
        #expect(!singleOnly.permits(Stage5Fixtures.peerUnapproved))

        let withFailover = PermittedRecipientSet(primary: [Stage5Fixtures.peerA], permittedFailover: [Stage5Fixtures.peerB])
        #expect(withFailover.isFailover(Stage5Fixtures.peerB) == true)
        #expect(withFailover.isFailover(Stage5Fixtures.peerA) == false)
        #expect(withFailover.nextPermittedCandidate(excluding: [Stage5Fixtures.peerA.canonicalKey]) == Stage5Fixtures.peerB)

        let blockedByWash = withFailover.nextPermittedCandidate(
            excluding: [Stage5Fixtures.peerA.canonicalKey],
            washFlaggedAddresses: [Stage5Fixtures.peerB.sellerAddress!]
        )
        #expect(blockedByWash == nil)

        let blockedByDrift = withFailover.nextPermittedCandidate(
            excluding: [Stage5Fixtures.peerA.canonicalKey],
            liveSellerAddressByPeerID: ["peer-bbb": "0x9999999999999999999999999999999999999999"]
        )
        #expect(blockedByDrift == nil)

        let poolDenied = PermittedRecipientSet(primary: [Stage5Fixtures.colonyPool], allowPoolWorkerRotation: false)
        #expect(!poolDenied.permits(Stage5Fixtures.colonyPool))
        let poolAllowed = PermittedRecipientSet(primary: [Stage5Fixtures.colonyPool], allowPoolWorkerRotation: true)
        #expect(poolAllowed.permits(Stage5Fixtures.colonyPool))
        #expect(Stage5Fixtures.colonyPool.confidentiality == .plaintextWorker)
        #expect(Stage5Fixtures.colonyPool.metadataObservers.count >= 2)
    }

    @Test("Job refuses unapproved recipient and halts cleanly on RecipientExhausted")
    func jobBlocksUnapprovedRecipientAndMarksExhausted() {
        var job = Stage5Fixtures.makeJob()
        let proposal = Stage5Fixtures.makeProposal()
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: false)

        let bad = job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerUnapproved, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000)
        if case .success = bad { Issue.record("Expected unapproved recipient to be rejected") }

        job.markRecipientExhausted(itemIndex: 0)
        #expect(job.state == .failed)
        #expect(job.items[0].status == .failed)
    }
}

// MARK: - 5. AntseedBuildReserveLifecycleTests

@Suite("AntseedBuildReserveLifecycleTests")
struct AntseedBuildReserveLifecycleTests {
    @Test("Flagship happy path pauses serving, executes batch, saves outputs, and resumes when all 6 predicates pass")
    func flagshipHappyPathAndSafeResume() throws {
        let t0 = Date(timeIntervalSince1970: 1_760_000_000)
        var job = Stage5Fixtures.makeJob(itemCount: 1)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot, createdAt: t0, ttlSeconds: 1800)
        #expect(job.yieldLease?.state == .drainingStop)
        job.confirmServingYielded()
        #expect(job.yieldLease?.state == .yieldedHeld)
        #expect(job.yieldLease?.toCanonicalLease().state == "yielded_held")

        let proposal = Stage5Fixtures.makeProposal(
            proposalHash: "prop-happy",
            stateSnapshotHash: "state-happy",
            expiresAt: t0.addingTimeInterval(600)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: true)
        #expect(job.state == .awaitingApproval)

        #expect(job.approveProposal(currentPosture: Stage5Fixtures.privateCloudDirect, currentStateSnapshotHash: "state-happy", now: t0.addingTimeInterval(60)) == true)
        #expect(job.state == .running)
        #expect(job.proposal?.status == .approved)

        let resID = try job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()
        job.recordItemSuccess(itemIndex: 0, reservationID: resID, recipient: Stage5Fixtures.peerA, outputText: "Summary OK", actualMicroUSD: 14_500, feeMicroUSD: 500, costSource: .reported)
        job.recordOutputsSaved(path: "/approved/inbox/results.md", sha256: "abc123")
        #expect(job.state == .completed)

        let outcome = job.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(outcome.shouldResumeServing == true)
        #expect(outcome.blockedReasons.isEmpty)
        #expect(job.yieldLease?.state == .resumed)
    }

    @Test("StopUnconfirmed denies Mac reservation and blocks resume")
    func stopUnconfirmedDeniesReservation() {
        var job = Stage5Fixtures.makeJob(itemCount: 1)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot)
        job.failServingStopUnconfirmed()
        #expect(job.state == .stopUnconfirmed)
        #expect(job.yieldLease?.state == .stopUnconfirmed)

        let outcome = job.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(outcome.shouldResumeServing == false)
        #expect(outcome.blockedReasons.contains(.servingProcessConflict))
    }

    @Test("Watchdog P2: DeviceReservation TTL expiry clears stale lock into ResumeBlocked(.reservationTimedOut)")
    func ttlExpiryNeverAutoRestartsServing() {
        let t0 = Date(timeIntervalSince1970: 1_760_000_000)
        var job = Stage5Fixtures.makeJob(itemCount: 1)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot, createdAt: t0, ttlSeconds: 600)
        job.confirmServingYielded()

        #expect(job.expireReservationTTLIfNeeded(now: t0.addingTimeInterval(599)) == false)
        #expect(job.yieldLease?.state == .yieldedHeld)

        #expect(job.expireReservationTTLIfNeeded(now: t0.addingTimeInterval(600)) == true)
        #expect(job.yieldLease?.state == .resumeBlocked)
        #expect(job.yieldLease?.blockedReasons == [.reservationTimedOut])

        let late = job.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(late.shouldResumeServing == false)
        #expect(late.blockedReasons.contains(.reservationTimedOut))
    }

    @Test("Canonical WorkProposal auto-invalidates on posture, state, or expiry drift")
    func proposalInvalidatesOnDrift() {
        let t0 = Date(timeIntervalSince1970: 1_760_000_000)
        var job = Stage5Fixtures.makeJob(itemCount: 1)
        let proposal = Stage5Fixtures.makeProposal(
            proposalHash: "prop-drift",
            stateSnapshotHash: "state-v1",
            expiresAt: t0.addingTimeInterval(300)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: true)
        let driftedPosture = PolicySnapshot(
            policyEpoch: 5,
            dimensions: PolicyDimensions(securityProfile: "privateCloud", requireTorForWork: true)
        )
        #expect(job.approveProposal(currentPosture: driftedPosture, currentStateSnapshotHash: "state-v1", now: t0.addingTimeInterval(10)) == false)
        #expect(job.state == .cancelled)
        #expect(job.proposal?.status == .stale)
    }

    @Test("Every individual Resume Predicate blocks serving resume cleanly (including Darkbloom & local MLX mutual exclusion)")
    func eachResumePredicateIndependentlyBlocks() {
        let cases: [(AntseedResumeBlockReason, (inout AntseedBuildReserveBatchJob) -> AntseedResumeEvaluationInput)] = [
            (.competingReservationActive, { _ in Stage5Fixtures.makeHealthyResumeInput(otherActiveReservationsCount: 1) }),
            (.ownerCancelledDuringYield, { job in
                job.recordOwnerManualServingStop()
                return Stage5Fixtures.makeHealthyResumeInput()
            }),
            (.grantRevokedOrExpired, { _ in Stage5Fixtures.makeHealthyResumeInput(grantStillActive: false) }),
            (.grantDigestChanged, { _ in Stage5Fixtures.makeHealthyResumeInput(currentGrantDigest: "grant-digest-v2") }),
            (.agentPausedOrRevoked, { _ in Stage5Fixtures.makeHealthyResumeInput(agentPausedOrRevoked: true) }),
            (.postureOfflineOrLocalOnly, { _ in
                Stage5Fixtures.makeHealthyResumeInput(posture: PolicySnapshot(dimensions: PolicyDimensions(securityProfile: "localOnly")))
            }),
            (.postureTorUnsupported, { _ in
                Stage5Fixtures.makeHealthyResumeInput(posture: PolicySnapshot(dimensions: PolicyDimensions(securityProfile: "anonCloud", torRunning: true)))
            }),
            (.hostOnBattery, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(onBattery: true, pauseOnBattery: true))
            }),
            (.hostLowPowerMode, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(lowPowerMode: true))
            }),
            (.hostHighThermal, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(thermalSeriousOrCritical: true, pauseOnHighThermal: true))
            }),
            (.hostQuietHours, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(inQuietHours: true))
            }),
            (.hostInsufficientRAM, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(ramHeadroomSufficient: false))
            }),
            (.competingDarkbloomServing, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(darkbloomServingActive: true))
            }),
            (.competingLocalMLXOrTraining, { _ in
                Stage5Fixtures.makeHealthyResumeInput(hostConditions: AntseedHostConditions(localInferenceOrTrainingActive: true))
            }),
            (.servingTargetIntegrityChanged, { _ in
                Stage5Fixtures.makeHealthyResumeInput(currentWorkerIdentityDigest: "inode:99999:mtime:1700000999")
            }),
            (.servingProcessConflict, { _ in
                Stage5Fixtures.makeHealthyResumeInput(servingRoleCurrentlyClear: false)
            }),
        ]

        for (expectedReason, configure) in cases {
            var job = Stage5Fixtures.makeJob(itemCount: 1)
            job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot)
            job.confirmServingYielded()
            let input = configure(&job)
            let outcome = job.releaseBuildReservation(input: input)
            #expect(outcome.shouldResumeServing == false)
            #expect(outcome.blockedReasons.contains(expectedReason))
            #expect(job.yieldLease?.state == .resumeBlocked)
        }
    }
}

// MARK: - 6. AntseedSleepRestartReconciliationTests

@Suite("AntseedSleepRestartReconciliationTests")
struct AntseedSleepRestartReconciliationTests {
    @Test("Sleep marks open reservations ambiguous; wake re-checks posture, grant, and clock rollback")
    func sleepAndWakeReconciliation() throws {
        var job = Stage5Fixtures.makeJob(itemCount: 2)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot)
        job.confirmServingYielded()
        let proposal = Stage5Fixtures.makeProposal(proposalHash: "p-sleep", stateSnapshotHash: "s-sleep")
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: false)

        _ = try job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()
        job.handleMacWillSleep()

        #expect(job.state == .suspendedOnSleep)
        #expect(job.items[0].status == .ambiguous)
        #expect(job.costTracker.ambiguousHeldMicroUSD == 20_000)
        #expect(job.yieldLease?.sleptDuringYield == true)

        var jobHappyWake = job
        let stateAfterHappyWake = jobHappyWake.handleMacDidWake(posture: Stage5Fixtures.privateCloudDirect, grantStillActive: true)
        #expect(stateAfterHappyWake == .running)
        #expect(jobHappyWake.items[0].status == .ambiguous)
        #expect(jobHappyWake.items[1].status == .pending)

        var jobExpiredGrant = job
        #expect(jobExpiredGrant.handleMacDidWake(posture: Stage5Fixtures.privateCloudDirect, grantStillActive: false) == .stopped)

        var jobClockRollback = job
        #expect(jobClockRollback.handleMacDidWake(posture: Stage5Fixtures.privateCloudDirect, grantStillActive: true, clockRollbackDetected: true) == .stopped)
    }

    @Test("Crash & reopen round-trips through canonical Rust agent_home DurableJob journal and blocks silent resume")
    func crashRestartCheckpointRoundTripWithRustAgentHome() async throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "antseed-stage5-journal-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let livePolicy = try await PersonalAgentHomeClient.observePolicy(
            dataDir: dir.path,
            dimensions: PolicyDimensions(securityProfile: "privateCloud", offlineSessionEnforced: false, torRunning: false, requireTorForWork: false)
        )
        var job = Stage5Fixtures.makeJob(itemCount: 2)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot)
        job.confirmServingYielded()
        let proposal = Stage5Fixtures.makeProposal(posture: livePolicy, proposalHash: "p-crash", stateSnapshotHash: "s-crash")
        _ = job.completePreFlight(posture: livePolicy, disclosureClean: true, proposal: proposal, needsHumanApproval: false)

        let r0 = try job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: livePolicy, maxMicroUSD: 20_000).get()
        job.recordItemSuccess(itemIndex: 0, reservationID: r0, recipient: Stage5Fixtures.peerA, outputText: "Done 0", actualMicroUSD: 11_000, costSource: .reported)
        _ = try job.reserveAttempt(itemIndex: 1, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: livePolicy, maxMicroUSD: 20_000).get()

        let durable = try job.toDurableJob()
        let persisted = try await PersonalAgentHomeClient.upsertJob(dataDir: dir.path, job: durable)
        #expect(persisted.jobId == job.jobID)
        var recovered = try AntseedBuildReserveBatchJob.fromDurableJob(persisted)
        #expect(recovered == job)

        recovered.reconcileAfterAppRestart()
        #expect(recovered.state == .reconciling)
        #expect(recovered.items[0].status == .completed)
        #expect(recovered.items[1].status == .ambiguous)
        #expect(recovered.yieldLease?.state == .resumeBlocked)
        #expect(recovered.yieldLease?.blockedReasons == [.appRestartedRequiresOwnerReview])

        // Releasing after crash MUST NOT auto-start serving.
        let resume = recovered.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput(posture: livePolicy))
        #expect(resume.shouldResumeServing == false)
        #expect(resume.blockedReasons.contains(.appRestartedRequiresOwnerReview))
    }

    @Test("Watchdog P2s: graceful quit marks open items ambiguous, unconfirmed drain / unowned serving blocks resume, and recordItemSuccess checks settle & failover status")
    func watchdogP2RegressionsHold() throws {
        // 1. handleGracefulQuit marks open pending items as .ambiguous.
        var quitJob = Stage5Fixtures.makeJob(itemCount: 2)
        let prop = Stage5Fixtures.makeProposal()
        _ = quitJob.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: prop, needsHumanApproval: false)
        _ = try quitJob.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()
        quitJob.handleGracefulQuit()
        #expect(quitJob.items[0].status == .ambiguous)
        #expect(quitJob.items[1].status == .pending)

        // 2. recordItemSuccess rejects invalid reservationID without marking item completed,
        //    and classifies failover retry success as .settledRetryOrFailover.
        var settleJob = Stage5Fixtures.makeJob(itemCount: 1)
        _ = settleJob.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: prop, needsHumanApproval: false)
        let unknownID = UUID()
        let badSettle = settleJob.recordItemSuccess(
            itemIndex: 0, reservationID: unknownID, recipient: Stage5Fixtures.peerA,
            outputText: "Should not apply", actualMicroUSD: 5_000, costSource: .reported
        )
        #expect(costFailure(badSettle) == .reservationNotFound(unknownID))
        #expect(settleJob.items[0].status == .pending)

        let failoverRes = try settleJob.reserveAttempt(itemIndex: 0, attemptIndex: 1, recipient: Stage5Fixtures.peerB, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()
        try settleJob.recordItemSuccess(
            itemIndex: 0, reservationID: failoverRes, recipient: Stage5Fixtures.peerB,
            outputText: "Recovered on failover", actualMicroUSD: 15_000, costSource: .reported
        ).get()
        #expect(settleJob.items[0].status == .completed)
        #expect(settleJob.costTracker.summary().observedRetryFailoverMicroUSD == 15_000)
        #expect(settleJob.costTracker.summary().observedPrimaryMicroUSD == 0)

        // 3. evaluateConditionalResume blocks when still .drainingStop OR !wasRunningByOwner.
        var drainingJob = Stage5Fixtures.makeJob(itemCount: 1)
        drainingJob.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot)
        let drainingOut = drainingJob.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(!drainingOut.shouldResumeServing)
        #expect(drainingOut.blockedReasons.contains(.servingProcessConflict))

        let unownedSnap = AntseedPreYieldSnapshot(
            servingKind: .colony,
            targetConfigDigest: "colony-plan-digest-v1",
            preYieldPostureHash: Stage5Fixtures.privateCloudDirect.postureHash,
            wasRunningByOwner: false
        )
        var unownedJob = Stage5Fixtures.makeJob(itemCount: 1)
        unownedJob.beginYieldingServing(snapshot: unownedSnap)
        unownedJob.confirmServingYielded()
        let unownedOut = unownedJob.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(!unownedOut.shouldResumeServing)
        #expect(unownedOut.blockedReasons.contains(.servingNotOwnedBeforeYield))
    }
}

// MARK: - 7. AntseedObservedCostAccountingTests

@Suite("AntseedObservedCostAccountingTests")
struct AntseedObservedCostAccountingTests {
    @Test("Observed end-to-end cost rollup tracks primary, retries, failovers, fees, unknown, ambiguous, and idempotency")
    func observedCostAccountingEndToEnd() throws {
        var tracker = AntseedBatchCostTracker(
            authorizedAllowanceMicroUSD: 100_000,
            estimatedPreFlightMicroUSD: 35_000
        )
        tracker.addFeeNote("Base channel open/close gas paid separately in ETH")

        let r1 = try tracker.reserve(
            idempotencyKey: "job:0:0", itemIndex: 0, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        ).get()
        let dup = tracker.reserve(
            idempotencyKey: "job:0:0", itemIndex: 0, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        )
        #expect(dup == .failure(.duplicateInFlight(idempotencyKey: "job:0:0")))
        try tracker.settle(reservationID: r1, actualMicroUSD: 12_000, feeMicroUSD: 500, costSource: .reported, isPrimarySuccess: true).get()
        #expect(costFailure(tracker.settle(reservationID: r1, actualMicroUSD: 12_000, costSource: .reported, isPrimarySuccess: true)) == .reservationAlreadyFinalized(r1))

        let r2 = try tracker.reserve(
            idempotencyKey: "job:1:0", itemIndex: 1, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.settle(reservationID: r2, actualMicroUSD: 8_000, feeMicroUSD: 0, costSource: .estimated, isPrimarySuccess: true).get()

        let r3 = try tracker.reserve(
            idempotencyKey: "job:2:0", itemIndex: 2, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.settle(reservationID: r3, actualMicroUSD: 4_000, feeMicroUSD: 200, costSource: .reported, isPrimarySuccess: false, note: "Truncated stream").get()

        let r4 = try tracker.reserve(
            idempotencyKey: "job:2:1", itemIndex: 2, attemptIndex: 1, isFailover: true,
            recipient: Stage5Fixtures.peerB, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.settle(reservationID: r4, actualMicroUSD: nil, feeMicroUSD: 300, costSource: .unknown, isPrimarySuccess: false, note: "Provider omitted usage").get()

        let r5 = try tracker.reserve(
            idempotencyKey: "job:3:0", itemIndex: 3, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerUnapproved, transport: .directClearnetExternalCLI, maxMicroUSD: 10_000
        ).get()
        try tracker.releaseNoCharge(reservationID: r5, reason: "Pre-dispatch validation failed").get()

        let r6 = try tracker.reserve(
            idempotencyKey: "job:4:0", itemIndex: 4, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        ).get()
        try tracker.markAmbiguous(reservationID: r6, reason: "Mac entered sleep").get()

        let summary = tracker.summary()
        #expect(summary.estimatedPreFlightMicroUSD == 35_000)
        #expect(summary.observedPrimaryMicroUSD == 20_000)
        #expect(summary.observedRetryFailoverMicroUSD == 19_000)
        #expect(summary.observedFeesMicroUSD == 1_000)
        #expect(summary.observedEndToEndMicroUSD == 40_000)
        #expect(summary.deltaVsEstimateMicroUSD == 5_000)
        #expect(summary.ambiguousHeldMicroUSD == 20_000)
        #expect(summary.reportedCount == 2)
        #expect(summary.estimatedCount == 1)
        #expect(summary.unknownCount == 1)
        #expect(summary.ambiguousCount == 1)
        #expect(summary.attemptsTotal == 6)
        #expect(summary.retriesCount == 1)
        #expect(summary.failoversCount == 1)
        #expect(summary.feeNotes == ["Base channel open/close gas paid separately in ETH"])

        #expect(tracker.remainingAllowanceMicroUSD == 40_000)
        let tooBig = tracker.reserve(
            idempotencyKey: "job:5:0", itemIndex: 5, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 40_001
        )
        #expect(tooBig == .failure(.allowanceExhausted(requestedMicroUSD: 40_001, remainingMicroUSD: 40_000)))
        #expect(tracker.actualRecipientsContacted() == [Stage5Fixtures.peerA, Stage5Fixtures.peerB])
    }

    @Test("Watchdog P1: finalized reservations reject markAmbiguous, releaseNoCharge, and duplicate reserve idempotency keys")
    func finalizedReservationsRejectCorruptingTransitionsAndDuplicateReserve() throws {
        var tracker = AntseedBatchCostTracker(
            authorizedAllowanceMicroUSD: 100_000,
            estimatedPreFlightMicroUSD: 30_000
        )

        let rPrimary = try tracker.reserve(
            idempotencyKey: "k-primary", itemIndex: 0, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 25_000
        ).get()
        try tracker.settle(reservationID: rPrimary, actualMicroUSD: 18_000, feeMicroUSD: 500, costSource: .reported, isPrimarySuccess: true).get()

        let rRetry = try tracker.reserve(
            idempotencyKey: "k-retry", itemIndex: 0, attemptIndex: 1, isFailover: true,
            recipient: Stage5Fixtures.peerB, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        ).get()
        try tracker.settle(reservationID: rRetry, actualMicroUSD: 9_000, feeMicroUSD: 250, costSource: .estimated, isPrimarySuccess: false).get()

        let rReleased = try tracker.reserve(
            idempotencyKey: "k-released", itemIndex: 1, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.releaseNoCharge(reservationID: rReleased, reason: "Pre-dispatch fail").get()

        let expectedRemaining: UInt64 = 100_000 - (18_000 + 500 + 9_000 + 250)
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining)

        for finalizedID in [rPrimary, rRetry, rReleased] {
            #expect(costFailure(tracker.releaseNoCharge(reservationID: finalizedID, reason: "Late release")) == .reservationAlreadyFinalized(finalizedID))
            #expect(costFailure(tracker.markAmbiguous(reservationID: finalizedID, reason: "Late sleep")) == .reservationAlreadyFinalized(finalizedID))
        }
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining)
        #expect(tracker.summary().observedEndToEndMicroUSD == 27_750)

        for (key, existingID) in [("k-primary", rPrimary), ("k-retry", rRetry), ("k-released", rReleased)] {
            let replay = tracker.reserve(
                idempotencyKey: key, itemIndex: 9, attemptIndex: 0, isFailover: false,
                recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 5_000
            )
            #expect(replay == .failure(.reservationAlreadyFinalized(existingID)))
        }

        let rAmb = try tracker.reserve(
            idempotencyKey: "k-amb", itemIndex: 2, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 10_000
        ).get()
        try tracker.markAmbiguous(reservationID: rAmb, reason: "Mac sleep").get()
        #expect(costFailure(tracker.markAmbiguous(reservationID: rAmb, reason: "Duplicate sleep")) == .reservationAlreadyFinalized(rAmb))
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining - 10_000)
        try tracker.releaseNoCharge(reservationID: rAmb, reason: "Gateway confirmed uncharged on wake").get()
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining)
        #expect(costFailure(tracker.releaseNoCharge(reservationID: rAmb, reason: "Duplicate release")) == .reservationAlreadyFinalized(rAmb))
    }
}
