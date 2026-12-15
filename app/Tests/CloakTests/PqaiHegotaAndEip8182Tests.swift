@testable import CloakChat
import Foundation
import Testing

@Suite("PQAI Ethereum — Hegota Devnet-0 Manifest & EIP-8182 ShieldedPool Offline Policy")
struct PqaiHegotaAndEip8182Tests {

    private func isHexPrefixed(_ value: String, byteCount: Int) -> Bool {
        value.hasPrefix("0x")
            && value.count == 2 + byteCount * 2
            && value.dropFirst(2).allSatisfy(\.isHexDigit)
    }

    @Test("Pinned Hegota Devnet-0 manifest carries live-verified chain ID, endpoints, genesis, and upstream commits")
    func hegotaPinnedManifestAddressesUrlsAndCommits() {
        let m = PqFramesHegotaManifest.pinned
        #expect(m.chainId == PqFramesDisclosure.pinnedHegotaChainId)
        #expect(m.chainId == 705_632_405)
        #expect(m.interoperatingExecutionClients == 7)
        #expect(isHexPrefixed(m.elGenesisBlockHash, byteCount: 32))
        #expect(isHexPrefixed(m.clGenesisValidatorsRoot, byteCount: 32))
        #expect(m.elGenesisBlockHash == "0x5007c225d6a8656c8d3e01ec3cfa9823490b8df1f5e3835999162d7bfc48a758")
        #expect(m.clGenesisValidatorsRoot == "0x6f6eb007bdee560cf5b6e71cc10e6f82a5609de5d86f00289eb095878a8807c1")

        for addr in [
            m.eip8141ExpiryVerifier,
            m.depositContract,
            m.create2Deployer,
            m.provisionalShieldedPool,
            m.eip8250NonceManager,
            m.eip8272RecentRoot,
        ] {
            #expect(isHexPrefixed(addr, byteCount: 20))
        }

        for endpoint in [m.rpcUrl, m.doraUrl, m.faucetUrl, m.portalUrl] {
            #expect(endpoint.hasPrefix("https://"))
            #expect(endpoint.contains("hegota-devnet-0.ethpandaops.io"))
        }

        for sha in [
            m.pinnedHegotaDevnetsCommit,
            m.pinnedEelsCommit,
            m.pinnedEthrexCommit,
            m.pinnedEip8141Commit,
            m.pinnedEip8182Commit,
        ] {
            let isHexSha = sha.allSatisfy(\.isHexDigit)
            #expect(sha.count == 40)
            #expect(isHexSha)
        }
    }

