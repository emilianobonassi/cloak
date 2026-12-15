import Foundation

public enum PqFramesProfile: String, Codable, Equatable, Sendable {
    case daisugiDemo = "daisugi_demo", eip8141ProofFrame = "eip8141_proof_frame", standardEip1559 = "standard_eip1559"
}

public enum PqFramesFrameMode: String, Codable, Equatable, Sendable {
    case `default` = "Default", verify = "Verify", sender = "Sender", proof = "Proof"
}

public enum PqFramesReceiptStatus: String, Codable, Equatable, Sendable {
    case reverted = "reverted", succeeded = "succeeded", skippedAtomicBatch = "skipped_atomic_batch"
}

public enum PqFramesOutcomeSummary: Equatable, Sendable {
    case allSucceeded(frameCount: Int)
    case partialRevert(succeededIndices: [Int], revertedIndices: [Int], skippedIndices: [Int])
    case allFailed(revertedIndices: [Int], skippedIndices: [Int])

    public var isCleanSuccess: Bool { if case .allSucceeded = self { true } else { false } }

    public var userFacingStatusLine: String {
        switch self {
        case .allSucceeded(let n): "Confirmed: all \(n) EIP-8141 frames succeeded."
        case .partialRevert(let ok, let rev, let skip):
            "PARTIAL REVERT: \(ok.count) frame(s) succeeded, \(rev.count) reverted, \(skip.count) skipped. Do not treat as a clean success."
        case .allFailed(let rev, let skip): "Failed: \(rev.count) frame(s) reverted, \(skip.count) skipped."
        }
    }
}

public enum PqFramesDisclosure {
    public static let honestSecurityLabel = "Experimental post-quantum account signing (disposable software-held devnet keys)"
    public static let pinnedProtocolVersion: UInt32 = 5
    public static let pinnedSignatureBytes: Int = 7_740
    public static let pinnedDaisugiChainId: UInt64 = 701_563_864
    public static let pinnedHegotaChainId: UInt64 = 705_632_405
    public static let eip8182HonestLabel = "Draft EIP-8182 ShieldedPool (non-ZK structural dry-run only; zero real notes or keys)"
    public static let firstUseDeploymentNotice = "Includes automatic first-use smart-account CREATE2 deployment frame before execution."
    public static let atomicBatchNotice = "Atomic batch enabled (EIP-8141 ATOMIC_BATCH_FLAG): if any batched sender frame reverts, subsequent frames in the batch are skipped."
    public static let nonAtomicBatchNotice = "Non-atomic frames: earlier frames can succeed even if a later frame reverts (per-frame receipt status is tracked individually)."

    public static func formatWeiDisplay(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "0 wei" }
        if let val = UInt64(trimmed) {
            return "\(val.formatted()) wei"
        }
        if trimmed.count > 20 {
            return "\(trimmed.prefix(10))…\(trimmed.suffix(6)) wei"
        }
        return "\(trimmed) wei"
    }
}

public struct PqFramesDaisugiManifest: Codable, Equatable, Sendable {
    public let chainId: UInt64
    public let networkName, nativeAccountScheme, eip8288Format: String
    public let entryPoint, eip8141ExpiryVerifier, eip8250NonceManager: String
    public let nativeVerifier, nativeFactory, nativeImplementation: String
    public let pinnedLeanVmCommit: String
    public let pinnedProtocolVersion: UInt32

    public static let pinned = Self(
        chainId: PqFramesDisclosure.pinnedDaisugiChainId,
        networkName: "Daisugi Devnet",
        nativeAccountScheme: "lean-sphincs",
        eip8288Format: "eip8288-lean",
        entryPoint: "0x00000000000000000000000000000000000e4337",
        eip8141ExpiryVerifier: "0x81413f0cF12e9b6a49B1D0439E081c577D57FfFf",
        eip8250NonceManager: "0x8250968C12e01A19d6F667b9B2F3b3A4d0e51cB7",
        nativeVerifier: "0x6965C62Ad830067492f1b5528AAeF376a4AC4f76",
        nativeFactory: "0x605C0B9e96313679805deF28e5CBDf11Bc6d7579",
        nativeImplementation: "0x80983a0815Bd01709E14515bD02C58DB48Af184D",
        pinnedLeanVmCommit: "56f4864cba0a9505c0faa607707daf831db704d0",
        pinnedProtocolVersion: PqFramesDisclosure.pinnedProtocolVersion
    )
}

