@testable import CloakChat
import Foundation
import Testing

@Suite("Experimental PQ LeanSPHINCS + EIP-8141 Frames — Dev-Gated Complete-Intent Review & Policy")
struct ShieldedWalletPqFramesTests {

    private func samplePlan(
        chainId: UInt64 = PqFramesDisclosure.pinnedDaisugiChainId,
        profile: PqFramesProfile = .daisugiDemo,
        protocolVersion: UInt32 = PqFramesDisclosure.pinnedProtocolVersion,
        includesFirstUseDeployment: Bool = true,
        atomicBatch: Bool = true
    ) -> PqFramesIntentReviewModel {
        var frames: [PqFramesFrameSummary] = [
            PqFramesFrameSummary(index: 0, mode: .proof, flags: 0, target: "0x6965C62Ad830067492f1b5528AAeF376a4AC4f76", valueWei: "0", calldataBytes: 7_804, selectorHex: nil, label: "LeanSPHINCS PROOF frame (7,740B signature)"),
        ]
        if includesFirstUseDeployment {
            frames.append(PqFramesFrameSummary(index: frames.count, mode: .default, flags: 0, target: "0x605C0B9e96313679805deF28e5CBDf11Bc6d7579", valueWei: "0", calldataBytes: 68, selectorHex: "0x8c279299", label: "First-use smart-account CREATE2 deployment"))
        }
        frames.append(contentsOf: [
            PqFramesFrameSummary(index: frames.count, mode: .verify, flags: 3, target: "0x1111111111111111111111111111111111111111", valueWei: "0", calldataBytes: 19, selectorHex: nil, label: "Verify LeanSPHINCS approval & self-paid fees"),
            PqFramesFrameSummary(index: frames.count + 1, mode: .sender, flags: atomicBatch ? 4 : 0, target: "0x2222222222222222222222222222222222222222", valueWei: "0", calldataBytes: 68, selectorHex: "0x095ea7b3", label: "Approve token spend"),
            PqFramesFrameSummary(index: frames.count + 2, mode: .sender, flags: 0, target: "0x3333333333333333333333333333333333333333", valueWei: "100000", calldataBytes: 4, selectorHex: "0x38ed1739", label: "Execute batched contract call"),
        ])
        return PqFramesIntentReviewModel(
            opId: "op_swift_review_1", chainId: chainId, framesProfile: profile, protocolVersion: protocolVersion,
            routingAddress: "0x1111111111111111111111111111111111111111",
            authorizedPqPubkeyHex: "0x" + String(repeating: "ab", count: 32),
            authorizedPqPubkeyFingerprint: String(repeating: "cd", count: 32),
            accountDeployed: !includesFirstUseDeployment, includesFirstUseDeployment: includesFirstUseDeployment,
            nonce: 0, atomicBatch: atomicBatch, feePayer: "0x1111111111111111111111111111111111111111",
            maxFeePerGasWei: 1_100_000_000, maxPriorityFeePerGasWei: 100_000_000,
            estimatedFeeCeilingWei: 1_815_000_000_000_000, frameSummaries: frames,
            sigHashHex: "0x" + String(repeating: "12", count: 32),
            approvedIntentSha256: String(repeating: "ef", count: 32),
            honestLabel: PqFramesDisclosure.honestSecurityLabel)
    }

    private func eval(_ plan: PqFramesIntentReviewModel, auth: Bool = true, sha: String? = nil, reviewed: Int? = nil) -> PqFramesPreflightDecision {
        PqFramesClientPolicy.evaluatePlanForSigning(
            plan: plan, ownerAuthenticated: auth,
            reviewedIntentSha256: sha ?? plan.approvedIntentSha256,
            reviewedSenderFrameCount: reviewed ?? plan.senderFrames.count)
    }

    @Test("Native Frames fails closed on Mainnet, Base, and Sepolia and mismatched PROTOCOL_VERSION")
    func capabilityAndVersionFailClosedGuards() {
        for blockedChain in [UInt64(1), 8_453, 11_155_111] {
            let decision = eval(samplePlan(chainId: blockedChain))
            #expect(!decision.isAllowed && decision.blockCode == "frames_profile_not_activated")
        }
        let verDecision = eval(samplePlan(protocolVersion: 4))
        #expect(!verDecision.isAllowed && verDecision.blockCode == "pq_signer_protocol_mismatch")
    }

    @Test("Complete-intent review blocks missing auth, partial sender review, and altered intent SHA-256")
    func completeIntentReviewAndHonestDisclosures() {
        let plan = samplePlan(includesFirstUseDeployment: true, atomicBatch: true)
        let unauth = eval(plan, auth: false)
        #expect(!unauth.isAllowed && unauth.blockCode == "frames_owner_auth_required")
        let partialReview = eval(plan, reviewed: 1)
        #expect(!partialReview.isAllowed && partialReview.blockCode == "frames_incomplete_intent_review")
        let drifted = eval(plan, sha: String(repeating: "00", count: 32))
        #expect(!drifted.isAllowed && drifted.blockCode == "pq_intent_changed_review_required")
        let ok = eval(plan)
        #expect(ok.isAllowed)
        #expect(ok.disclosures.contains(PqFramesDisclosure.honestSecurityLabel))
        #expect(ok.disclosures.contains(PqFramesDisclosure.atomicBatchNotice))
        #expect(ok.disclosures.contains(PqFramesDisclosure.firstUseDeploymentNotice))
    }

