import CloakChat
import Foundation
import Observation

/// Unified session controller for the dev-gated **PQAI Ethereum** surface:
/// Daisugi Devnet-0 (EIP-8141/8250 Frames + LeanSPHINCS), leanPCS / WHIR non-ZK lab,
/// and Ethereum Foundation BN254 post-quantum migration posture.
///
/// Offline & zero-key by default: `pqFramesCapabilities`, `pqFramesPlanPreview`, and
/// `bn254Advisory` run against an isolated zero-key `cloak-wallet` subprocess with no
/// Keychain read and no outbound network sockets.
@Observable
@MainActor
final class PqaiEthereumSession {
    enum Tab: String, CaseIterable, Identifiable {
        case daisugi = "Hegota & Daisugi"
        case whirLab = "WHIR & leanPCS"
        case posture = "BN254 & Posture"

        var id: Self { self }
    }

    enum SelectedDevnet: String, CaseIterable, Identifiable {
        case hegota = "Hegota Devnet-0"
        case daisugi = "Daisugi Devnet-0"

        var id: Self { self }
    }

    enum ProbeChain: UInt64, CaseIterable, Identifiable {
        case hegota = 705_632_405
        case daisugi = 701_563_864
        case ethereum = 1
        case base = 8_453
        case sepolia = 11_155_111

        var id: UInt64 { rawValue }

        var title: String {
            switch self {
            case .hegota: "Hegota Devnet-0 (705632405 · Live)"
            case .daisugi: "Daisugi Devnet-0 (701563864 · Archived)"
            case .ethereum: "Ethereum Mainnet (1 · Blocked)"
            case .base: "Base Mainnet (8453 · Blocked)"
            case .sepolia: "Ethereum Sepolia (11155111 · Blocked)"
            }
        }
    }

    enum CapabilitiesState: Equatable {
        case idle
        case checking(chainId: UInt64)
        case loaded(PqFramesCapabilitiesReply)
        case failed(String)
    }

    enum PlanPreviewState: Equatable {
        case idle
        case building
        case ready(plan: PqFramesIntentReviewModel, decision: PqFramesPreflightDecision)
        case failed(String)
    }

    enum WhirLabState: Equatable {
        case idle
        case checkingStatus
        case runningWhir
        case runningPrototype
        case failed(String)
    }

    enum AdvisoryState: Equatable {
        case idle
        case refreshing
        case loaded(ShieldedBn254Advisory)
        case failed(String)
    }

    enum Eip8182DryRunState: Equatable {
        case idle
        case ready(summary: Eip8182DryRunSummary, decision: Eip8182PolicyDecision)
    }

    struct Snapshot {
        let capabilitiesState: CapabilitiesState
        let planPreviewState: PlanPreviewState
        let whirLabState: WhirLabState
        let leanPcsStatus: LeanPcsStatusResponse?
        let whirResult: LeanPcsWhirResponse?
        let prototypeResult: LeanPcsProveResponse?
        let advisory: ShieldedBn254Advisory
        let advisoryState: AdvisoryState
        let syncCacheStatus: ShieldedSyncCacheStatus?
        var eip8182DryRunState: Eip8182DryRunState = .idle
    }

    private struct OpLane {
        var gen: UInt64 = 0
        var task: Task<Void, Never>?

        mutating func begin() -> UInt64 {
            cancel()
            return gen
        }

        mutating func cancel() {
            gen &+= 1
            task?.cancel()
            task = nil
        }
    }

    static private(set) var ifInitialized: PqaiEthereumSession?
    static var shared: PqaiEthereumSession {
        if let existing = ifInitialized { return existing }
        let created = PqaiEthereumSession()
        ifInitialized = created
        return created
    }

    static let daisugiRpcUrl = "https://rpc.daisugi-devnet-0.ethpandaops.io"
    static let daisugiGenesisHash =
        "0x3c3a46744395b7beae03e0f994ec80c46d1b8d7646aced7e7b0501dcded7765d"
    static let pinnedEip8141Commit = "7188434ff8a816c192663fb8b150ae344ad52fa3"
    static let syntheticDryRunPubkeyHex = "0x" + String(repeating: "ab", count: 32)

    var selectedTab: Tab = .daisugi
    var selectedDevnet: SelectedDevnet = .hegota
    var selectedProbeChain: ProbeChain = .hegota
    var capabilitiesState: CapabilitiesState = .idle

    var eip8182Chain: ProbeChain = .hegota
    var eip8182PublicWithdraw = true
    var eip8182IncludeTrailingClaim = true
    var eip8182OwnerAuthenticated = true
    var eip8182SimulateDuplicateNullifier = false
    var eip8182SimulateVerifyGasOverCap = false
    var eip8182DryRunState: Eip8182DryRunState = .idle