public struct PqFramesHegotaManifest: Codable, Equatable, Sendable {
    public let chainId: UInt64
    public let networkName: String
    public let forkSchedule: String
    public let rpcUrl: String
    public let doraUrl: String
    public let faucetUrl: String
    public let portalUrl: String
    public let elGenesisBlockHash: String
    public let clGenesisValidatorsRoot: String
    public let eip8141ExpiryVerifier: String
    public let depositContract: String
    public let create2Deployer: String
    public let provisionalShieldedPool: String
    public let eip8250NonceManager: String
    public let eip8272RecentRoot: String
    public let interoperatingExecutionClients: Int
    public let executionClientsSummary: String
    public let pinnedHegotaDevnetsCommit: String
    public let pinnedEelsCommit: String
    public let pinnedEthrexCommit: String
    public let pinnedEip8141Commit: String
    public let pinnedEip8182Commit: String

    public static let pinned = Self(
        chainId: PqFramesDisclosure.pinnedHegotaChainId,
        networkName: "Hegota Devnet-0",
        forkSchedule: "Amsterdam @ 0 · Bogota @ 1797254880 (2026-12-14)",
        rpcUrl: "https://rpc.hegota-devnet-0.ethpandaops.io",
        doraUrl: "https://dora.hegota-devnet-0.ethpandaops.io",
        faucetUrl: "https://faucet.hegota-devnet-0.ethpandaops.io",
        portalUrl: "https://hegota-devnet-0.ethpandaops.io",
        elGenesisBlockHash: "0x5007c225d6a8656c8d3e01ec3cfa9823490b8df1f5e3835999162d7bfc48a758",
        clGenesisValidatorsRoot: "0x6f6eb007bdee560cf5b6e71cc10e6f82a5609de5d86f00289eb095878a8807c1",
        eip8141ExpiryVerifier: Eip8182ClientPolicy.expiryVerifierAddress,
        depositContract: "0x00000000219ab540356cBB839Cbe05303d7705Fa",
        create2Deployer: "0x4e59b44847b379578588920cA78FbF26c0B4956C",
        provisionalShieldedPool: Eip8182ClientPolicy.provisionalShieldedPoolAddress,
        eip8250NonceManager: "0x8250968C12e01A19d6F667b9B2F3b3A4d0e51cB7",
        eip8272RecentRoot: Eip8182ClientPolicy.recentRootAddress,
        interoperatingExecutionClients: 7,
        executionClientsSummary: "Besu, Erigon, ethrex, Geth, Nethermind, NimbusEL, Reth",
        pinnedHegotaDevnetsCommit: "7a37676bf9506939c377f4cfefbcde9575bde2dd",
        pinnedEelsCommit: "e11f9175311b0889344d6abc3dfc9724dd815bca",
        pinnedEthrexCommit: "4bbb4453e5e9f96b60cacb96a3f65e23e6fe33d2",
        pinnedEip8141Commit: "2a8d5a46622e01fe04eb602965c33fdd1cc6d57f",
        pinnedEip8182Commit: "da5347cd8fa69c1f1f526258d47836128ec24b5c"
    )
}

public struct PqFramesCapabilitiesReply: Codable, Equatable, Sendable {
    public let chainId: UInt64
    public let nativeFrames: Bool
    public let allowedFramesProfiles: [PqFramesProfile]
    public let protocolVersion: UInt32
    public let signatureBytes, publicKeyBytes: Int
    public let atomicBatching, firstUseDeployment, sponsorship, poolCompatibility: Bool
    public let daisugiManifest: PqFramesDaisugiManifest?
    public let honestLabel: String
}

public struct PqFramesActionCallInput: Codable, Equatable, Sendable {
    public let target: String
    public let valueWei: String
    public let data: [UInt8]
    public let label: String

    public init(target: String, valueWei: String, data: [UInt8], label: String) {
        self.target = target
        self.valueWei = valueWei
        self.data = data
        self.label = label
    }
}