    @Test("EIP-8182 policy automatically blocks Mainnet, Base, Sepolia, and unknown chains")
    func eip8182BlocksMainnetBaseSepoliaAndUnknownChains() {
        for blockedChain in [UInt64(1), 8_453, 11_155_111] {
            let input = Eip8182ClientPolicy.syntheticDefaultInput(
                chainId: blockedChain,
                publicWithdraw: true,
                includeTrailingClaim: true,
                ownerAuthenticated: true
            )
            let (_, decision) = Eip8182ClientPolicy.evaluateSpend(input)
            #expect(!decision.isAllowed)
            #expect(decision.blockCode == "eip8182_not_activated_on_chain")
            #expect(decision.blockReason?.contains("Mainnet") == true)
        }

        let unknownInput = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: 999_999,
            publicWithdraw: false,
            includeTrailingClaim: false,
            ownerAuthenticated: true
        )
        let (_, unknownDecision) = Eip8182ClientPolicy.evaluateSpend(unknownInput)
        #expect(!unknownDecision.isAllowed)
        #expect(unknownDecision.blockCode == "eip8182_unknown_chain")
    }

    @Test("EIP-8182 offline dry-run verifies canonical 6-frame Hegota and 5-frame Daisugi spends with honest disclosures")
    func eip8182ValidHegotaAndDaisugiDryRuns() {
        let hegotaInput = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: PqFramesDisclosure.pinnedHegotaChainId,
            publicWithdraw: true,
            includeTrailingClaim: true,
            ownerAuthenticated: true
        )
        let (summary, decision) = Eip8182ClientPolicy.evaluateSpend(hegotaInput)
        #expect(decision.isAllowed)
        #expect(decision.blockCode == nil)
        #expect(summary.chainId == PqFramesDisclosure.pinnedHegotaChainId)
        #expect(summary.nonceSeq == UInt64.max)
        #expect(summary.verifyPrefixExecGas == 100_000)
        #expect(summary.verifyPrefixStateGas == 293_760)
        #expect(summary.sortedNullifiers == summary.sortedNullifiers.sorted())
        #expect(summary.frames.count == 6)
        #expect(summary.frames.map(\.mode) == [.verify, .verify, .verify, .sender, .proof, .default])
        #expect(decision.disclosures.contains(PqFramesDisclosure.eip8182HonestLabel))
        #expect(decision.disclosures.contains { $0.contains("not yet deployed") })
        #expect(decision.disclosures.contains { $0.contains("Mainnet (1)") })

        let daisugiInput = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: PqFramesDisclosure.pinnedDaisugiChainId,
            publicWithdraw: false,
            includeTrailingClaim: false,
            ownerAuthenticated: true
        )
        let (dSummary, dDecision) = Eip8182ClientPolicy.evaluateSpend(daisugiInput)
        #expect(dDecision.isAllowed)
        #expect(dSummary.frames.count == 5)
        #expect(dSummary.frames.map(\.mode) == [.verify, .verify, .verify, .sender, .proof])
        #expect(dSummary.publicWithdrawSummary.contains("Fully shielded"))
        #expect(dDecision.disclosures.contains { $0.contains("retired Dec 14, 2026") })
    }

    @Test("EIP-8182 policy rejects duplicate/invalid nullifiers, gas cap/overflow, root expiry, withdrawal, fee, and auth faults")
    func eip8182RejectsAdversarialInputs() {
        let dup = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: PqFramesDisclosure.pinnedHegotaChainId,
            publicWithdraw: true,
            includeTrailingClaim: true,
            ownerAuthenticated: true,
            simulateDuplicateNullifier: true
        )
        #expect(Eip8182ClientPolicy.evaluateSpend(dup).1.blockCode == "eip8250_duplicate_or_invalid_nullifiers")

        let overCap = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: PqFramesDisclosure.pinnedHegotaChainId,
            publicWithdraw: true,
            includeTrailingClaim: true,
            ownerAuthenticated: true,
            simulateVerifyGasOverCap: true
        )
        #expect(Eip8182ClientPolicy.evaluateSpend(overCap).1.blockCode == "eip8141_verify_gas_cap_exceeded")

        let noAuth = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: PqFramesDisclosure.pinnedHegotaChainId,
            publicWithdraw: true,
            includeTrailingClaim: true,
            ownerAuthenticated: false
        )
        #expect(Eip8182ClientPolicy.evaluateSpend(noAuth).1.blockCode == "eip8182_owner_auth_required")

        let base = Eip8182ClientPolicy.syntheticDefaultInput(
            chainId: PqFramesDisclosure.pinnedHegotaChainId,
            publicWithdraw: false,
            includeTrailingClaim: false,
            ownerAuthenticated: true
        )

        var gasOverflow = base
        gasOverflow.expiryVerifyGas = UInt64.max
        gasOverflow.recentRootVerifyGas = 10
        gasOverflow.poolVerifyExecGas = 0
        #expect(Eip8182ClientPolicy.evaluateSpend(gasOverflow).1.blockCode == "eip8141_verify_gas_cap_exceeded")

        var badNullifierHex = base
        badNullifierHex.nullifiers[0] = "0x" + String(repeating: "zz", count: 32)
        #expect(Eip8182ClientPolicy.evaluateSpend(badNullifierHex).1.blockCode == "eip8250_duplicate_or_invalid_nullifiers")

        var stateGasOver = base
        stateGasOver.poolVerifyStateGas = Eip8182ClientPolicy.maxVerifyStateGas + 1
        #expect(Eip8182ClientPolicy.evaluateSpend(stateGasOver).1.blockCode == "eip8182_verify_state_gas_exceeded")

        var underfunded = base
        underfunded.publicGasFeeWei = base.maxTxFeeWei - 1
        #expect(Eip8182ClientPolicy.evaluateSpend(underfunded).1.blockCode == "eip8182_gas_fee_underfunded")

        var staleRoot = base
        staleRoot.frameExpiry = base.publishedTimestamp + base.maxRootAgeSecs + 1
        #expect(Eip8182ClientPolicy.evaluateSpend(staleRoot).1.blockCode == "eip8272_root_expiry_window_invalid")

        var badZeroWithdraw = base
        badZeroWithdraw.publicWithdrawRecipient = "0xdededededededededededededededededededede"
        badZeroWithdraw.publicWithdrawAmountWei = 0
        #expect(Eip8182ClientPolicy.evaluateSpend(badZeroWithdraw).1.blockCode == "eip8182_public_withdrawal_invariant")

        var badNonzeroWithdraw = base
        badNonzeroWithdraw.publicWithdrawAmountWei = 1
        badNonzeroWithdraw.publicWithdrawRecipient = Eip8182ClientPolicy.zeroAddress
        #expect(Eip8182ClientPolicy.evaluateSpend(badNonzeroWithdraw).1.blockCode == "eip8182_public_withdrawal_invariant")
    }

    @Test("PQAI Ethereum UI sources contain zero public fail-closed copy and wire Hegota + EIP-8182")
    func pqaiSourcesHonestCopyAndHegotaWiring() throws {
        let appRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let paths = [
            "Sources/RegentsCloak/PqaiEthereumView.swift",
            "Sources/RegentsCloak/PqaiEthereumSession.swift",
            "Sources/CloakChat/ShieldedWalletPqFrames.swift",
        ]
        for rel in paths {
            let text = try String(contentsOf: appRoot.appendingPathComponent(rel), encoding: .utf8)
            let lowered = text.lowercased()
            #expect(!lowered.contains("fail-closed"), "Banned public copy in \(rel)")
            #expect(!lowered.contains("fail closed"), "Banned public copy in \(rel)")
            #expect(!lowered.contains("failing closed"), "Banned public copy in \(rel)")
        }

        let viewText = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/PqaiEthereumView.swift"),
            encoding: .utf8
        )
        #expect(viewText.contains("Hegota Devnet-0"))
        #expect(viewText.contains("EIP-8182 ShieldedPool Dry-Run & Policy Verifier"))
        #expect(viewText.contains(".textSelection(.enabled)"))
    }
}