    var dryRunChain: ProbeChain = .daisugi
    var dryRunAccountDeployed = false
    var dryRunAtomicBatch = true
    var dryRunTwoCallBatch = true
    var dryRunOwnerAuthenticated = true
    var planPreviewState: PlanPreviewState = .idle

    var whirNumVariables: UInt8 = 15
    var whirLabState: WhirLabState = .idle
    var leanPcsStatus: LeanPcsStatusResponse?
    var whirResult: LeanPcsWhirResponse?
    var prototypeResult: LeanPcsProveResponse?

    var advisory: ShieldedBn254Advisory = .standard
    var advisoryState: AdvisoryState = .idle

    @ObservationIgnored private var capabilitiesLane = OpLane()
    @ObservationIgnored private var planLane = OpLane()
    @ObservationIgnored private var whirLane = OpLane()
    @ObservationIgnored private var advisoryLane = OpLane()

    private init() {}

    var snapshot: Snapshot {
        Snapshot(
            capabilitiesState: capabilitiesState,
            planPreviewState: planPreviewState,
            whirLabState: whirLabState,
            leanPcsStatus: leanPcsStatus,
            whirResult: whirResult,
            prototypeResult: prototypeResult,
            advisory: advisory,
            advisoryState: advisoryState,
            syncCacheStatus: ShieldedWallet.ifInitialized?.syncCacheStatus,
            eip8182DryRunState: eip8182DryRunState
        )
    }

    func selectDevnet(_ devnet: SelectedDevnet) {
        selectedDevnet = devnet
        let matchingChain: ProbeChain = devnet == .hegota ? .hegota : .daisugi
        selectedProbeChain = matchingChain
        eip8182Chain = matchingChain
        didEditProbeChain()
        didEditEip8182Config()
    }

    func didEditProbeChain() {
        capabilitiesLane.cancel()
        capabilitiesState = .idle
    }

    func didEditEip8182Config() {
        eip8182DryRunState = .idle
    }