public struct PqFramesPlanPreviewRequest: Codable, Equatable, Sendable {
    public let opId: String
    public let chainId: UInt64
    public let framesProfile: PqFramesProfile
    public let authorizedPqPubkeyHex: String
    public let accountDeployed: Bool
    public let nonce: UInt64
    public let maxFeePerGasWei, maxPriorityFeePerGasWei, maxFeeCeilingWei: UInt64
    public let atomicBatch: Bool
    public let calls: [PqFramesActionCallInput]

    public init(
        opId: String, chainId: UInt64, framesProfile: PqFramesProfile,
        authorizedPqPubkeyHex: String, accountDeployed: Bool, nonce: UInt64,
        maxFeePerGasWei: UInt64, maxPriorityFeePerGasWei: UInt64, maxFeeCeilingWei: UInt64,
        atomicBatch: Bool, calls: [PqFramesActionCallInput]
    ) {
        self.opId = opId
        self.chainId = chainId
        self.framesProfile = framesProfile
        self.authorizedPqPubkeyHex = authorizedPqPubkeyHex
        self.accountDeployed = accountDeployed
        self.nonce = nonce
        self.maxFeePerGasWei = maxFeePerGasWei
        self.maxPriorityFeePerGasWei = maxPriorityFeePerGasWei
        self.maxFeeCeilingWei = maxFeeCeilingWei
        self.atomicBatch = atomicBatch
        self.calls = calls
    }
}

public struct PqFramesFrameSummary: Codable, Equatable, Sendable {
    public let index: Int
    public let mode: PqFramesFrameMode
    public let flags: UInt8
    public let target, valueWei: String
    public let calldataBytes: Int
    public let selectorHex: String?
    public let label: String
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    public init(index: Int, mode: PqFramesFrameMode, flags: UInt8, target: String, valueWei: String, calldataBytes: Int, selectorHex: String?, label: String) {
        self.index = index
        self.mode = mode
        self.flags = flags
        self.target = target
        self.valueWei = valueWei
        self.calldataBytes = calldataBytes
        self.selectorHex = selectorHex
        self.label = label
    }
    #endif
}

public struct PqFramesIntentReviewModel: Codable, Equatable, Sendable {
    public let opId: String
    public let chainId: UInt64
    public let framesProfile: PqFramesProfile
    public let protocolVersion: UInt32
    public let routingAddress, authorizedPqPubkeyHex, authorizedPqPubkeyFingerprint: String
    public let accountDeployed, includesFirstUseDeployment: Bool
    public let nonce: UInt64
    public let atomicBatch: Bool
    public let feePayer: String
    public let maxFeePerGasWei, maxPriorityFeePerGasWei, estimatedFeeCeilingWei: UInt64
    public let frameSummaries: [PqFramesFrameSummary]
    public let sigHashHex, approvedIntentSha256, honestLabel: String
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    public init(
        opId: String, chainId: UInt64, framesProfile: PqFramesProfile, protocolVersion: UInt32,
        routingAddress: String, authorizedPqPubkeyHex: String, authorizedPqPubkeyFingerprint: String,
        accountDeployed: Bool, includesFirstUseDeployment: Bool, nonce: UInt64, atomicBatch: Bool,
        feePayer: String, maxFeePerGasWei: UInt64, maxPriorityFeePerGasWei: UInt64, estimatedFeeCeilingWei: UInt64,
        frameSummaries: [PqFramesFrameSummary], sigHashHex: String, approvedIntentSha256: String, honestLabel: String
    ) {
        self.opId = opId
        self.chainId = chainId
        self.framesProfile = framesProfile
        self.protocolVersion = protocolVersion
        self.routingAddress = routingAddress
        self.authorizedPqPubkeyHex = authorizedPqPubkeyHex
        self.authorizedPqPubkeyFingerprint = authorizedPqPubkeyFingerprint
        self.accountDeployed = accountDeployed
        self.includesFirstUseDeployment = includesFirstUseDeployment
        self.nonce = nonce
        self.atomicBatch = atomicBatch
        self.feePayer = feePayer
        self.maxFeePerGasWei = maxFeePerGasWei
        self.maxPriorityFeePerGasWei = maxPriorityFeePerGasWei
        self.estimatedFeeCeilingWei = estimatedFeeCeilingWei
        self.frameSummaries = frameSummaries
        self.sigHashHex = sigHashHex
        self.approvedIntentSha256 = approvedIntentSha256
        self.honestLabel = honestLabel
    }
    #endif