    @Test("Per-frame receipt summary never reports partial revert as clean success")
    func perFrameReceiptSummaryDistinguishesPartialRevert() {
        let allOk = PqFramesClientPolicy.summarizeReceipts([.succeeded, .succeeded, .succeeded])
        #expect(allOk == .allSucceeded(frameCount: 3) && allOk?.isCleanSuccess == true)
        let partial = PqFramesClientPolicy.summarizeReceipts([.succeeded, .succeeded, .reverted, .skippedAtomicBatch])
        #expect(partial == .partialRevert(succeededIndices: [0, 1], revertedIndices: [2], skippedIndices: [3]))
        #expect(partial?.isCleanSuccess == false && partial?.userFacingStatusLine.contains("PARTIAL REVERT") == true)
        let allFail = PqFramesClientPolicy.summarizeReceipts([.reverted, .skippedAtomicBatch])
        #expect(allFail == .allFailed(revertedIndices: [0], skippedIndices: [1]) && allFail?.isCleanSuccess == false)
    }

    @Test("Wire model decodes cloak-wallet pqFramesCapabilities JSON")
    func wireModelDecodesCapabilitiesReply() throws {
        let json = """
        {
          "chainId": 701563864,
          "nativeFrames": true,
          "allowedFramesProfiles": ["daisugi_demo"],
          "protocolVersion": 5,
          "signatureBytes": 7740,
          "publicKeyBytes": 32,
          "atomicBatching": true,
          "firstUseDeployment": true,
          "sponsorship": false,
          "poolCompatibility": false,
          "honestLabel": "Experimental post-quantum account signing (disposable software-held devnet keys)"
        }
        """
        let decoded = try JSONDecoder().decode(PqFramesCapabilitiesReply.self, from: Data(json.utf8))
        #expect(decoded.chainId == PqFramesDisclosure.pinnedDaisugiChainId)
        #expect(decoded.nativeFrames)
        #expect(decoded.allowedFramesProfiles == [.daisugiDemo])
        #expect(decoded.protocolVersion == PqFramesDisclosure.pinnedProtocolVersion)
        #expect(decoded.signatureBytes == PqFramesDisclosure.pinnedSignatureBytes)
        #expect(decoded.honestLabel == PqFramesDisclosure.honestSecurityLabel)
        #expect(decoded.daisugiManifest == nil)
    }

    @Test("Wire models decode full daisugiManifest and encode pqFramesPlanPreview request")
    func wireModelDecodesManifestAndEncodesPreviewRequest() throws {
        let manifest = PqFramesDaisugiManifest.pinned
        #expect(manifest.chainId == PqFramesDisclosure.pinnedDaisugiChainId)
        #expect(manifest.pinnedProtocolVersion == PqFramesDisclosure.pinnedProtocolVersion)
        let req = PqFramesPlanPreviewRequest(
            opId: "pqai-test-1",
            chainId: manifest.chainId,
            framesProfile: .daisugiDemo,
            authorizedPqPubkeyHex: "0x" + String(repeating: "ab", count: 32),
            accountDeployed: false,
            nonce: 0,
            maxFeePerGasWei: 1_100_000_000,
            maxPriorityFeePerGasWei: 100_000_000,
            maxFeeCeilingWei: 5_000_000_000_000_000,
            atomicBatch: true,
            calls: [
                PqFramesActionCallInput(
                    target: "0x2222222222222222222222222222222222222222",
                    valueWei: "0x0",
                    data: [0x09, 0x5e, 0xa7, 0xb3],
                    label: "Approve token spend"
                )
            ]
        )
        let encoded = try JSONEncoder().encode(req)
        let decoded = try JSONDecoder().decode(PqFramesPlanPreviewRequest.self, from: encoded)
        #expect(decoded == req)
    }