    func runEip8182DryRun() {
        let input = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: eip8182Chain.rawValue,
            publicWithdraw: eip8182PublicWithdraw,
            includeTrailingClaim: eip8182IncludeTrailingClaim,
            ownerAuthenticated: eip8182OwnerAuthenticated,
            simulateDuplicateNullifier: eip8182SimulateDuplicateNullifier,
            simulateVerifyGasOverCap: eip8182SimulateVerifyGasOverCap
        )
        let (summary, decision) = Eip8182ClientPolicy.evaluateSpend(input)
        eip8182DryRunState = .ready(summary: summary, decision: decision)
    }

    func didEditDryRunConfig() {
        planLane.cancel()
        planPreviewState = .idle
    }

    func cancelWhirLab() {
        whirLane.cancel()
        if case .checkingStatus = whirLabState { whirLabState = .idle }
        else if case .runningWhir = whirLabState { whirLabState = .idle }
        else if case .runningPrototype = whirLabState { whirLabState = .idle }
    }

    func checkCapabilities() {
        let chain = selectedProbeChain
        capabilitiesState = .checking(chainId: chain.rawValue)
        runStatelessEngine(
            on: \.capabilitiesLane,
            { try await $0.pqFramesCapabilities(chainId: chain.rawValue) },
            onSuccess: { $0.capabilitiesState = .loaded($1) },
            onError: { $0.capabilitiesState = .failed($1) }
        )
    }

    func buildDryRunPlan() {
        let ownerAuth = dryRunOwnerAuthenticated
        var calls: [PqFramesActionCallInput] = [
            PqFramesActionCallInput(
                target: "0x2222222222222222222222222222222222222222",
                valueWei: "0x0",
                data: [0x09, 0x5e, 0xa7, 0xb3] + Array(repeating: 0, count: 64),
                label: "Approve token spend (synthetic dry-run)"
            )
        ]
        if dryRunTwoCallBatch {
            calls.append(
                PqFramesActionCallInput(
                    target: "0x3333333333333333333333333333333333333333",
                    valueWei: "0x186a0",
                    data: [0x38, 0xed, 0x17, 0x39],
                    label: "Execute batched contract call (synthetic dry-run)"
                )
            )
        }
        let req = PqFramesPlanPreviewRequest(
            opId: "pqai-dryrun-\(UUID().uuidString.prefix(8))",
            chainId: dryRunChain.rawValue,
            framesProfile: .daisugiDemo,
            authorizedPqPubkeyHex: Self.syntheticDryRunPubkeyHex,
            accountDeployed: dryRunAccountDeployed,
            nonce: 0,
            maxFeePerGasWei: 1_100_000_000,
            maxPriorityFeePerGasWei: 100_000_000,
            maxFeeCeilingWei: 5_000_000_000_000_000,
            atomicBatch: dryRunAtomicBatch,
            calls: calls
        )

        planPreviewState = .building
        runStatelessEngine(
            on: \.planLane,
            { try await $0.pqFramesPlanPreview(req) },
            onSuccess: { session, plan in
                let decision = PqFramesClientPolicy.evaluatePlanForSigning(
                    plan: plan,
                    ownerAuthenticated: ownerAuth,
                    reviewedIntentSha256: plan.approvedIntentSha256,
                    reviewedSenderFrameCount: plan.senderFrames.count
                )
                session.planPreviewState = .ready(plan: plan, decision: decision)
            },
            onError: { $0.planPreviewState = .failed($1) }
        )
    }

    func checkLeanPcsStatus() {
        whirLabState = .checkingStatus
        runStatelessEngine(
            on: \.whirLane,
            { try await $0.leanPcsStatus() },
            onSuccess: { session, status in
                session.leanPcsStatus = status
                session.whirLabState = .idle
            },
            onError: { $0.whirLabState = .failed($1) }
        )
    }

    func runWhirClaim() {
        let vars = whirNumVariables
        whirLabState = .runningWhir
        runStatelessEngine(
            on: \.whirLane,
            { engine in
                let status = try await engine.leanPcsStatus()
                let res = try await engine.leanPcsProveWhirClaim(numVariables: vars)
                return (status, res)
            },
            onSuccess: { session, pair in
                session.leanPcsStatus = pair.0
                session.whirResult = pair.1
                session.whirLabState = .idle
            },
            onError: { $0.whirLabState = .failed($1) }
        )
    }

    func runPrototypeMembership() {
        whirLabState = .runningPrototype
        runStatelessEngine(
            on: \.whirLane,
            { try await $0.leanPcsProvePrototypeMembership() },
            onSuccess: { session, res in
                session.prototypeResult = res
                session.whirLabState = .idle
            },
            onError: { $0.whirLabState = .failed($1) }
        )
    }

    func refreshBn254Advisory() {
        advisoryState = .refreshing
        runStatelessEngine(
            on: \.advisoryLane,
            { try await $0.bn254Advisory() },
            onSuccess: { session, loaded in
                session.advisory = loaded
                session.advisoryState = .loaded(loaded)
            },
            onError: { $0.advisoryState = .failed($1) }
        )
    }

    func deactivate(reason: PrivateFundsTeardownReason) {
        cancelAllLanes()
        capabilitiesState = .idle
        planPreviewState = .idle
        eip8182DryRunState = .idle
        whirLabState = .idle
        advisoryState = .idle
        if reason.locksWalletsHard || reason == .railSwitched || reason == .sphereChanged || reason == .windowClosed {
            leanPcsStatus = nil
            whirResult = nil
            prototypeResult = nil
            if reason != .railSwitched {
                selectedTab = .daisugi
                selectedDevnet = .hegota
            }
        }
    }

    func profileChanged(reason: PrivateFundsTeardownReason) {
        if reason.locksWalletsHard {
            deactivate(reason: reason)
        }
    }

    func stopForQuit() {
        deactivate(reason: .appQuit)
    }

    private func runStatelessEngine<T>(
        on lane: ReferenceWritableKeyPath<PqaiEthereumSession, OpLane>,
        _ work: @escaping @MainActor (ShieldedWalletEngine) async throws -> T,
        onSuccess: @escaping @MainActor (PqaiEthereumSession, T) -> Void,
        onError: @escaping @MainActor (PqaiEthereumSession, String) -> Void
    ) {
        let gen = self[keyPath: lane].begin()
        self[keyPath: lane].task = Task { [weak self] in
            guard let self else { return }
            do {
                let engine = try await ShieldedWalletEngine.start(
                    network: nil,
                    allowArtifactLoopback: false
                )
                defer { engine.end() }
                let value = try await withTaskCancellationHandler {
                    try await work(engine)
                } onCancel: {
                    Task { @MainActor in engine.end() }
                }
                guard !Task.isCancelled, self[keyPath: lane].gen == gen else { return }
                onSuccess(self, value)
            } catch {
                guard !Task.isCancelled, self[keyPath: lane].gen == gen else { return }
                onError(self, ShieldedWallet.message(for: error) ?? error.localizedDescription)
            }
        }
    }

    private func cancelAllLanes() {
        capabilitiesLane.cancel()
        planLane.cancel()
        whirLane.cancel()
        advisoryLane.cancel()
    }
}