    public var senderFrames: [PqFramesFrameSummary] { frameSummaries.filter { $0.mode == .sender } }
    public var batchingDisclosure: String { atomicBatch ? PqFramesDisclosure.atomicBatchNotice : PqFramesDisclosure.nonAtomicBatchNotice }
}

public struct PqFramesPreflightDecision: Equatable, Sendable {
    public let isAllowed: Bool
    public let blockCode: String?
    public let disclosures: [String]
    public init(isAllowed: Bool, blockCode: String?, disclosures: [String]) {
        self.isAllowed = isAllowed
        self.blockCode = blockCode
        self.disclosures = disclosures
    }
}

public enum PqFramesClientPolicy {
    public static let blockedMainnetAndPublicTestnetChainIds: Set<UInt64> = [1, 8_453, 11_155_111]

    public static func evaluatePlanForSigning(
        plan: PqFramesIntentReviewModel, ownerAuthenticated: Bool, reviewedIntentSha256: String, reviewedSenderFrameCount: Int
    ) -> PqFramesPreflightDecision {
        func block(_ code: String) -> PqFramesPreflightDecision { .init(isAllowed: false, blockCode: code, disclosures: []) }
        if (plan.framesProfile == .daisugiDemo || plan.framesProfile == .eip8141ProofFrame), blockedMainnetAndPublicTestnetChainIds.contains(plan.chainId) {
            return block("frames_profile_not_activated")
        }
        guard plan.chainId == PqFramesDisclosure.pinnedDaisugiChainId, plan.framesProfile == .daisugiDemo else { return block("frames_profile_chain_mismatch") }
        guard plan.protocolVersion == PqFramesDisclosure.pinnedProtocolVersion else { return block("pq_signer_protocol_mismatch") }
        guard ownerAuthenticated else { return block("frames_owner_auth_required") }
        guard !plan.senderFrames.isEmpty, reviewedSenderFrameCount == plan.senderFrames.count else { return block("frames_incomplete_intent_review") }
        guard reviewedIntentSha256 == plan.approvedIntentSha256, !plan.approvedIntentSha256.isEmpty else { return block("pq_intent_changed_review_required") }
        var disclosures = [PqFramesDisclosure.honestSecurityLabel, plan.batchingDisclosure]
        if plan.includesFirstUseDeployment { disclosures.append(PqFramesDisclosure.firstUseDeploymentNotice) }
        return .init(isAllowed: true, blockCode: nil, disclosures: disclosures)
    }

    public static func summarizeReceipts(_ statuses: [PqFramesReceiptStatus]) -> PqFramesOutcomeSummary? {
        guard !statuses.isEmpty else { return nil }
        var ok: [Int] = [], rev: [Int] = [], skip: [Int] = []
        for (i, st) in statuses.enumerated() {
            switch st { case .succeeded: ok.append(i); case .reverted: rev.append(i); case .skippedAtomicBatch: skip.append(i) }
        }
        if rev.isEmpty && skip.isEmpty { return .allSucceeded(frameCount: statuses.count) }
        return ok.isEmpty ? .allFailed(revertedIndices: rev, skippedIndices: skip) : .partialRevert(succeededIndices: ok, revertedIndices: rev, skippedIndices: skip)
    }
}

public struct Eip8182DryRunInput: Equatable, Sendable {
    public var chainId: UInt64
    public var nullifiers: [String]
    public var expiryVerifyGas: UInt64
    public var recentRootVerifyGas: UInt64
    public var poolVerifyExecGas: UInt64
    public var poolVerifyStateGas: UInt64
    public var publishedTimestamp: UInt64
    public var frameExpiry: UInt64
    public var validUntil: UInt64
    public var maxRootAgeSecs: UInt64
    public var publicGasFeeWei: UInt64
    public var maxTxFeeWei: UInt64
    public var publicWithdrawToken: String
    public var publicWithdrawRecipient: String
    public var publicWithdrawAmountWei: UInt64
    public var includeTrailingClaim: Bool
    public var ownerAuthenticated: Bool
}

