@testable import CloakChat
import Foundation
import Testing

@Suite("Track 2 Native Wallet-Signer Upgrade — Clear-Signing, Mutation Guard, Safe Vault, USB HID & Break-UI")
struct WalletSignerUpgradeTests {
    private static let usdc = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"
    private static let cowRelayer = "0xC92E8bdf79f0507f65a392b0ab4667716BFE0110"
    private static let otherAddr = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"

    private func makePreview(
        tx: ClearSignUnsignedTx,
        action: String = "Approve spending",
        summary: String = "Approve CoW VaultRelayer to spend 100 USDC",
        verified: Bool = true,
        risks: [ClearSignRiskFlag] = [],
        simulation: ClearSignSimulationReport? = nil,
        requiresAck: Bool = false
    ) throws -> ClearSignPreviewResponse {
        let digest = try #require(WalletClearSignGuard.txFieldsDigestHex(for: tx))
        let intent = ClearSignHumanIntent(
            actionSummary: summary, chainId: tx.chainId, recipientDisplay: Self.cowRelayer,
            assetSymbol: "USDC", amountDecimal: "100000000", maxNetworkFeeWei: "130000000000000",
            protocolProfileId: "cloak-eip1559-erc7730/v1", cryptoPosture: nil
        )
        let binding = ClearSignReviewBinding(
            chainId: tx.chainId,
            txSigningHashHex: "0x" + String(repeating: "11", count: 32),
            txFieldsDigestHex: digest,
            localClearSigningDigestHex: "0x" + String(repeating: "22", count: 32),
            humanIntent: intent,
            requiresExplicitRiskAck: requiresAck
        )
        let decoded = ClearSignDecodedIntent(
            protocol: verified ? "ERC-20" : "Unverified Contract", action: action, summary: summary,
            selectorHex: String(tx.dataHex.prefix(10)), target: tx.to, targetLabel: nil,
            spenderOrRecipient: Self.cowRelayer, tokenSymbol: verified ? "USDC" : nil,
            amountRaw: "100000000", amountFormatted: "100 USDC",
            verifiedDescriptor: verified, blindCalldataWarning: !verified, subcalls: nil
        )
        return ClearSignPreviewResponse(decoded: decoded, risks: risks, binding: binding, simulation: simulation, requiresExplicitRiskAck: requiresAck)
    }

    @Test("Risk escalation gates unlimited approvals, proxy calls, blind calldata, and offline mode fail-closed")
    func riskEscalationAndOfflineGates() throws {
        let tx = ClearSignUnsignedTx(chainId: 1, nonce: 4, to: Self.usdc, valueWei: "0", dataHex: "0x095ea7b3000000000000000000000000c92e8bdf79f0507f65a392b0ab4667716bfe01100000000000000000000000000000000000000000000000000000000000000000")

        // 1. Clean revoke: approved when online, blocked when offline
        let cleanRevoke = try makePreview(tx: tx, action: "Revoke approval", summary: "Revoke USDC allowance for CoW VaultRelayer", risks: [], requiresAck: false)
        #expect(WalletClearSignGuard.highestRisk(in: cleanRevoke) == nil)
        #expect(WalletClearSignGuard.canApprove(preview: cleanRevoke, tx: tx, isOffline: false, riskAcknowledged: false))
        #expect(!WalletClearSignGuard.canApprove(preview: cleanRevoke, tx: tx, isOffline: true, riskAcknowledged: true))
        #expect(WalletClearSignGuard.approveDisabledReason(preview: cleanRevoke, tx: tx, isOffline: true, riskAcknowledged: true)?.contains("Offline") == true)

        // 2. Unlimited approval -> Critical risk requires explicit checkbox ack
        let unlimFlag = ClearSignRiskFlag(severity: .critical, code: "unlimited_approval", title: "Unlimited token approval", detail: "Grants unlimited spending.")
        let unlimPreview = try makePreview(tx: tx, risks: [unlimFlag], requiresAck: true)
        #expect(WalletClearSignGuard.highestRisk(in: unlimPreview) == .critical)
        #expect(!WalletClearSignGuard.canApprove(preview: unlimPreview, tx: tx, isOffline: false, riskAcknowledged: false))
        #expect(WalletClearSignGuard.canApprove(preview: unlimPreview, tx: tx, isOffline: false, riskAcknowledged: true))

        // 3. Unverified blind calldata -> Critical risk requires explicit checkbox ack
        let blindFlag = ClearSignRiskFlag(severity: .critical, code: "unverified_blind_calldata", title: "Unverified blind calldata", detail: "Unknown selector.")
        let blindPreview = try makePreview(tx: tx, action: "Blind calldata", verified: false, risks: [blindFlag], requiresAck: true)
        #expect(blindPreview.decoded.blindCalldataWarning)
        #expect(!WalletClearSignGuard.canApprove(preview: blindPreview, tx: tx, isOffline: false, riskAcknowledged: false))
    }

