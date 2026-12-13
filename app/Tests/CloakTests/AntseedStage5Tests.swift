@testable import CloakAntseed
import Foundation
import Testing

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

    static let privateCloudDirect = AntseedPostureSnapshot(
        policyEpoch: 4,
        securityProfile: .privateCloud,
        offlineSessionEnforced: false,
        tokenTor: false,
        torSocket: nil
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

    static func makeHealthyResumeInput(
        explicitRelease: Bool = true,
        otherActiveReservationsCount: Int = 0,
        grantStillActive: Bool = true,
        currentGrantDigest: String? = "grant-digest-v1",
        agentPausedOrRevoked: Bool = false,
        posture: AntseedPostureSnapshot = privateCloudDirect,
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
            "ants status --json": #"{"phase":"live","wallet":{"address":"\#(sentinelAddress)","ants":"555555000000000000000000","eth":"3141590000000000000","totalActiveStake":"444444000000000000000000"},"rewards":{"total":"12345000000000000000"}}"#,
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

        // Confirm owner financial state really is populated inside AntseedMode before projecting.
        #expect(mode.balance?.walletUSDC == "987654.321")
        #expect(mode.ants?.wallet?.totalActiveStake == "444444000000000000000000")

        let dto = AntseedOperationalHealthDTO.project(mode: mode, yieldState: .yieldedHeld, activeDeviceReservation: true)
        let data = try JSONEncoder().encode(dto)
        let json = String(decoding: data, as: UTF8.self).lowercased()

        // Sentinel values must never leak.
        for forbiddenValue in [sentinelAddress, "987654", "111111", "222222", "555555", "314159", "444444", "777.88"] {
            #expect(!json.contains(forbiddenValue))
        }
        // Forbidden keys / balance oracles (Watchdog P1) must never exist on Plane A.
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
        // Same grant allowance ($0.50), same spent ($0.35), next quote ($0.10) => sufficient regardless of owner wallet ($0 vs $1M).
        let sufficient = TaskAllowanceStatusDTO(
            grantID: grantID,
            jobID: jobID,
            authorizedAllowanceMicroUSD: 500_000,
            reservedMicroUSD: 0,
            observedSpentMicroUSD: 350_000,
            ambiguousHeldMicroUSD: 0,
            nextQuoteMicroUSD: 100_000,
            itemsCompleted: 3,
            itemsRemaining: 2
        )
        #expect(sufficient.remainingAllowanceMicroUSD == 150_000)
        #expect(sufficient.allowanceCheck == .sufficient)

        // When ambiguous held pushes remaining below next quote => insufficient.
        let insufficient = TaskAllowanceStatusDTO(
            grantID: grantID,
            jobID: jobID,
            authorizedAllowanceMicroUSD: 500_000,
            reservedMicroUSD: 0,
            observedSpentMicroUSD: 350_000,
            ambiguousHeldMicroUSD: 100_000,
            nextQuoteMicroUSD: 100_000,
            itemsCompleted: 3,
            itemsRemaining: 2
        )
        #expect(insufficient.remainingAllowanceMicroUSD == 50_000)
        #expect(insufficient.allowanceCheck == .insufficient)

        // Saturating overflow safety on extreme committed values.
        let overflowed = TaskAllowanceStatusDTO(
            grantID: grantID,
            jobID: jobID,
            authorizedAllowanceMicroUSD: 500_000,
            reservedMicroUSD: UInt64.max,
            observedSpentMicroUSD: 10,
            ambiguousHeldMicroUSD: 10,
            nextQuoteMicroUSD: 1,
            itemsCompleted: 0,
            itemsRemaining: 1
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
    @Test("Static operation descriptors expose zero posture-mutating verbs and allow local teardown")
    func staticDescriptorsNeverMutatePosture() {
        #expect(!AntseedOperationSpec.staticDescriptors.isEmpty)
        for op in AntseedOperationSpec.staticDescriptors {
            #expect(!AntseedOperationSpec.isForbiddenPostureMutation(op.opID))
        }
        #expect(AntseedOperationSpec.isForbiddenPostureMutation("antseed.set_security_profile"))
        #expect(AntseedOperationSpec.isForbiddenPostureMutation("cloak.toggle_offline_session"))
        #expect(AntseedOperationSpec.isForbiddenPostureMutation("cloak.toggle_tor"))
        #expect(AntseedOperationSpec.isForbiddenPostureMutation("cloak.modify_security_posture"))

        let release = AntseedOperationSpec.staticDescriptors.first { $0.opID == "antseed.release_reservation" }
        #expect(release?.networkRequirement == .none)
        let propose = AntseedOperationSpec.staticDescriptors.first { $0.opID == "antseed.propose_action" }
        #expect(propose?.ownerAuthRequired == true)
        #expect(propose?.effectClass == .propose)
    }

    @Test("Offline session and LocalOnly fail closed on network dispatch")
    func offlineAndLocalOnlyFailClosed() {
        let localOnly = AntseedPostureSnapshot(securityProfile: .localOnly)
        #expect(localOnly.evaluateAntscanAccess() == .failure(.localOnlyProfile))
        #expect(localOnly.evaluateExternalSubprocessAccess() == .failure(.localOnlyProfile))

        let offlinePrivate = AntseedPostureSnapshot(securityProfile: .privateCloud, offlineSessionEnforced: true)
        #expect(offlinePrivate.effectiveProfile == .localOnly)
        #expect(offlinePrivate.evaluateAntscanAccess() == .failure(.offlineSessionEnforced))
        #expect(offlinePrivate.evaluateExternalSubprocessAccess() == .failure(.offlineSessionEnforced))
    }
}

// MARK: - 3. AntseedTorBoundaryHonestyTests

@Suite("AntseedTorBoundaryHonestyTests")
struct AntseedTorBoundaryHonestyTests {
    @Test("AnonCloud and tokenTor fail closed on external Antseed subprocesses with zero clearnet bypass")
    func torOnlyFailsClosedOnExternalCLI() {
        // AnonCloud with Tor socket present: Antscan uses Tor SOCKS5, external CLI STILL fails closed.
        let anonWithTor = AntseedPostureSnapshot(
            securityProfile: .anonCloud,
            offlineSessionEnforced: false,
            tokenTor: false,
            torSocket: "/tmp/cloak-tor.sock"
        )
        #expect(anonWithTor.evaluateAntscanAccess() == .success(.torSocks5))
        #expect(anonWithTor.evaluateExternalSubprocessAccess() == .failure(.torUnsupportedForExternalAntseedCLI))

        // AnonCloud without Tor socket: both Antscan and external CLI fail closed.
        let anonNoTor = AntseedPostureSnapshot(securityProfile: .anonCloud, tokenTor: false, torSocket: nil)
        #expect(anonNoTor.evaluateAntscanAccess() == .failure(.torRequiredNotRunning))
        #expect(anonNoTor.evaluateExternalSubprocessAccess() == .failure(.torUnsupportedForExternalAntseedCLI))

        // PrivateCloud + tokenTor == true: external CLI fails closed with zero per-service clearnet exception.
        let privateWithTokenTor = AntseedPostureSnapshot(
            securityProfile: .privateCloud,
            tokenTor: true,
            torSocket: "/tmp/cloak-tor.sock"
        )
        #expect(privateWithTokenTor.evaluateAntscanAccess() == .success(.torSocks5))
        #expect(privateWithTokenTor.evaluateExternalSubprocessAccess() == .failure(.torUnsupportedForExternalAntseedCLI))

        // Future verified zero-escape Tor wrapper permits subprocess ONLY when Tor socket is live.
        #expect(privateWithTokenTor.evaluateExternalSubprocessAccess(hasVerifiedTorWrapper: true) == .success(.verifiedTorWrappedSubprocess))
        let privateTorMissing = AntseedPostureSnapshot(securityProfile: .privateCloud, tokenTor: true, torSocket: nil)
        #expect(privateTorMissing.evaluateExternalSubprocessAccess(hasVerifiedTorWrapper: true) == .failure(.torRequiredNotRunning))

        // PrivateCloud + tokenTor == false + not offline: clearnet permitted honestly.
        let direct = Stage5Fixtures.privateCloudDirect
        #expect(direct.evaluateAntscanAccess() == .success(.directPooledHTTPS))
        #expect(direct.evaluateExternalSubprocessAccess() == .success(.directClearnetExternalCLI))
    }
}

// MARK: - 4. AntseedFailoverRecipientTests

@Suite("AntseedFailoverRecipientTests")
struct AntseedFailoverRecipientTests {
    @Test("Failover uses only previously permitted recipients and rejects wash-flagged or drifted sellers")
    func failoverRestrictedToPermittedSet() {
        // Default permittedFailover is empty => zero silent failover.
        let singleOnly = PermittedRecipientSet(primary: [Stage5Fixtures.peerA])
        #expect(singleOnly.nextPermittedCandidate(excluding: []) == Stage5Fixtures.peerA)
        #expect(singleOnly.nextPermittedCandidate(excluding: [Stage5Fixtures.peerA.canonicalKey]) == nil)
        #expect(!singleOnly.permits(Stage5Fixtures.peerB))
        #expect(!singleOnly.permits(Stage5Fixtures.peerUnapproved))

        // Explicit failover permits peerB after peerA, never peerUnapproved.
        let withFailover = PermittedRecipientSet(primary: [Stage5Fixtures.peerA], permittedFailover: [Stage5Fixtures.peerB])
        #expect(withFailover.isFailover(Stage5Fixtures.peerB) == true)
        #expect(withFailover.isFailover(Stage5Fixtures.peerA) == false)
        #expect(withFailover.nextPermittedCandidate(excluding: [Stage5Fixtures.peerA.canonicalKey]) == Stage5Fixtures.peerB)

        // Wash-flagged failover peer is rejected.
        let blockedByWash = withFailover.nextPermittedCandidate(
            excluding: [Stage5Fixtures.peerA.canonicalKey],
            washFlaggedAddresses: [Stage5Fixtures.peerB.sellerAddress!]
        )
        #expect(blockedByWash == nil)

        // Seller address drift for pinned peerID is rejected.
        let blockedByDrift = withFailover.nextPermittedCandidate(
            excluding: [Stage5Fixtures.peerA.canonicalKey],
            liveSellerAddressByPeerID: ["peer-bbb": "0x9999999999999999999999999999999999999999"]
        )
        #expect(blockedByDrift == nil)

        // Colony pool requires explicit allowPoolWorkerRotation ack and exposes plaintext-worker + pool metadata observers.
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
        let proposal = AntseedProposalSnapshot(
            proposalHash: "prop-1",
            stateSnapshotHash: "state-1",
            posture: Stage5Fixtures.privateCloudDirect,
            permittedSources: ["/approved/project/file-0.swift"],
            recipients: job.recipients,
            estimatedPreFlightMicroUSD: 40_000,
            authorizedAllowanceMicroUSD: 100_000,
            outputDestination: "/approved/inbox",
            expiresAt: Date().addingTimeInterval(600)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: false)

        // Attempting to reserve against an unapproved peer fails.
        let bad = job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerUnapproved, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000)
        if case .success = bad { Issue.record("Expected unapproved recipient to be rejected") }

        // Exhausting all permitted recipients transitions cleanly to failed (0 completed) or partialCompleted.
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

        let proposal = AntseedProposalSnapshot(
            proposalHash: "prop-happy",
            stateSnapshotHash: "state-happy",
            posture: Stage5Fixtures.privateCloudDirect,
            permittedSources: ["/approved/project/file-0.swift"],
            recipients: job.recipients,
            estimatedPreFlightMicroUSD: 20_000,
            authorizedAllowanceMicroUSD: 100_000,
            outputDestination: "/approved/inbox/results.md",
            expiresAt: t0.addingTimeInterval(600)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: true)
        #expect(job.state == .awaitingApproval)

        // Approval succeeds when hashes and expiry match.
        #expect(job.approveProposal(currentPosture: Stage5Fixtures.privateCloudDirect, currentStateSnapshotHash: "state-happy", now: t0.addingTimeInterval(60)) == true)
        #expect(job.state == .running)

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

    @Test("Watchdog P2: DeviceReservation TTL expiry clears stale lock into ResumeBlocked(.reservationTimedOut) without auto-restarting serving mid-build")
    func ttlExpiryNeverAutoRestartsServing() {
        let t0 = Date(timeIntervalSince1970: 1_760_000_000)
        var job = Stage5Fixtures.makeJob(itemCount: 1)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot, createdAt: t0, ttlSeconds: 600)
        job.confirmServingYielded()

        // Before TTL => stays held.
        #expect(job.expireReservationTTLIfNeeded(now: t0.addingTimeInterval(599)) == false)
        #expect(job.yieldLease?.state == .yieldedHeld)

        // At TTL => clears stale lock directly into resumeBlocked(.reservationTimedOut).
        #expect(job.expireReservationTTLIfNeeded(now: t0.addingTimeInterval(600)) == true)
        #expect(job.yieldLease?.state == .resumeBlocked)
        #expect(job.yieldLease?.blockedReasons == [.reservationTimedOut])

        // Even a late explicit release cannot silently auto-resume after TTL timeout.
        let late = job.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(late.shouldResumeServing == false)
        #expect(late.blockedReasons.contains(.reservationTimedOut))
    }

    @Test("Proposal auto-invalidates on posture, state, or expiry drift")
    func proposalInvalidatesOnDrift() {
        let t0 = Date(timeIntervalSince1970: 1_760_000_000)
        var job = Stage5Fixtures.makeJob(itemCount: 1)
        let proposal = AntseedProposalSnapshot(
            proposalHash: "prop-drift",
            stateSnapshotHash: "state-v1",
            posture: Stage5Fixtures.privateCloudDirect,
            permittedSources: ["/approved/file.swift"],
            recipients: job.recipients,
            estimatedPreFlightMicroUSD: 20_000,
            authorizedAllowanceMicroUSD: 100_000,
            outputDestination: "/approved/out.md",
            expiresAt: t0.addingTimeInterval(300)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: true)
        let driftedPosture = AntseedPostureSnapshot(policyEpoch: 5, securityProfile: .privateCloud, tokenTor: true)
        #expect(job.approveProposal(currentPosture: driftedPosture, currentStateSnapshotHash: "state-v1", now: t0.addingTimeInterval(10)) == false)
        #expect(job.state == .cancelled)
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
                Stage5Fixtures.makeHealthyResumeInput(posture: AntseedPostureSnapshot(securityProfile: .localOnly))
            }),
            (.postureTorUnsupported, { _ in
                Stage5Fixtures.makeHealthyResumeInput(posture: AntseedPostureSnapshot(securityProfile: .anonCloud, torSocket: "/tmp/tor.sock"))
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
        let proposal = AntseedProposalSnapshot(
            proposalHash: "p-sleep",
            stateSnapshotHash: "s-sleep",
            posture: Stage5Fixtures.privateCloudDirect,
            permittedSources: ["/approved/a.swift", "/approved/b.swift"],
            recipients: job.recipients,
            estimatedPreFlightMicroUSD: 40_000,
            authorizedAllowanceMicroUSD: 100_000,
            outputDestination: "/approved/out.md",
            expiresAt: Date().addingTimeInterval(600)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: false)

        // Item 0 is in flight when Mac sleeps.
        _ = try job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()
        job.handleMacWillSleep()

        #expect(job.state == .suspendedOnSleep)
        #expect(job.items[0].status == .ambiguous)
        #expect(job.costTracker.ambiguousHeldMicroUSD == 20_000)
        #expect(job.yieldLease?.sleptDuringYield == true)

        // Waking with valid posture + grant resumes remaining unsent item 1 (leaving item 0 ambiguous).
        var jobHappyWake = job
        let stateAfterHappyWake = jobHappyWake.handleMacDidWake(posture: Stage5Fixtures.privateCloudDirect, grantStillActive: true)
        #expect(stateAfterHappyWake == .running)
        #expect(jobHappyWake.items[0].status == .ambiguous)
        #expect(jobHappyWake.items[1].status == .pending)

        // Waking after grant expiry or clock rollback stops cleanly.
        var jobExpiredGrant = job
        #expect(jobExpiredGrant.handleMacDidWake(posture: Stage5Fixtures.privateCloudDirect, grantStillActive: false) == .stopped)

        var jobClockRollback = job
        #expect(jobClockRollback.handleMacDidWake(posture: Stage5Fixtures.privateCloudDirect, grantStillActive: true, clockRollbackDetected: true) == .stopped)
    }

    @Test("Crash & reopen round-trips checkpointJSON, blocks silent serving auto-resume, and preserves completed items")
    func crashRestartCheckpointRoundTrip() throws {
        var job = Stage5Fixtures.makeJob(itemCount: 2)
        job.beginYieldingServing(snapshot: Stage5Fixtures.preYieldSnapshot)
        job.confirmServingYielded()
        let proposal = AntseedProposalSnapshot(
            proposalHash: "p-crash",
            stateSnapshotHash: "s-crash",
            posture: Stage5Fixtures.privateCloudDirect,
            permittedSources: ["/approved/a.swift", "/approved/b.swift"],
            recipients: job.recipients,
            estimatedPreFlightMicroUSD: 40_000,
            authorizedAllowanceMicroUSD: 100_000,
            outputDestination: "/approved/out.md",
            expiresAt: Date().addingTimeInterval(600)
        )
        _ = job.completePreFlight(posture: Stage5Fixtures.privateCloudDirect, disclosureClean: true, proposal: proposal, needsHumanApproval: false)

        // Complete item 0, start item 1 in-flight, persist checkpointJSON, simulate crash/reopen.
        let r0 = try job.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()
        job.recordItemSuccess(itemIndex: 0, reservationID: r0, recipient: Stage5Fixtures.peerA, outputText: "Done 0", actualMicroUSD: 11_000, costSource: .reported)
        _ = try job.reserveAttempt(itemIndex: 1, attemptIndex: 0, recipient: Stage5Fixtures.peerA, posture: Stage5Fixtures.privateCloudDirect, maxMicroUSD: 20_000).get()

        let checkpoint = try job.encodeCheckpointJSON()
        var recovered = try AntseedBuildReserveBatchJob.decodeCheckpointJSON(checkpoint)
        #expect(recovered == job)

        recovered.reconcileAfterAppRestart()
        #expect(recovered.state == .reconciling)
        #expect(recovered.items[0].status == .completed)
        #expect(recovered.items[1].status == .ambiguous)
        #expect(recovered.yieldLease?.state == .resumeBlocked)
        #expect(recovered.yieldLease?.blockedReasons == [.appRestartedRequiresOwnerReview])

        // Releasing after crash MUST NOT auto-start serving.
        let resume = recovered.releaseBuildReservation(input: Stage5Fixtures.makeHealthyResumeInput())
        #expect(resume.shouldResumeServing == false)
        #expect(resume.blockedReasons.contains(.appRestartedRequiresOwnerReview))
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

        // 1. Primary reported charge: 12,000 + 500 fee.
        let r1 = try tracker.reserve(
            idempotencyKey: "job:0:0", itemIndex: 0, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        ).get()
        // Duplicate in-flight idempotency key is rejected.
        let dup = tracker.reserve(
            idempotencyKey: "job:0:0", itemIndex: 0, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        )
        #expect(dup == .failure(.duplicateInFlight(idempotencyKey: "job:0:0")))
        try tracker.settle(reservationID: r1, actualMicroUSD: 12_000, feeMicroUSD: 500, costSource: .reported, isPrimarySuccess: true).get()
        // Double-settle on already finalized reservation is rejected.
        #expect(tracker.settle(reservationID: r1, actualMicroUSD: 12_000, costSource: .reported, isPrimarySuccess: true) == .failure(.reservationAlreadyFinalized(r1)))

        // 2. Primary estimated charge from observed tokens: 8,000.
        let r2 = try tracker.reserve(
            idempotencyKey: "job:1:0", itemIndex: 1, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.settle(reservationID: r2, actualMicroUSD: 8_000, feeMicroUSD: 0, costSource: .estimated, isPrimarySuccess: true).get()

        // 3. Failed attempt on Peer A that incurred settled retry charge: 4,000 + 200 fee.
        let r3 = try tracker.reserve(
            idempotencyKey: "job:2:0", itemIndex: 2, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.settle(reservationID: r3, actualMicroUSD: 4_000, feeMicroUSD: 200, costSource: .reported, isPrimarySuccess: false, note: "Truncated stream").get()

        // 4. Permitted failover retry on Peer B with unknown cost source (conservatively holds max 15,000).
        let r4 = try tracker.reserve(
            idempotencyKey: "job:2:1", itemIndex: 2, attemptIndex: 1, isFailover: true,
            recipient: Stage5Fixtures.peerB, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.settle(reservationID: r4, actualMicroUSD: nil, feeMicroUSD: 300, costSource: .unknown, isPrimarySuccess: false, note: "Provider omitted usage").get()

        // 5. Pre-dispatch failure released with zero charge (excluded from contacted recipients).
        let r5 = try tracker.reserve(
            idempotencyKey: "job:3:0", itemIndex: 3, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerUnapproved, transport: .directClearnetExternalCLI, maxMicroUSD: 10_000
        ).get()
        try tracker.releaseNoCharge(reservationID: r5, reason: "Pre-dispatch validation failed").get()

        // 6. Sleep-interrupted attempt marked ambiguous (holds 20,000 conservatively).
        let r6 = try tracker.reserve(
            idempotencyKey: "job:4:0", itemIndex: 4, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        ).get()
        try tracker.markAmbiguous(reservationID: r6, reason: "Mac entered sleep").get()

        let summary = tracker.summary()
        #expect(summary.estimatedPreFlightMicroUSD == 35_000)
        #expect(summary.observedPrimaryMicroUSD == 20_000)        // 12,000 + 8,000
        #expect(summary.observedRetryFailoverMicroUSD == 19_000)  // 4,000 + 15,000 (unknown held at max)
        #expect(summary.observedFeesMicroUSD == 1_000)            // 500 + 200 + 300
        #expect(summary.observedEndToEndMicroUSD == 40_000)       // 20,000 + 19,000 + 1,000
        #expect(summary.deltaVsEstimateMicroUSD == 5_000)         // +5,000 over 35,000 estimate
        #expect(summary.ambiguousHeldMicroUSD == 20_000)
        #expect(summary.reportedCount == 2)
        #expect(summary.estimatedCount == 1)
        #expect(summary.unknownCount == 1)
        #expect(summary.ambiguousCount == 1)
        #expect(summary.attemptsTotal == 6)
        #expect(summary.retriesCount == 1)
        #expect(summary.failoversCount == 1)
        #expect(summary.feeNotes == ["Base channel open/close gas paid separately in ETH"])

        // Remaining allowance = 100,000 - (40,000 settled + 20,000 ambiguous) = 40,000.
        #expect(tracker.remainingAllowanceMicroUSD == 40_000)
        let tooBig = tracker.reserve(
            idempotencyKey: "job:5:0", itemIndex: 5, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 40_001
        )
        #expect(tooBig == .failure(.allowanceExhausted(requestedMicroUSD: 40_001, remainingMicroUSD: 40_000)))

        // Contacted recipients includes Peer A & Peer B only (not pre-dispatch released peerUnapproved).
        let contacted = tracker.actualRecipientsContacted()
        #expect(contacted == [Stage5Fixtures.peerA, Stage5Fixtures.peerB])
    }

    @Test("Watchdog P1: finalized reservations reject markAmbiguous, releaseNoCharge, and duplicate reserve idempotency keys")
    func finalizedReservationsRejectCorruptingTransitionsAndDuplicateReserve() throws {
        var tracker = AntseedBatchCostTracker(
            authorizedAllowanceMicroUSD: 100_000,
            estimatedPreFlightMicroUSD: 30_000
        )

        // Settled primary reservation.
        let rPrimary = try tracker.reserve(
            idempotencyKey: "k-primary", itemIndex: 0, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 25_000
        ).get()
        try tracker.settle(
            reservationID: rPrimary, actualMicroUSD: 18_000, feeMicroUSD: 500,
            costSource: .reported, isPrimarySuccess: true
        ).get()

        // Settled retry/failover reservation.
        let rRetry = try tracker.reserve(
            idempotencyKey: "k-retry", itemIndex: 0, attemptIndex: 1, isFailover: true,
            recipient: Stage5Fixtures.peerB, transport: .directClearnetExternalCLI, maxMicroUSD: 20_000
        ).get()
        try tracker.settle(
            reservationID: rRetry, actualMicroUSD: 9_000, feeMicroUSD: 250,
            costSource: .estimated, isPrimarySuccess: false
        ).get()

        // Released zero-charge reservation.
        let rReleased = try tracker.reserve(
            idempotencyKey: "k-released", itemIndex: 1, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 15_000
        ).get()
        try tracker.releaseNoCharge(reservationID: rReleased, reason: "Pre-dispatch fail").get()

        let expectedRemaining: UInt64 = 100_000 - (18_000 + 500 + 9_000 + 250)
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining)

        // P1 #1: releaseNoCharge and markAmbiguous must reject all finalized states without mutating totals.
        for finalizedID in [rPrimary, rRetry, rReleased] {
            #expect(tracker.releaseNoCharge(reservationID: finalizedID, reason: "Late release") == .failure(.reservationAlreadyFinalized(finalizedID)))
            #expect(tracker.markAmbiguous(reservationID: finalizedID, reason: "Late sleep") == .failure(.reservationAlreadyFinalized(finalizedID)))
        }
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining)
        #expect(tracker.summary().observedEndToEndMicroUSD == 27_750)

        // P1 #2: reserve with finalized idempotency keys must fail closed (never returning .success).
        for (key, existingID) in [("k-primary", rPrimary), ("k-retry", rRetry), ("k-released", rReleased)] {
            let replay = tracker.reserve(
                idempotencyKey: key, itemIndex: 9, attemptIndex: 0, isFailover: false,
                recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 5_000
            )
            #expect(replay == .failure(.reservationAlreadyFinalized(existingID)))
        }

        // Ambiguous reservation rejects double markAmbiguous, but permits explicit zero-charge reconciliation.
        let rAmb = try tracker.reserve(
            idempotencyKey: "k-amb", itemIndex: 2, attemptIndex: 0, isFailover: false,
            recipient: Stage5Fixtures.peerA, transport: .directClearnetExternalCLI, maxMicroUSD: 10_000
        ).get()
        try tracker.markAmbiguous(reservationID: rAmb, reason: "Mac sleep").get()
        #expect(tracker.markAmbiguous(reservationID: rAmb, reason: "Duplicate sleep") == .failure(.reservationAlreadyFinalized(rAmb)))
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining - 10_000)
        try tracker.releaseNoCharge(reservationID: rAmb, reason: "Gateway confirmed uncharged on wake").get()
        #expect(tracker.remainingAllowanceMicroUSD == expectedRemaining)
        #expect(tracker.releaseNoCharge(reservationID: rAmb, reason: "Duplicate release") == .failure(.reservationAlreadyFinalized(rAmb)))
    }
}