public struct Eip8182FrameSlotSummary: Equatable, Sendable, Identifiable {
    public let index: Int
    public let mode: PqFramesFrameMode
    public let flags: UInt8
    public let target: String
    public let execGas: UInt64
    public let stateGas: UInt64
    public let selectorHex: String?
    public let label: String

    public var id: Int { index }
}

public struct Eip8182DryRunSummary: Equatable, Sendable {
    public let chainId: UInt64
    public let profileId: String
    public let shieldedPool: String
    public let nonceSeq: UInt64
    public let sortedNullifiers: [String]
    public let verifyPrefixExecGas: UInt64
    public let verifyPrefixStateGas: UInt64
    public let publicWithdrawSummary: String
    public let frames: [Eip8182FrameSlotSummary]
    public let honestLabel: String
}

public struct Eip8182PolicyDecision: Equatable, Sendable {
    public let isAllowed: Bool
    public let blockCode: String?
    public let blockReason: String?
    public let disclosures: [String]
}

public enum Eip8182ClientPolicy {
    public static let blockedProductionChainIds = PqFramesClientPolicy.blockedMainnetAndPublicTestnetChainIds
    public static let allowedDevnetChainIds: Set<UInt64> = [
        PqFramesDisclosure.pinnedHegotaChainId,
        PqFramesDisclosure.pinnedDaisugiChainId,
        31_337,
    ]
    public static let maxVerifyExecGas: UInt64 = 100_000
    public static let maxVerifyStateGas: UInt64 = 500_000
    public static let defaultMaxRootAgeSecs: UInt64 = 3_600
    public static let singleUseNonceSeq: UInt64 = UInt64.max
    public static let zeroAddress = "0x0000000000000000000000000000000000000000"
    public static let expiryVerifierAddress = "0x81413f0cF12e9b6a49B1D0439E081c577D57FfFf"
    public static let recentRootAddress = "0x8272D9679689Ea2f307140CdF9002D27dC00Ffff"
    public static let provisionalShieldedPoolAddress = "0x0000000000000000000000000000000000081820"
    public static let leanPcsVerifierAddress = "0x0000000000000000000000000000000000008288"
    public static let profileId = "eip8182-draft-20261215-da5347cd"

    public static func syntheticDefaultInput(
        chainId: UInt64,
        publicWithdraw: Bool,
        includeTrailingClaim: Bool,
        ownerAuthenticated: Bool,
        simulateDuplicateNullifier: Bool = false,
        simulateVerifyGasOverCap: Bool = false
    ) -> Eip8182DryRunInput {
        let n1 = "0x" + String(repeating: "00", count: 31) + "64"
        let n2 = simulateDuplicateNullifier ? n1 : "0x" + String(repeating: "00", count: 31) + "c8"
        let n3 = "0x" + String(repeating: "00", count: 30) + "012c"
        let recipient = publicWithdraw ? "0xdededededededededededededededededededede" : zeroAddress
        let amountWei: UInt64 = publicWithdraw ? 500_000_000_000_000_000 : 0
        return Eip8182DryRunInput(
            chainId: chainId,
            nullifiers: [n3, n1, n2],
            expiryVerifyGas: 5_000,
            recentRootVerifyGas: 15_000,
            poolVerifyExecGas: simulateVerifyGasOverCap ? 80_001 : 80_000,
            poolVerifyStateGas: 293_760,
            publishedTimestamp: 1_797_254_880,
            frameExpiry: 1_797_256_680,
            validUntil: 1_797_262_080,
            maxRootAgeSecs: defaultMaxRootAgeSecs,
            publicGasFeeWei: 5_000_000_000_000_000,
            maxTxFeeWei: 4_200_000_000_000_000,
            publicWithdrawToken: zeroAddress,
            publicWithdrawRecipient: recipient,
            publicWithdrawAmountWei: amountWei,
            includeTrailingClaim: includeTrailingClaim,
            ownerAuthenticated: ownerAuthenticated
        )
    }

    private static func isHexBytes(_ value: String, byteCount: Int) -> Bool {
        value.hasPrefix("0x")
            && value.count == 2 + byteCount * 2
            && value.dropFirst(2).allSatisfy(\.isHexDigit)
    }