    @Test("Ambire mutation guard detects single-field mutations across every EIP-1559 tx field")
    func ambireMutationGuardRejectsEveryFieldChange() throws {
        let base = ClearSignUnsignedTx(
            chainId: 1, nonce: 7, maxPriorityFeePerGasWei: "1500000000", maxFeePerGasWei: "30000000000",
            gasLimit: 120_000, to: Self.usdc, valueWei: "0", dataHex: "0x095ea7b3"
        )
        let preview = try makePreview(tx: base)
        #expect(!WalletClearSignGuard.isMutated(tx: base, against: preview.binding))
        #expect(WalletClearSignGuard.canApprove(preview: preview, tx: base, isOffline: false, riskAcknowledged: true))

        func mutated(_ transform: (inout ClearSignUnsignedTx) -> Void) -> ClearSignUnsignedTx {
            var copy = base
            transform(&copy)
            return copy
        }
        let mutations: [(String, ClearSignUnsignedTx)] = [
            ("to", mutated { $0.to = Self.otherAddr }),
            ("valueWei", mutated { $0.valueWei = "1" }),
            ("dataHex", mutated { $0.dataHex = "0x095ea7b4" }),
            ("chainId", mutated { $0.chainId = 8453 }),
            ("nonce", mutated { $0.nonce = 8 }),
            ("gasLimit", mutated { $0.gasLimit = 120_001 }),
            ("maxFeePerGasWei", mutated { $0.maxFeePerGasWei = "30000000001" }),
            ("maxPriorityFeePerGasWei", mutated { $0.maxPriorityFeePerGasWei = "1500000001" }),
        ]

        for (label, mutated) in mutations {
            #expect(WalletClearSignGuard.isMutated(tx: mutated, against: preview.binding), "Mutating \(label) must be detected")
            #expect(!WalletClearSignGuard.canApprove(preview: preview, tx: mutated, isOffline: false, riskAcknowledged: true), "Mutating \(label) must block approval")
            #expect(WalletClearSignGuard.approveDisabledReason(preview: preview, tx: mutated, isOffline: false, riskAcknowledged: true)?.contains("changed after review") == true)
        }
    }