    @Test("Pinned Daisugi manifest addresses, wei display formatter, and chain/sender edge cases")
    func pinnedManifestWeiFormatterAndEdgeGuards() {
        let m = PqFramesDaisugiManifest.pinned
        for addr in [
            m.entryPoint,
            m.eip8141ExpiryVerifier,
            m.eip8250NonceManager,
            m.nativeVerifier,
            m.nativeFactory,
            m.nativeImplementation,
        ] {
            #expect(addr.hasPrefix("0x") && addr.count == 42)
        }
        #expect(m.pinnedLeanVmCommit.count == 40)

        #expect(PqFramesDisclosure.formatWeiDisplay("") == "0 wei")
        #expect(PqFramesDisclosure.formatWeiDisplay("   ") == "0 wei")
        #expect(PqFramesDisclosure.formatWeiDisplay("0") == "0 wei")
        #expect(PqFramesDisclosure.formatWeiDisplay("1000") == "\(UInt64(1000).formatted()) wei")
        let huge = PqFramesDisclosure.formatWeiDisplay("99999999999999999999999999999")
        #expect(huge == "9999999999…999999 wei")

        let unknownChain = eval(samplePlan(chainId: 999_999))
        #expect(!unknownChain.isAllowed && unknownChain.blockCode == "frames_profile_chain_mismatch")

        let nonAtomic = eval(samplePlan(includesFirstUseDeployment: false, atomicBatch: false))
        #expect(nonAtomic.isAllowed)
        #expect(nonAtomic.disclosures.contains(PqFramesDisclosure.nonAtomicBatchNotice))
        #expect(!nonAtomic.disclosures.contains(PqFramesDisclosure.firstUseDeploymentNotice))

        let noSenderPlan = PqFramesIntentReviewModel(
            opId: "op_no_sender",
            chainId: PqFramesDisclosure.pinnedDaisugiChainId,
            framesProfile: .daisugiDemo,
            protocolVersion: PqFramesDisclosure.pinnedProtocolVersion,
            routingAddress: "0x1111111111111111111111111111111111111111",
            authorizedPqPubkeyHex: "0x" + String(repeating: "ab", count: 32),
            authorizedPqPubkeyFingerprint: String(repeating: "cd", count: 32),
            accountDeployed: true,
            includesFirstUseDeployment: false,
            nonce: 0,
            atomicBatch: false,
            feePayer: "0x1111111111111111111111111111111111111111",
            maxFeePerGasWei: 1_000_000_000,
            maxPriorityFeePerGasWei: 100_000_000,
            estimatedFeeCeilingWei: 1_000_000,
            frameSummaries: [
                PqFramesFrameSummary(
                    index: 0, mode: .verify, flags: 3,
                    target: "0x1111111111111111111111111111111111111111",
                    valueWei: "0", calldataBytes: 19, selectorHex: nil, label: "Verify only"
                ),
            ],
            sigHashHex: "0x" + String(repeating: "12", count: 32),
            approvedIntentSha256: String(repeating: "ef", count: 32),
            honestLabel: PqFramesDisclosure.honestSecurityLabel
        )
        let noSenderDecision = eval(noSenderPlan, reviewed: 0)
        #expect(!noSenderDecision.isAllowed && noSenderDecision.blockCode == "frames_incomplete_intent_review")
    }

    @Test("PqaiEthereumView exposes SEAL (Sepolia) cross-link strictly under CLOAK_DEV_PRIVATE_FUNDS and never in PROD")
    func pqaiSealCrossLinkDevGateAndProdAbsence() throws {
        let appRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let viewSource = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/PqaiEthereumView.swift"),
            encoding: .utf8
        )
        let modelSource = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/CloakChat/ShieldedWalletPqFrames.swift"),
            encoding: .utf8
        )

        #expect(viewSource.hasPrefix("#if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV"))
        #expect(viewSource.contains("PqaiCrossLinkDescriptor.sealSepolia"))
        #expect(viewSource.contains("onSelectRail(.seal)"))

        // Verify every SEAL cross-link line in both files sits inside an active `#if CLOAK_DEV_PRIVATE_FUNDS` block.
        for (fileName, src) in [("PqaiEthereumView.swift", viewSource), ("ShieldedWalletPqFrames.swift", modelSource)] {
            var guardStack: [String] = []
            for line in src.components(separatedBy: .newlines) {
                let trimmed = line.trimmingCharacters(in: .whitespaces)
                if trimmed.hasPrefix("#if ") {
                    guardStack.append(trimmed)
                } else if trimmed.hasPrefix("#else") {
                    if !guardStack.isEmpty { guardStack[guardStack.count - 1] = "ELSE:" + guardStack[guardStack.count - 1] }
                } else if trimmed.hasPrefix("#endif") {
                    if !guardStack.isEmpty { guardStack.removeLast() }
                } else if trimmed.contains("sealSepolia") || trimmed.contains("onSelectRail(.seal)") || trimmed.contains("SEAL (Sepolia)") {
                    let strictlyDevPrivateFunds = guardStack.contains { $0 == "#if CLOAK_DEV_PRIVATE_FUNDS" }
                    #expect(strictlyDevPrivateFunds, "Unguarded SEAL reference in \(fileName): \(trimmed)")
                }
            }
        }

        #if CLOAK_DEV_PRIVATE_FUNDS
        let link = PqaiCrossLinkDescriptor.sealSepolia
        #expect(link.id == "seal")
        #expect(link.title.contains("SEAL (Sepolia)"))
        #expect(link.actionLabel == "Open SEAL (Sepolia)")
        #expect(link.detail.contains("hash-based SNARK"))
        #endif
    }
}