    private static func frameSlot(
        _ index: Int,
        _ mode: PqFramesFrameMode,
        _ flags: UInt8,
        _ target: String,
        exec: UInt64,
        state: UInt64 = 0,
        id: String? = nil,
        _ label: String
    ) -> Eip8182FrameSlotSummary {
        Eip8182FrameSlotSummary(
            index: index, mode: mode, flags: flags, target: target,
            execGas: exec, stateGas: state, selectorHex: id, label: label
        )
    }

    public static func evaluateSpend(
        _ input: Eip8182DryRunInput
    ) -> (Eip8182DryRunSummary, Eip8182PolicyDecision) {
        let normalizedNullifiers = input.nullifiers.map {
            $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        let (verifySum1, verifyOv1) = input.expiryVerifyGas.addingReportingOverflow(input.recentRootVerifyGas)
        let (verifyExecGas, verifyOv2) = verifySum1.addingReportingOverflow(input.poolVerifyExecGas)
        let verifyGasOverflow = verifyOv1 || verifyOv2
        var frames: [Eip8182FrameSlotSummary] = [
            frameSlot(0, .verify, 0x00, expiryVerifierAddress, exec: input.expiryVerifyGas, "EIP-8141 Expiry Verifier (frameExpiry check)"),
            frameSlot(1, .verify, 0x00, recentRootAddress, exec: input.recentRootVerifyGas, "EIP-8272 Recent Root Verifier (pool root freshness)"),
            frameSlot(2, .verify, 0x03, provisionalShieldedPoolAddress, exec: input.poolVerifyExecGas, state: input.poolVerifyStateGas, id: "0x01020304", "ShieldedPool.verifySpend (3 single-use EIP-8250 nullifiers)"),
            frameSlot(3, .sender, 0x00, provisionalShieldedPoolAddress, exec: 180_000, state: 250_000, id: "0x05060708", "ShieldedPool.settleSpend (commit outputs & public withdrawal)"),
            frameSlot(4, .proof, 0x00, leanPcsVerifierAddress, exec: 0, id: "0x11", "EIP-8288 DEP_VERIFY (leanPCS draft proof dependency)"),
        ]
        if input.includeTrailingClaim {
            frames.append(
                frameSlot(5, .default, 0x00, provisionalShieldedPoolAddress, exec: 55_000, id: "0x21c0b342", "ShieldedPool.claim (trailing DEFAULT pull-claim)")
            )
        }
        let withdrawSummary = input.publicWithdrawAmountWei > 0
            ? "\(PqFramesDisclosure.formatWeiDisplay(String(input.publicWithdrawAmountWei))) -> \(input.publicWithdrawRecipient)"
            : "Fully shielded (0 public withdrawal)"
        let summary = Eip8182DryRunSummary(
            chainId: input.chainId,
            profileId: profileId,
            shieldedPool: provisionalShieldedPoolAddress,
            nonceSeq: singleUseNonceSeq,
            sortedNullifiers: normalizedNullifiers.sorted(),
            verifyPrefixExecGas: verifyExecGas,
            verifyPrefixStateGas: input.poolVerifyStateGas,
            publicWithdrawSummary: withdrawSummary,
            frames: frames,
            honestLabel: PqFramesDisclosure.eip8182HonestLabel
        )

        func block(_ code: String, _ reason: String) -> (Eip8182DryRunSummary, Eip8182PolicyDecision) {
            (summary, Eip8182PolicyDecision(isAllowed: false, blockCode: code, blockReason: reason, disclosures: []))
        }

        if blockedProductionChainIds.contains(input.chainId) {
            return block("eip8182_not_activated_on_chain", "EIP-8182 devnet frame transactions are automatically blocked on Ethereum Mainnet (1), Base (8453), and Sepolia (11155111).")
        }
        guard allowedDevnetChainIds.contains(input.chainId) else {
            return block("eip8182_unknown_chain", "Chain \(input.chainId) is not a pinned EIP-8182 devnet profile.")
        }
        guard normalizedNullifiers.count == 3,
              normalizedNullifiers.allSatisfy({ isHexBytes($0, byteCount: 32) }),
              Set(normalizedNullifiers).count == 3 else {
            return block("eip8250_duplicate_or_invalid_nullifiers", "EIP-8182 requires exactly 3 distinct 32-byte EIP-8250 single-use nullifier keys.")
        }
        guard !verifyGasOverflow, verifyExecGas <= maxVerifyExecGas else {
            return block("eip8141_verify_gas_cap_exceeded", "Validation prefix execution gas exceeds EIP-8141 MAX_VERIFY_GAS (\(maxVerifyExecGas.formatted())).")
        }
        guard input.poolVerifyStateGas <= maxVerifyStateGas else {
            return block("eip8182_verify_state_gas_exceeded", "Validation prefix state gas (\(input.poolVerifyStateGas.formatted())) exceeds EIP-8182 cap (\(maxVerifyStateGas.formatted())).")
        }
        guard input.publicGasFeeWei >= input.maxTxFeeWei else {
            return block("eip8182_gas_fee_underfunded", "Declared publicGasFee must cover maxTxFeeWei.")
        }
        let (maxExpiry, expiryOverflow) = input.publishedTimestamp.addingReportingOverflow(input.maxRootAgeSecs)
        guard !expiryOverflow,
              input.frameExpiry > input.publishedTimestamp,
              input.frameExpiry <= maxExpiry,
              input.frameExpiry <= input.validUntil else {
            return block("eip8272_root_expiry_window_invalid", "frameExpiry must stay strictly inside the EIP-8272 recent-root freshness and validUntil window.")
        }
        let normToken = input.publicWithdrawToken.lowercased()
        let normRecipient = input.publicWithdrawRecipient.lowercased()
        let zeroWithdrawValid = input.publicWithdrawAmountWei == 0
            && normToken == zeroAddress
            && normRecipient == zeroAddress
        let nonzeroWithdrawValid = input.publicWithdrawAmountWei > 0
            && isHexBytes(normToken, byteCount: 20)
            && isHexBytes(normRecipient, byteCount: 20)
            && normRecipient != zeroAddress
        guard zeroWithdrawValid || nonzeroWithdrawValid else {
            return block("eip8182_public_withdrawal_invariant", "Public withdrawal must clear token and recipient when amount is zero, or specify a non-zero recipient when withdrawing.")
        }
        guard input.ownerAuthenticated else {
            return block("eip8182_owner_auth_required", "Owner Touch ID confirmation is required before approving an EIP-8182 spend plan.")
        }

        let chainDeploymentNotice: String = if input.chainId == PqFramesDisclosure.pinnedHegotaChainId {
            "On hegota-devnet-0 (705632405), only EIP-8141 Expiry Verifier is live on-chain; ShieldedPool, EIP-8250, and EIP-8272 are not yet deployed."
        } else if input.chainId == PqFramesDisclosure.pinnedDaisugiChainId {
            "Daisugi Devnet-0 (701563864) was retired Dec 14, 2026; offline structural dry-run only."
        } else {
            "Local test chain (31337) offline structural dry-run only."
        }
        let disclosures = [
            PqFramesDisclosure.eip8182HonestLabel,
            chainDeploymentNotice,
            "Requires ZK-WHIR over GF(2^128), MULFIELD in VERIFY frames, and keyed EIP-8250 mempool concurrency before production use.",
            "Automatically blocked on Ethereum Mainnet (1), Base (8453), and Sepolia (11155111).",
        ]
        return (summary, Eip8182PolicyDecision(isAllowed: true, blockCode: nil, blockReason: nil, disclosures: disclosures))
    }
}

public struct PqaiCrossLinkDescriptor: Equatable, Sendable, Identifiable {
    public let id: String
    public let title: String
    public let badge: String
    public let detail: String
    public let actionLabel: String

    public static let sealSepolia = Self(
        id: "seal",
        title: "SEAL (Sepolia) — Hash-Based SNARK Private Pool",
        badge: "Hash-Based SNARK · Sepolia",
        detail: "Post-quantum hash-based SNARK private pool on Sepolia (zero ASPs / viewing keys), Aave V3 earn, reclaimable/final sends, and RFQ quotes over Tor.",
        actionLabel: "Open SEAL (Sepolia)"
    )
}