    @Test("Ledger 0x04 EIP-1559 chunking, 0x0C EIP-712 APDU, signature parser, Trezor 452/464, and honest disclosure")
    func hardwareTxAndEip712FramingAndDisclosure() throws {
        // Rejects non-0x02 EIP-1559 prefix
        #expect(LedgerHIDFramer.signTransactionAPDUs(accountIndex: 0, unsignedEip1559: Data([0x01, 0xaa])) == nil)

        // Multi-chunk 0x04 EIP-1559 (> 255 bytes -> P1=0x00 then P1=0x80)
        let eip1559 = Data([0x02]) + Data(repeating: 0xab, count: 320)
        let txApdus = try #require(LedgerHIDFramer.signTransactionAPDUs(accountIndex: 0, unsignedEip1559: eip1559))
        #expect(txApdus.count >= 2)
        #expect(txApdus[0].prefix(4) == Data([0xE0, 0x04, 0x00, 0x00]))
        #expect(txApdus[1].prefix(4) == Data([0xE0, 0x04, 0x80, 0x00]))
        let hid = LedgerHIDFramer.frameHIDPackets(apdu: txApdus[0])
        #expect(LedgerHIDFramer.unframeHIDPackets(hid) == txApdus[0])
        // Continuation packet channel and tag MUST be validated (P1-2)
        #expect(hid.count >= 2)
        var badChannel = hid
        badChannel[1][0] = 0x02
        #expect(LedgerHIDFramer.unframeHIDPackets(badChannel) == nil)
        var badTag = hid
        badTag[1][2] = 0x06
        #expect(LedgerHIDFramer.unframeHIDPackets(badTag) == nil)

        // Single-APDU 0x0C EIP-712 (rejects bad hash lengths)
        #expect(LedgerHIDFramer.signEIP712APDU(accountIndex: 0, domainHash: Data([1, 2]), messageHash: Data(repeating: 2, count: 32)) == nil)
        let eip712 = try #require(LedgerHIDFramer.signEIP712APDU(accountIndex: 0, domainHash: Data(repeating: 0x11, count: 32), messageHash: Data(repeating: 0x22, count: 32)))
        #expect(eip712.prefix(5) == Data([0xE0, 0x0C, 0x00, 0x00, 85]))
        #expect(eip712.count == 90)

        // Signature parser: valid (v=0 -> 27), user cancel 6985, short, zero r/s, invalid v
        let validResp = Data([0x00]) + Data(repeating: 0x33, count: 32) + Data(repeating: 0x44, count: 32) + Data([0x90, 0x00])
        let parsed = try #require(LedgerHIDFramer.parseSignatureResponse(validResp))
        #expect(parsed.count == 65 && parsed[64] == 27)
        #expect(LedgerHIDFramer.parseSignatureResponse(Data([0x69, 0x85])) == nil)
        #expect(LedgerHIDFramer.parseSignatureResponse(Data(repeating: 0, count: 65) + Data([0x90, 0x00])) == nil)
        #expect(LedgerHIDFramer.parseSignatureResponse(Data([0x63]) + Data(repeating: 1, count: 64) + Data([0x90, 0x00])) == nil)

        // Trezor message types & framing
        #expect(TrezorWireFramer.msgEthereumSignTx == 58)
        #expect(TrezorWireFramer.msgEthereumSignTxEIP1559 == 452)
        #expect(TrezorWireFramer.msgEthereumSignTypedHash == 464)
        let tPkts = TrezorWireFramer.frameWireMessage(messageType: TrezorWireFramer.msgEthereumSignTxEIP1559, payload: Data([0x08, 0x01]))
        #expect(tPkts.count == 1 && tPkts[0].prefix(5) == Data([0x3F, 0x23, 0x23, 0x01, 0xC4]))

        // Honest physical-hardware disclosure preserved
        #expect(ShieldedHardwareDisclosure.txSigningNotice.contains("NOT yet been independently verified on real hardware"))
    }

