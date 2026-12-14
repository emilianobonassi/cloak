#if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV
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
        case daisugi = "Daisugi Devnet"
        case whirLab = "WHIR & leanPCS"
        case posture = "BN254 & Posture"

        var id: Self { self }
    }

    enum ProbeChain: UInt64, CaseIterable, Identifiable {
        case daisugi = 701_563_864
        case ethereum = 1
        case base = 8_453
        case sepolia = 11_155_111

        var id: UInt64 { rawValue }

        var title: String {
            switch self {
            case .daisugi: "Daisugi Devnet-0 (701563864)"
            case .ethereum: "Ethereum Mainnet (1 · Fail-Closed)"
            case .base: "Base Mainnet (8453 · Fail-Closed)"
            case .sepolia: "Ethereum Sepolia (11155111 · Fail-Closed)"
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

    struct Snapshot {
        let capabilitiesState: CapabilitiesState
        let planPreviewState: PlanPreviewState
        let isEvmVaultReady: Bool
        let whirLabState: WhirLabState
        let leanPcsStatus: LeanPcsStatusResponse?
        let whirResult: LeanPcsWhirResponse?
        let prototypeResult: LeanPcsProveResponse?
        let advisory: ShieldedBn254Advisory
        let advisoryState: AdvisoryState
        let syncCacheStatus: ShieldedSyncCacheStatus?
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
    var selectedProbeChain: ProbeChain = .daisugi
    var capabilitiesState: CapabilitiesState = .idle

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

    @ObservationIgnored private var opGen: UInt64 = 0
    @ObservationIgnored private var activeTask: Task<Void, Never>?

    private init() {}

    var isEvmVaultReady: Bool {
        guard let wallet = ShieldedWallet.ifInitialized else { return false }
        if case .ready = wallet.phase { return true }
        return false
    }

    var snapshot: Snapshot {
        Snapshot(
            capabilitiesState: capabilitiesState,
            planPreviewState: planPreviewState,
            isEvmVaultReady: isEvmVaultReady,
            whirLabState: whirLabState,
            leanPcsStatus: leanPcsStatus,
            whirResult: whirResult,
            prototypeResult: prototypeResult,
            advisory: advisory,
            advisoryState: advisoryState,
            syncCacheStatus: ShieldedWallet.ifInitialized?.syncCacheStatus
        )
    }

    func checkCapabilities() {
        let chain = selectedProbeChain
        capabilitiesState = .checking(chainId: chain.rawValue)
        runStatelessEngine(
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
        runWhirLab(.checkingStatus, lockedHint: "live leanPCS checks") { session, wallet, isCurrent in
            let status = try await wallet.leanPcsStatus()
            guard isCurrent() else { return }
            session.leanPcsStatus = status
        }
    }

    func runWhirClaim() {
        let vars = whirNumVariables
        runWhirLab(.runningWhir, lockedHint: "WHIR proofs") { session, wallet, isCurrent in
            let status = try await wallet.leanPcsStatus()
            guard isCurrent() else { return }
            session.leanPcsStatus = status
            let res = try await wallet.runLeanPcsWhirClaim(numVariables: vars)
            guard isCurrent() else { return }
            session.whirResult = res
        }
    }

    func runPrototypeMembership() {
        runWhirLab(.runningPrototype, lockedHint: "prototype checks") { session, wallet, isCurrent in
            let res = try await wallet.runLeanPcsPrototypeMembership()
            guard isCurrent() else { return }
            session.prototypeResult = res
        }
    }

    func refreshBn254Advisory() {
        advisoryState = .refreshing
        runStatelessEngine(
            { try await $0.bn254Advisory() },
            onSuccess: { session, loaded in
                session.advisory = loaded
                session.advisoryState = .loaded(loaded)
            },
            onError: { $0.advisoryState = .failed($1) }
        )
    }

    func deactivate(reason: PrivateFundsTeardownReason) {
        cancelActiveTask()
        capabilitiesState = .idle
        planPreviewState = .idle
        whirLabState = .idle
        advisoryState = .idle
        if reason.locksWalletsHard || reason == .railSwitched || reason == .sphereChanged {
            leanPcsStatus = nil
            whirResult = nil
            prototypeResult = nil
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
        _ work: @escaping @MainActor (ShieldedWalletEngine) async throws -> T,
        onSuccess: @escaping @MainActor (PqaiEthereumSession, T) -> Void,
        onError: @escaping @MainActor (PqaiEthereumSession, String) -> Void
    ) {
        cancelActiveTask()
        let gen = opGen
        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let engine = try await ShieldedWalletEngine.start(
                    network: nil,
                    allowArtifactLoopback: false
                )
                defer { engine.end() }
                let value = try await work(engine)
                guard !Task.isCancelled, self.opGen == gen else { return }
                onSuccess(self, value)
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                onError(self, ShieldedWallet.message(for: error) ?? error.localizedDescription)
            }
        }
    }

    private func runWhirLab(
        _ state: WhirLabState,
        lockedHint: String,
        _ work: @escaping @MainActor (PqaiEthereumSession, ShieldedWallet, @escaping @MainActor () -> Bool) async throws -> Void
    ) {
        guard isEvmVaultReady, let wallet = ShieldedWallet.ifInitialized else {
            whirLabState = .failed(
                "Open Privacy Pools v2 or RAILGUN first to unlock the wallet engine for \(lockedHint)."
            )
            return
        }
        cancelActiveTask()
        let gen = opGen
        whirLabState = state
        activeTask = Task { [weak self] in
            guard let self else { return }
            let isCurrent: @MainActor () -> Bool = { [weak self] in
                guard let self else { return false }
                return !Task.isCancelled && self.opGen == gen
            }
            do {
                try await work(self, wallet, isCurrent)
                guard isCurrent() else { return }
                self.whirLabState = .idle
            } catch {
                guard isCurrent() else { return }
                self.whirLabState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
    }

    private func cancelActiveTask() {
        opGen &+= 1
        activeTask?.cancel()
        activeTask = nil
    }
}
#endif
