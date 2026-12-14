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

    func checkCapabilities() {
        let chain = selectedProbeChain
        cancelActiveTask()
        let gen = opGen
        capabilitiesState = .checking(chainId: chain.rawValue)
        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let engine = try await ShieldedWalletEngine.start(
                    network: nil,
                    allowArtifactLoopback: false
                )
                defer { engine.end() }
                let reply = try await engine.pqFramesCapabilities(chainId: chain.rawValue)
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.capabilitiesState = .loaded(reply)
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.capabilitiesState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
    }

    func buildDryRunPlan() {
        let chain = dryRunChain
        let accountDeployed = dryRunAccountDeployed
        let atomicBatch = dryRunAtomicBatch
        let twoCall = dryRunTwoCallBatch
        let ownerAuth = dryRunOwnerAuthenticated

        cancelActiveTask()
        let gen = opGen
        planPreviewState = .building

        var calls: [PqFramesActionCallInput] = [
            PqFramesActionCallInput(
                target: "0x2222222222222222222222222222222222222222",
                valueWei: "0x0",
                data: [0x09, 0x5e, 0xa7, 0xb3] + Array(repeating: 0, count: 64),
                label: "Approve token spend (synthetic dry-run)"
            )
        ]
        if twoCall {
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
            chainId: chain.rawValue,
            framesProfile: .daisugiDemo,
            authorizedPqPubkeyHex: Self.syntheticDryRunPubkeyHex,
            accountDeployed: accountDeployed,
            nonce: 0,
            maxFeePerGasWei: 1_100_000_000,
            maxPriorityFeePerGasWei: 100_000_000,
            maxFeeCeilingWei: 5_000_000_000_000_000,
            atomicBatch: atomicBatch,
            calls: calls
        )

        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let engine = try await ShieldedWalletEngine.start(
                    network: nil,
                    allowArtifactLoopback: false
                )
                defer { engine.end() }
                let plan = try await engine.pqFramesPlanPreview(req)
                guard !Task.isCancelled, self.opGen == gen else { return }
                let decision = PqFramesClientPolicy.evaluatePlanForSigning(
                    plan: plan,
                    ownerAuthenticated: ownerAuth,
                    reviewedIntentSha256: plan.approvedIntentSha256,
                    reviewedSenderFrameCount: plan.senderFrames.count
                )
                self.planPreviewState = .ready(plan: plan, decision: decision)
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.planPreviewState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
    }

    var isEvmVaultReady: Bool {
        guard let wallet = ShieldedWallet.ifInitialized else { return false }
        if case .ready = wallet.phase { return true }
        return false
    }

    func checkLeanPcsStatus() {
        guard isEvmVaultReady, let wallet = ShieldedWallet.ifInitialized else {
            whirLabState = .failed("Open Privacy Pools v2 or RAILGUN first to unlock the wallet engine for live leanPCS checks.")
            return
        }
        cancelActiveTask()
        let gen = opGen
        whirLabState = .checkingStatus
        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let status = try await wallet.leanPcsStatus()
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.leanPcsStatus = status
                self.whirLabState = .idle
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.whirLabState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
    }

    func runWhirClaim() {
        guard isEvmVaultReady, let wallet = ShieldedWallet.ifInitialized else {
            whirLabState = .failed("Open Privacy Pools v2 or RAILGUN first to unlock the wallet engine for WHIR proofs.")
            return
        }
        let vars = whirNumVariables
        cancelActiveTask()
        let gen = opGen
        whirLabState = .runningWhir
        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let status = try await wallet.leanPcsStatus()
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.leanPcsStatus = status
                let res = try await wallet.runLeanPcsWhirClaim(numVariables: vars)
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.whirResult = res
                self.whirLabState = .idle
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.whirLabState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
    }

    func runPrototypeMembership() {
        guard isEvmVaultReady, let wallet = ShieldedWallet.ifInitialized else {
            whirLabState = .failed("Open Privacy Pools v2 or RAILGUN first to unlock the wallet engine for prototype checks.")
            return
        }
        cancelActiveTask()
        let gen = opGen
        whirLabState = .runningPrototype
        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let res = try await wallet.runLeanPcsPrototypeMembership()
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.prototypeResult = res
                self.whirLabState = .idle
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.whirLabState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
    }

    func refreshBn254Advisory() {
        cancelActiveTask()
        let gen = opGen
        advisoryState = .refreshing
        activeTask = Task { [weak self] in
            guard let self else { return }
            do {
                let engine = try await ShieldedWalletEngine.start(
                    network: nil,
                    allowArtifactLoopback: false
                )
                defer { engine.end() }
                let loaded = try await engine.bn254Advisory()
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.advisory = loaded
                self.advisoryState = .loaded(loaded)
            } catch {
                guard !Task.isCancelled, self.opGen == gen else { return }
                self.advisoryState = .failed(
                    ShieldedWallet.message(for: error) ?? error.localizedDescription
                )
            }
        }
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

    private func cancelActiveTask() {
        opGen &+= 1
        activeTask?.cancel()
        activeTask = nil
    }
}
#endif