    @Test("Break-UI worst-case states: long ENS names, uint256.max, failed simulation revert, empty allowances, and DeFi seam")
    func breakUIWorstCaseStatesAndDeFiCatalog() throws {
        let longEns = "treasury-operations-2026.very-long-community-governance-multisig.eth"
        let hugeTx = ClearSignUnsignedTx(
            chainId: 1, nonce: 999_999, maxPriorityFeePerGasWei: "500000000000", maxFeePerGasWei: "900000000000",
            gasLimit: 8_000_000, to: Self.usdc, valueWei: "115792089237316195423570985008687907853269984665640564039457584007913129639935",
            dataHex: "0x", ensName: longEns
        )
        // uint256.max value hashes cleanly without overflow; zero chainId or gasLimit < 21,000 fail closed (P1-4)
        #expect(WalletClearSignGuard.txFieldsDigestHex(for: hugeTx)?.hasPrefix("0x") == true)
        var zeroChainTx = hugeTx
        zeroChainTx.chainId = 0
        #expect(WalletClearSignGuard.txFieldsDigestHex(for: zeroChainTx) == nil)
        var lowGasTx = hugeTx
        lowGasTx.gasLimit = 20_999
        #expect(WalletClearSignGuard.txFieldsDigestHex(for: lowGasTx) == nil)
        let failedSim = ClearSignSimulationReport(
            status: "reverted", routedViaTor: true, recipientIsContract: true, ensResolvedAddress: Self.otherAddr,
            revertReason: "ERC20: insufficient allowance", tokenBalanceRaw: nil, currentAllowanceRaw: nil,
            outflowSummary: "Revert test"
        )
        let simFlag = ClearSignRiskFlag(severity: .high, code: "simulation_reverted", title: "Transaction simulation reverted", detail: "ERC20: insufficient allowance")
        let simPreview = try makePreview(tx: hugeTx, risks: [simFlag], simulation: failedSim, requiresAck: true)
        #expect(simPreview.simulation?.revertReason == "ERC20: insufficient allowance")
        #expect(WalletClearSignGuard.highestRisk(in: simPreview) == .high)
        #expect(!WalletClearSignGuard.canApprove(preview: simPreview, tx: hugeTx, isOffline: false, riskAcknowledged: false))

        let entry = WalletAllowanceEntry(
            chainId: 1, token: Self.usdc, tokenSymbol: "USDC", tokenDecimals: 6,
            spender: Self.cowRelayer, spenderLabel: longEns,
            allowanceRaw: "115792089237316195423570985008687907853269984665640564039457584007913129639935",
            allowanceFormatted: "UNLIMITED (uint256.max) USDC", isUnlimited: true, ownerBalanceRaw: nil
        )
        #expect(entry.isUnlimited && entry.id.contains(Self.usdc.lowercased()))
        #expect(
            WalletDeFiModuleDescriptor.catalog.contains(where: {
                $0.id == "allowance-revoker" && $0.isActive && $0.statusLabel == "Live scan · live revoke"
            })
        )
        #expect(WalletDeFiModuleDescriptor.catalog.allSatisfy { $0.isActive })

        // Phase 2 mainnet opt-in safety posture: testchain & Sepolia allowed by default; mainnet blocked until opted in
        #expect(WalletClearSignGuard.isMainnetChain(1) && WalletClearSignGuard.isMainnetChain(8_453))
        #expect(!WalletClearSignGuard.isMainnetChain(31_337) && !WalletClearSignGuard.isMainnetChain(11_155_111))
        let mainnetTx = ClearSignUnsignedTx(chainId: 1, nonce: 1, to: Self.usdc, valueWei: "0", dataHex: "0x")
        let mainnetClean = try makePreview(tx: mainnetTx, risks: [], requiresAck: false)
        #expect(!WalletClearSignGuard.canApprove(preview: mainnetClean, tx: mainnetTx, isOffline: false, riskAcknowledged: false, allowMainnet: false, isPreviewOnly: false))
        #expect(WalletClearSignGuard.canApprove(preview: mainnetClean, tx: mainnetTx, isOffline: false, riskAcknowledged: false, allowMainnet: true, isPreviewOnly: false))
        #expect(WalletClearSignGuard.canApprove(preview: mainnetClean, tx: mainnetTx, isOffline: false, riskAcknowledged: false, allowMainnet: false, isPreviewOnly: true))
        let sepoliaTx = ClearSignUnsignedTx(chainId: 11_155_111, nonce: 1, to: Self.usdc, valueWei: "0", dataHex: "0x")
        let sepoliaClean = try makePreview(tx: sepoliaTx, risks: [], requiresAck: false)
        #expect(WalletClearSignGuard.canApprove(preview: sepoliaClean, tx: sepoliaTx, isOffline: false, riskAcknowledged: false, allowMainnet: false, isPreviewOnly: false))

        // Watchdog P1-4b: Safe policy owner-quorum escalation with empty `risks: []` MUST still surface warning and gate risk ack
        let safePolicyPreview = SafeTxPreviewResponse(
            domainSeparatorHex: "0x" + String(repeating: "aa", count: 32),
            structHashHex: "0x" + String(repeating: "bb", count: 32),
            safeTxHashHex: "0x" + String(repeating: "cc", count: 32),
            decoded: sepoliaClean.decoded,
            risks: [],
            binding: ClearSignReviewBinding(
                chainId: 11_155_111,
                txSigningHashHex: "0x" + String(repeating: "cc", count: 32),
                txFieldsDigestHex: "0x" + String(repeating: "bb", count: 32),
                localClearSigningDigestHex: "0x" + String(repeating: "dd", count: 32),
                humanIntent: sepoliaClean.binding.humanIntent,
                requiresExplicitRiskAck: true
            ),
            policyDecision: SafePolicyDecisionModel(
                allowedWithinDailyCap: false,
                requiresOwnerQuorum: true,
                blocked: false,
                signerTier: "owner_quorum_required",
                reason: "Spend exceeds Zodiac daily cap; Safe owner quorum required."
            ),
            requiresExplicitRiskAck: true
        )
        let adaptedSafe = safePolicyPreview.asClearSignPreview(displayTx: sepoliaTx)
        #expect(adaptedSafe.requiresExplicitRiskAck == true)
        #expect(adaptedSafe.risks.contains(where: { $0.code == "safe_policy_escalation" && $0.detail.contains("daily cap") }))
        #expect(!WalletClearSignGuard.canApprove(preview: adaptedSafe, tx: sepoliaTx, isOffline: false, riskAcknowledged: false, allowMainnet: false, isPreviewOnly: false))
        #expect(WalletClearSignGuard.canApprove(preview: adaptedSafe, tx: sepoliaTx, isOffline: false, riskAcknowledged: true, allowMainnet: false, isPreviewOnly: false))
    }

    @Test("Live Rust cloak-wallet subprocess RPC round-trip: clearSignPreview, allowanceRevokeBuild, safeTxPreview, hardwareSignTx, and LocalOnly block")
    func liveRustSubprocessSignerUpgradeRoundTrip() throws {
        let repoRoot = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let localCandidates = [
            repoRoot.appending(path: "wallet/target/debug/cloak-wallet"),
            repoRoot.appending(path: "wallet/target/release/cloak-wallet"),
        ]
        guard let binary = localCandidates.first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) ?? locateCompiledWalletBinary() else {
            return
        }

        func rpc(_ jsonLine: String, envOverrides: [String: String] = [:]) throws -> [String: Any] {
            let proc = Process()
            proc.executableURL = binary
            if !envOverrides.isEmpty {
                var env = ProcessInfo.processInfo.environment
                for (k, v) in envOverrides {
                    env[k] = v
                }
                proc.environment = env
            }
            let inPipe = Pipe()
            let outPipe = Pipe()
            proc.standardInput = inPipe
            proc.standardOutput = outPipe
            proc.standardError = FileHandle.nullDevice
            try proc.run()
            try inPipe.fileHandleForWriting.write(contentsOf: Data((jsonLine + "\n").utf8))
            try inPipe.fileHandleForWriting.close()
            proc.waitUntilExit()
            #expect(proc.terminationStatus == 0)
            let rawOut = String(decoding: outPipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            let line = try #require(rawOut.split(separator: "\n").first)
            return try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        }

        // 1. clearSignPreview on unlimited ERC-20 approve -> Swift txFieldsDigestHex matches Rust byte-for-byte!
        let unlimData = "0x095ea7b3000000000000000000000000c92e8bdf79f0507f65a392b0ab4667716bfe0110ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
        let tx = ClearSignUnsignedTx(chainId: 1, nonce: 7, maxPriorityFeePerGasWei: "1500000000", maxFeePerGasWei: "30000000000", gasLimit: 120_000, to: Self.usdc, valueWei: "0", dataHex: unlimData)
        let previewReqJSON = String(decoding: try ClearSignPreviewRequest(tx: tx, simulate: false).encodeRPC(), as: UTF8.self)
        let pObj = try rpc("{\"op\":\"clearSignPreview\"," + String(previewReqJSON.dropFirst()))
        let pResp = try ClearSignPreviewResponse.decodeRPC(try JSONSerialization.data(withJSONObject: try #require(pObj["ok"])))
        #expect(pResp.requiresExplicitRiskAck == true)
        #expect(pResp.risks.contains(where: { $0.code == "unlimited_approval" && $0.severity == .critical }))
        #expect(WalletClearSignGuard.txFieldsDigestHex(for: tx)?.lowercased() == pResp.binding.txFieldsDigestHex.lowercased())
        #expect(!WalletClearSignGuard.isMutated(tx: tx, against: pResp.binding))
        var tampered = tx
        tampered.nonce += 1
        #expect(WalletClearSignGuard.isMutated(tx: tampered, against: pResp.binding))

        // 2. LocalOnly simulation MUST fail closed
        let locReqJSON = String(decoding: try ClearSignPreviewRequest(tx: tx, simulate: true, securityProfile: "localOnly").encodeRPC(), as: UTF8.self)
        let locObj = try rpc("{\"op\":\"clearSignPreview\"," + String(locReqJSON.dropFirst()))
        let locErr = try #require(locObj["error"] as? [String: Any])
        #expect((locErr["code"] as? String) == "rejected")

        // 3. allowanceRevokeBuild produces exact approve(spender, 0)
        let revReqJSON = String(decoding: try WalletAllowanceRevokeBuildRequest(chainId: 1, token: Self.usdc, spender: Self.cowRelayer, nonce: 3).encodeRPC(), as: UTF8.self)
        let rObj = try rpc("{\"op\":\"allowanceRevokeBuild\"," + String(revReqJSON.dropFirst()))
        let rResp = try WalletAllowanceRevokeBuildResponse.decodeRPC(try JSONSerialization.data(withJSONObject: try #require(rObj["ok"])))
        #expect(rResp.preview.decoded.action == "Revoke approval")
        #expect(rResp.preview.decoded.amountRaw == "0")
        #expect(rResp.preview.requiresExplicitRiskAck == false)

        // 4. safeTxPreview matches official Safe v1.4.1 golden vector & rejects arbitrary delegatecall (operation=1)
        let safeGolden = SafeTxInputModel(
            chainId: 4, safeAddress: "0x2B0b9cBDA3D7b0F760187c52A8FFB18C48E5d96A",
            to: "0x79613FD49472C3C7a32188e45ff00e7bdC8a897d", valueWei: "2", dataHex: "0x1212", operation: 0,
            gasToken: "0xFA995c7a0d32A4e7497508a5C380369BE8dB49Db", refundReceiver: "0x6b92f5E5360bfCa8F5d3FcE65D87382967847983", nonce: 17
        )
        let sReqJSON = String(decoding: try SafeTxPreviewRequest(safeTx: safeGolden).encodeRPC(), as: UTF8.self)
        let sObj = try rpc("{\"op\":\"safeTxPreview\"," + String(sReqJSON.dropFirst()))
        let sResp = try SafeTxPreviewResponse.decodeRPC(try JSONSerialization.data(withJSONObject: try #require(sObj["ok"])))
        #expect(sResp.safeTxHashHex.lowercased() == "0x01d42a801ac44d3ebd43592be980dea0756d7f7b27d718d3016a42ea7ce85587")

        let badSafe = SafeTxInputModel(chainId: 1, safeAddress: Self.otherAddr, to: Self.usdc, operation: 1, nonce: 0)
        let badSJSON = String(decoding: try SafeTxPreviewRequest(safeTx: badSafe).encodeRPC(), as: UTF8.self)
        let badSObj = try rpc("{\"op\":\"safeTxPreview\"," + String(badSJSON.dropFirst()))
        #expect((badSObj["error"] as? [String: Any])?["code"] as? String == "rejected")

        // 5. hardwareSignTx returns USB Ledger 0x04 HID packets + honest disclosure & blocks Bluetooth
        let hwReq = HardwareSignTxRequest(
            vendor: "ledger", model: "nano_x", transport: "usb_hid", firmwareVersion: "2.2.4", appVersion: "1.12.0",
            accountIndex: 0, deviceAddress: Self.otherAddr, binding: pResp.binding, tx: tx
        )
        let hwJSON = String(decoding: try hwReq.encodeRPC(), as: UTF8.self)
        let hwObj = try rpc("{\"op\":\"hardwareSignTx\"," + String(hwJSON.dropFirst()))
        let hwResp = try HardwareSignTxResponse.decodeRPC(try JSONSerialization.data(withJSONObject: try #require(hwObj["ok"])))
        #expect(hwResp.signingKind == "eip1559_tx" && !hwResp.hidPacketsHex.isEmpty && !hwResp.signatureVerified)
        #expect(hwResp.disclosureSummary.contains("NOT yet been independently verified on real hardware"))

        let bleReq = HardwareSignTxRequest(
            vendor: "ledger", model: "nano_x", transport: "bluetooth", firmwareVersion: "2.2.4", appVersion: "1.12.0",
            accountIndex: 0, deviceAddress: Self.otherAddr, binding: pResp.binding, tx: tx
        )
        let bleJSON = String(decoding: try bleReq.encodeRPC(), as: UTF8.self)
        let bleObj = try rpc("{\"op\":\"hardwareSignTx\"," + String(bleJSON.dropFirst()))
        #expect((bleObj["error"] as? [String: Any])?["code"] as? String == "rejected")

        // 6. P1-4 Tor honesty: HTTPS_PROXY with CLOAK_WALLET_TOR_ACTIVE=0 (direct-clearnet tunnel) MUST NOT pass Tor gate
        let directSimJSON = String(
            decoding: try ClearSignPreviewRequest(tx: tx, simulate: true, securityProfile: "privateCloud").encodeRPC(),
            as: UTF8.self
        )
        let directSimObj = try rpc(
            "{\"op\":\"clearSignPreview\"," + String(directSimJSON.dropFirst()),
            envOverrides: ["HTTPS_PROXY": "http://127.0.0.1:9999", "CLOAK_WALLET_TOR_ACTIVE": "0"]
        )
        #expect((directSimObj["error"] as? [String: Any])?["code"] as? String == "rejected")

        // 7. Phase 2 defiBuildPlan live subprocess round-trip (Stake ETH Lido + CoW TWAP Safe atomic batch)
        let lidoJson = """
        {"op":"defiBuildPlan","module":"stake_eth","action":"lido_stake","chainId":1,"from":"\(Self.otherAddr)","amountRaw":"100000000000000000","nonce":1,"simulate":false}
        """
        let lidoResp = try rpc(lidoJson)
        let lidoOk = try #require(lidoResp["ok"] as? [String: Any])
        let lidoPreview = try #require(lidoOk["clearSignPreview"] as? [String: Any])
        let lidoDecoded = try #require(lidoPreview["decoded"] as? [String: Any])
        #expect((lidoDecoded["protocol"] as? String) == "Lido")
        #expect((lidoDecoded["verifiedDescriptor"] as? Bool) == true)

        let cowSafeJson = """
        {"op":"defiBuildPlan","module":"cow_orders","action":"create_twap","chainId":1,"from":"\(Self.otherAddr)","safeAddress":"\(Self.cowRelayer)","sellToken":"\(Self.usdc)","buyToken":"0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2","partSellAmountRaw":"10000000","minPartLimitRaw":"1000000000000000","numParts":7,"frequencySeconds":86400,"simulate":false}
        """
        let cowSafeResp = try rpc(cowSafeJson)
        let cowOk = try #require(cowSafeResp["ok"] as? [String: Any])
        #expect((cowOk["atomicBatch"] as? Bool) == true)
        #expect((cowOk["executionMode"] as? String) == "safe_vault")
    }
}
