@testable import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import Foundation
import Testing

@Suite("Stable Confidence Audit — OpenGradient, Relay, Arc/CCTP, CoW & Across")
struct FundingBridgesOpenGradientTests {
    private static let nowUnix: Int64 = 1_765_100_000
    private static let sampleAddrA = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"
    private static let sampleAddrB = "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359"
    private static let sampleTxHash = "0x17960969676800bf1123ebdffe17aae2f58c99cb6e2ddd6eaaa38e4112761581"
    private static let usdcMainnet = ShieldedWalletPhase3PreviewSource.mainnetUsdcAddress
    private static let usdcBase = ShieldedWalletPhase3PreviewSource.baseUsdcAddress
    private static let usdcUsdFeed = ShieldedWalletPhase3PreviewSource.chainlinkUsdcUsdFeed
    private static let cowRouter = ShieldedWalletPhase3PreviewSource.cowVaultRelayer

    // MARK: - Area #3: OpenGradient (OHTTP & Verified $OPG x402)

    @Test("OpenGradient FFI enforces profile gating, PCR validation, settlement defaults, CLI-auth allowlists, and strict privacy routes")
    func openGradientFFIContractsAndProfileGating() throws {
        #expect(Door.MacRoute.openGradientPrivate.requiresStrictPrivacyBoundary)
        #expect(Door.MacRoute.openGradientVerified.requiresStrictPrivacyBoundary)

        let dir = try makeCloakTestTempDir("og-stable-audit")
        defer { try? FileManager.default.removeItem(at: dir) }

        struct StatusReq: Encodable { let dataDir: String; let profile: String? }
        struct StatusRes: Decodable {
            let allowedInCurrentProfile: Bool
            let profileNotice: String?
            let authKind: String
            let settlementMode: String
            let expectedPcrHash: String?
            let verifyBeforeRelease: Bool
        }
        let missingProfile: StatusRes = try CloakFFI.invoke("opengradient.status", params: StatusReq(dataDir: dir.path, profile: nil))
        #expect(!missingProfile.allowedInCurrentProfile)
        #expect(missingProfile.profileNotice != nil)
        #expect(missingProfile.settlementMode == "private")
        #expect(missingProfile.verifyBeforeRelease)

        let localStatus: StatusRes = try CloakFFI.invoke("opengradient.status", params: StatusReq(dataDir: dir.path, profile: "localOnly"))
        #expect(!localStatus.allowedInCurrentProfile)
        let anonStatus: StatusRes = try CloakFFI.invoke("opengradient.status", params: StatusReq(dataDir: dir.path, profile: "anonCloud"))
        #expect(!anonStatus.allowedInCurrentProfile)
        let privateStatus: StatusRes = try CloakFFI.invoke("opengradient.status", params: StatusReq(dataDir: dir.path, profile: "privateCloud"))
        #expect(privateStatus.allowedInCurrentProfile)
        #expect(privateStatus.authKind == "none")

        struct ModelRes: Decodable { let id: String; let ohttpSupported: Bool; let x402Supported: Bool }
        let models: [ModelRes] = try CloakFFI.invoke("opengradient.list_models", params: CloakFFIDataDirParams(dataDir: dir.path))
        #expect(!models.isEmpty)
        #expect(models.allSatisfy { !$0.id.isEmpty })

        // PCR pin validation fails closed on malformed pins and accepts valid 32-byte 0x hex.
        struct PcrReq: Encodable { let dataDir: String; let pcrHash: String? }
        struct SettingsRes: Decodable { let expectedPcrHash: String?; let settlementMode: String }
        for badPin in ["not-hex", "0x1234", "0x" + String(repeating: "g", count: 64)] {
            #expect(throws: CloakFFIError.self) {
                let _: SettingsRes = try CloakFFI.invoke("opengradient.set_pcr_pin", params: PcrReq(dataDir: dir.path, pcrHash: badPin))
            }
        }
        let validPin = "0x" + String(repeating: "ab", count: 32)
        let pinned: SettingsRes = try CloakFFI.invoke("opengradient.set_pcr_pin", params: PcrReq(dataDir: dir.path, pcrHash: validPin))
        #expect(pinned.expectedPcrHash == validPin)
        let cleared: SettingsRes = try CloakFFI.invoke("opengradient.set_pcr_pin", params: PcrReq(dataDir: dir.path, pcrHash: nil))
        #expect(cleared.expectedPcrHash == nil)

        // Settlement mode rejects unknown values and switches cleanly between private and batchHashed.
        struct ModeReq: Encodable { let dataDir: String; let settlementMode: String }
        #expect(throws: CloakFFIError.self) {
            let _: SettingsRes = try CloakFFI.invoke("opengradient.set_settlement_mode", params: ModeReq(dataDir: dir.path, settlementMode: "public_plaintext"))
        }
        let batchRes: SettingsRes = try CloakFFI.invoke("opengradient.set_settlement_mode", params: ModeReq(dataDir: dir.path, settlementMode: "batchHashed"))
        #expect(batchRes.settlementMode == "batchHashed")
        let privRes: SettingsRes = try CloakFFI.invoke("opengradient.set_settlement_mode", params: ModeReq(dataDir: dir.path, settlementMode: "private"))
        #expect(privRes.settlementMode == "private")

        // CLI-auth refuses non-PrivateCloud profiles and returns canonical chat.opengradient.ai loopback URL under PrivateCloud.
        struct StartAuthReq: Encodable { let dataDir, profile: String; let callbackPort: UInt16 }
        struct StartAuthRes: Decodable { let authUrl: String; let callbackPort: UInt16 }
        for blocked in ["localOnly", "anonCloud"] {
            #expect(throws: CloakFFIError.self) {
                let _: StartAuthRes = try CloakFFI.invoke("opengradient.start_cli_auth", params: StartAuthReq(dataDir: dir.path, profile: blocked, callbackPort: 0))
            }
        }
        let started: StartAuthRes = try CloakFFI.invoke("opengradient.start_cli_auth", params: StartAuthReq(dataDir: dir.path, profile: "privateCloud", callbackPort: 0))
        #expect(started.callbackPort > 0)
        #expect(started.authUrl.hasPrefix("https://chat.opengradient.ai/cli-auth?callback=http%3A%2F%2F127.0.0.1%3A\(started.callbackPort)%2Fcallback"))

        // Ingest CLI-auth fails closed on rogue registry, supabase, or relay URLs; accepts valid bundle & disconnects cleanly.
        for badBundle in [
            #"{"dataDir":"\#(dir.path)","profile":"privateCloud","bundle":{"type":"opengradient-cli-auth","access_token":"tok","config":{"tee_registry_address":"0xdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef"}}}"#,
            #"{"dataDir":"\#(dir.path)","profile":"privateCloud","bundle":{"type":"opengradient-cli-auth","access_token":"tok","config":{"supabase_url":"https://evil.example"}}}"#,
            #"{"dataDir":"\#(dir.path)","profile":"privateCloud","bundle":{"type":"opengradient-cli-auth","access_token":"tok","config":{"chat_api_base_url":"https://evil.example"}}}"#,
        ] {
            #expect(throws: CloakFFIError.self) {
                _ = try CloakFFI.invokeRawJSONData("opengradient.ingest_cli_auth", rawParamsJSON: badBundle)
            }
        }
        let validBundle = #"{"dataDir":"\#(dir.path)","profile":"privateCloud","bundle":{"type":"opengradient-cli-auth","access_token":"tok_ok","user":{"email":"tester@example.com"},"config":{"supabase_url":"https://demo.supabase.co"}}}"#
        let ingestedData = try CloakFFI.invokeRawJSONData("opengradient.ingest_cli_auth", rawParamsJSON: validBundle)
        let ingested = try JSONDecoder().decode(StatusRes.self, from: ingestedData)
        #expect(ingested.authKind == "chatSession")

        struct DiscRes: Decodable { let disconnected: Bool }
        let disc: DiscRes = try CloakFFI.invoke("opengradient.disconnect", params: CloakFFIDataDirParams(dataDir: dir.path))
        #expect(disc.disconnected)
        let afterDisc: StatusRes = try CloakFFI.invoke("opengradient.status", params: StatusReq(dataDir: dir.path, profile: "privateCloud"))
        #expect(afterDisc.authKind == "none")
    }

    // MARK: - Area #4A: Relay Cross-Rail Bridge

    private static func makeRelayQuote(
        origin: BridgeAsset = .arcUSDC,
        destination: BridgeAsset = .tempoUSDCe,
        kind: RelayBridgeQuote.ExecutionKind = .depositAddress,
        deposit: String? = sampleAddrA,
        permit: RelayBasePermitPayload? = nil,
        inAtomic: String = "10000000000000000000",
        inFormatted: String = "10",
        inUsd: String = "10.00",
        outFormatted: String = "9.95",
        outUsd: String = "9.95",
        relayerFeeUsd: String = "0.04",
        gasFeeUsd: String = "0.01"
    ) -> RelayBridgeQuote {
        RelayBridgeQuote(
            requestId: sampleTxHash,
            originChainId: origin.chainID,
            destinationChainId: destination.chainID,
            executionKind: kind,
            depositAddress: deposit,
            basePermit: permit,
            amountInAtomic: inAtomic,
            amountInFormatted: inFormatted,
            amountInSymbol: origin.symbol,
            amountInUsd: inUsd,
            amountOutFormatted: outFormatted,
            amountOutSymbol: destination.symbol,
            amountOutUsd: outUsd,
            relayerFeeUsd: relayerFeeUsd,
            gasFeeUsd: gasFeeUsd,
            timeEstimateSeconds: 4
        )
    }

    @Test("Relay Bridge policy enforces USD fee formatting, hard caps, permit bounds, quote-state expiry, and corrupt journal quarantine")
    func relayQuoteStateMachineFeeFormattingAndJournalHardening() throws {
        // Formatted USD messages never leak raw unrounded Decimal precision.
        #expect(RelayBridgeQuote.formatUSD(Decimal(string: "26.12345")!) == "$26.12")
        #expect(RelayBridgeQuote.formatUSD(Decimal(string: "0.0025")!) == "$0.0025")
        let capMsg = CrossRailBridgePolicy.Violation.feeExceedsHardCap(feeUSD: Decimal(string: "26.12345")!, capUSD: 25).message
        #expect(capMsg.contains("$26.12") && capMsg.contains("$25.00") && !capMsg.contains("26.12345"))
        let ratioMsg = CrossRailBridgePolicy.Violation.feeRatioTooHigh(feeUSD: Decimal(string: "2.34567")!, inputUSD: Decimal(string: "10.0001")!).message
        #expect(ratioMsg.contains("$2.35") && ratioMsg.contains("$10.00") && !ratioMsg.contains("2.34567"))

        // Break-UI worst cases for atomic parsing across all 4 BridgeAssets.
        for bad in ["", "   ", "0", "0.00", "-1", "abc", "5.1234567", "999999999999999999999999999999"] {
            #expect(!BridgeAsset.arcUSDC.isValidAmount(bad))
            #expect(!BridgeAsset.baseUSDC.isValidAmount(bad))
            #expect(!BridgeAsset.tempoUSDCe.isValidAmount(bad))
        }
        #expect(!BridgeAsset.ethereumETH.isValidAmount("$0.01"))
        #expect(BridgeAsset.ethereumETH.isValidAmount("0.01"))

        // Hard fee cap ($25) and micro fee ratio (40% for <$5) fail closed.
        let hugeFeeQuote = Self.makeRelayQuote(inFormatted: "500", inUsd: "500.00", outFormatted: "470", outUsd: "470.00", relayerFeeUsd: "26.12345", gasFeeUsd: "0.05")
        let capRes = CrossRailBridgePolicy.validate(quote: hugeFeeQuote, origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        guard case .failure(.feeExceedsHardCap) = capRes else { Issue.record("Expected feeExceedsHardCap, got \(capRes)"); return }

        let microBadQuote = Self.makeRelayQuote(inFormatted: "2", inUsd: "2.00", outFormatted: "1.10", outUsd: "1.10", relayerFeeUsd: "0.85", gasFeeUsd: "0.05")
        let microRes = CrossRailBridgePolicy.validate(quote: microBadQuote, origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        guard case .failure(.feeRatioTooHigh) = microRes else { Issue.record("Expected feeRatioTooHigh, got \(microRes)"); return }

        // Base USDC rejects depositAddress; non-Base rejects baseEip3009Permit; traversal permit.api fails closed.
        let baseDeposit = Self.makeRelayQuote(origin: .baseUSDC, destination: .tempoUSDCe, kind: .depositAddress, deposit: Self.sampleAddrA, inAtomic: "10000000")
        guard case .failure(.malformedExecutionTarget) = CrossRailBridgePolicy.validate(quote: baseDeposit, origin: .baseUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled) else {
            Issue.record("Expected Base depositAddress refusal"); return
        }
        let traversalPermit = RelayBasePermitPayload(to: Self.sampleAddrA, value: "10000000", validAfter: 0, validBefore: UInt64(Self.nowUnix + 300), nonce: Self.sampleTxHash, api: "../evil")
        let badApiQuote = Self.makeRelayQuote(origin: .baseUSDC, destination: .tempoUSDCe, kind: .baseEip3009Permit, deposit: nil, permit: traversalPermit, inAtomic: "10000000")
        guard case .failure(.malformedExecutionTarget) = CrossRailBridgePolicy.validate(quote: badApiQuote, origin: .baseUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled) else {
            Issue.record("Expected permit.api path traversal refusal"); return
        }

        // CrossRailQuoteState rejects stale responses, param drift, >60s quote expiry, and expired permits.
        let t0 = Date(timeIntervalSince1970: TimeInterval(Self.nowUnix))
        let paramsA = CrossRailQuoteParams(origin: .baseUSDC, destination: .tempoUSDCe, amountText: "10", recipient: Self.sampleAddrB)
        let paramsB = CrossRailQuoteParams(origin: .baseUSDC, destination: .tempoUSDCe, amountText: "25", recipient: Self.sampleAddrB)
        let validPermit = RelayBasePermitPayload(to: Self.sampleAddrA, value: "10000000", validAfter: 0, validBefore: UInt64(Self.nowUnix + 45), nonce: Self.sampleTxHash, api: "swap")
        let baseQuote = Self.makeRelayQuote(origin: .baseUSDC, destination: .tempoUSDCe, kind: .baseEip3009Permit, deposit: nil, permit: validPermit, inAtomic: "10000000")

        var state = CrossRailQuoteState.idle
        let qid = state.beginQuoting(paramsA)
        let acceptedWrongId = state.acceptQuote(baseQuote, id: UUID(), params: paramsA, now: t0)
        #expect(!acceptedWrongId)
        let acceptedWrongParams = state.acceptQuote(baseQuote, id: qid, params: paramsB, now: t0)
        #expect(!acceptedWrongParams)
        let acceptedValid = state.acceptQuote(baseQuote, id: qid, params: paramsA, now: t0)
        #expect(acceptedValid)
        guard case .failure(.inputsChanged) = state.validateReadyToExecute(currentParams: paramsB, now: t0.addingTimeInterval(5)) else {
            Issue.record("Expected inputsChanged rejection"); return
        }
        guard case .failure(.permitExpired) = state.validateReadyToExecute(currentParams: paramsA, now: t0.addingTimeInterval(46)) else {
            Issue.record("Expected permitExpired rejection"); return
        }
        guard case .failure(.expired) = state.validateReadyToExecute(currentParams: paramsA, now: t0.addingTimeInterval(61)) else {
            Issue.record("Expected expired rejection"); return
        }
        guard case .success = state.beginExecuting(currentParams: paramsA, now: t0.addingTimeInterval(10)) else {
            Issue.record("Expected valid quote to enter executing"); return
        }
        #expect(state.isExecuting)

        // CrossRailBridgeJournal enforces 15-record cap, corrupt quarantine, fail-closed saveChecked, and reset recovery.
        let tmpDir = try makeCloakTestTempDir("relay-journal")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let journal = CrossRailBridgeJournal(file: tmpDir.appending(path: "cross-rail-bridge-journal.json"))
        let many = (0..<20).map { i in
            CrossRailBridgeJournal.Record(
                requestId: "0x" + String(format: "%064x", i + 1),
                origin: .arcUSDC,
                destination: .baseUSDC,
                recipient: Self.sampleAddrB,
                amountInDisplay: "5 USDC",
                amountOutDisplay: "4.97 USDC",
                feeUSD: "$0.03",
                status: "success"
            )
        }
        try journal.saveChecked(many)
        let loaded = journal.loadChecked()
        #expect(loaded.corruption == nil && loaded.records.count == 15)

        try Data("{corrupt json".utf8).write(to: journal.file)
        let corruptLoad = journal.loadChecked()
        #expect(corruptLoad.corruption != nil && corruptLoad.records.isEmpty)
        #expect(throws: Error.self) { try journal.saveChecked([]) }
        let backup = journal.acknowledgeAndResetCorruptJournal()
        #expect(backup != nil)
        #expect(journal.loadChecked().corruption == nil)
    }

    // MARK: - Area #4B: Circle Arc, Gateway & CCTP V2

    @Test("Arc/CCTP/Gateway fee math, unavailable Gateway honesty, preflight rejections, and corrupt journal recovery hold")
    func arcAndCircleCCTPGatewayMathAndCorruptJournalGuards() async throws {
        // CCTP V2 micro-burn cap, normal burn, fastTransfer=false, and UInt64.max overflow safety.
        #expect(ArcClient.recommendedCCTPMaxFee(amount: .zero, fastFeeBps: 2, fastTransfer: true) == .zero)
        #expect(ArcClient.recommendedCCTPMaxFee(amount: ArcUSDC(microUnits: 1), fastFeeBps: 2, fastTransfer: true) == .zero)
        #expect(ArcClient.recommendedCCTPMaxFee(amount: ArcUSDC(microUnits: 5_000_000), fastFeeBps: 2, fastTransfer: false) == .zero)
        let microFee = ArcClient.recommendedCCTPMaxFee(amount: ArcUSDC(microUnits: 50_000), fastFeeBps: 2, fastTransfer: true)
        #expect(microFee.microUnits == 5_000 && microFee.microUnits < 50_000)
        let normalFee = ArcClient.recommendedCCTPMaxFee(amount: ArcUSDC(microUnits: 100_000_000), fastFeeBps: 2, fastTransfer: true)
        #expect(normalFee.microUnits == 40_000)
        let maxFee = ArcClient.recommendedCCTPMaxFee(amount: ArcUSDC(microUnits: UInt64.max), fastFeeBps: 100, fastTransfer: true)
        #expect(maxFee.microUnits == UInt64.max - 1)

        // Gateway recommendedMaxFee enforces $0.25 floor, 1.5x buffer, $50.00 hard ceiling, and overflow safety.
        let floorEst = CircleGatewayEstimate(baseFeeUSDC: "0.01", forwardingFeeUSDC: nil, totalFeeUSDC: "0.01", totalFeeMicros: Amount(units: 10_000), maxBlockHeight: "999")
        #expect(floorEst.recommendedMaxFee == ArcUSDC(microUnits: 250_000))
        let midEst = CircleGatewayEstimate(baseFeeUSDC: "1.00", forwardingFeeUSDC: "0.20", totalFeeUSDC: "1.20", totalFeeMicros: Amount(units: 1_200_000), maxBlockHeight: "999")
        #expect(midEst.recommendedMaxFee == ArcUSDC(microUnits: 1_800_000))
        let hugeEst = CircleGatewayEstimate(baseFeeUSDC: "999", forwardingFeeUSDC: nil, totalFeeUSDC: "999", totalFeeMicros: Amount(units: UInt64.max), maxBlockHeight: "999")
        #expect(hugeEst.recommendedMaxFee == ArcUSDC(microUnits: CircleGatewayEstimate.hardMaxFeeCeilingMicros))

        // ArcStatus never coerces unavailable Gateway balances to $0.00.
        let statusJSON = #"{"chainId":5042,"blockNumber":12345,"nativeWei":"5000000000000000000","erc20Units":"5000000","gatewayBalancesAvailable":false,"gatewayError":"Gateway timeout"}"#
        let status = try JSONDecoder().decode(ArcStatus.self, from: Data(statusJSON.utf8))
        #expect(status.nativeUSDC == ArcUSDC(microUnits: 5_000_000))
        #expect(status.erc20USDC == ArcUSDC(microUnits: 5_000_000))
        #expect(!status.hasGatewayBalances && status.gatewayTotalUSDC == nil)

        // CCTP attestation readiness requires complete + valid 0x message/attestation + not already minted.
        #expect(!CircleCCTPAttestation(status: "pending", message: "0x1234", attestation: "0xabcd").isReady)
        #expect(!CircleCCTPAttestation(status: "complete", message: "0x", attestation: "0xabcd").isReady)
        #expect(!CircleCCTPAttestation(status: "complete", message: "0x1234", attestation: "0xabcd", alreadyMinted: true).isReady)
        #expect(CircleCCTPAttestation(status: "complete", message: "0x1234", attestation: "0xabcd", alreadyMinted: false).isReady)

        // Preflight rejections must stop before invoking network exchange.
        let neverExchange: Exchange = { _, _ in
            Issue.record("ArcClient preflight must fail closed before invoking exchange")
            throw RemoteStop(code: .failed, detail: "unexpected exchange")
        }
        for badId in ["", "../escape", "id\r\nInject: 1", String(repeating: "a", count: 129)] {
            do {
                _ = try await ArcClient.gatewayStatus(transferId: badId, exchange: neverExchange)
                Issue.record("Expected invalid transferId \(badId) to fail")
            } catch { #expect(error.code == .failed) }
        }
        do {
            _ = try await ArcClient.gatewayTransfer(
                source: .arc, destination: .arc, recipient: Self.sampleAddrA,
                amount: ArcUSDC(microUnits: 1_000_000), key: { Data(repeating: 1, count: 32) }, exchange: neverExchange
            )
            Issue.record("Expected same-domain gatewayTransfer to fail")
        } catch { #expect(error.code == .failed) }
        do {
            _ = try await ArcClient.gatewayTransfer(
                source: .arc, destination: .base, recipient: Self.sampleAddrA,
                amount: ArcUSDC(microUnits: 1_000_000), maxFee: ArcUSDC(microUnits: CircleGatewayEstimate.hardMaxFeeCeilingMicros + 1),
                key: { Data(repeating: 1, count: 32) }, exchange: neverExchange
            )
            Issue.record("Expected excessive gateway maxFee to fail")
        } catch { #expect(error.code == .failed) }

        // ArcBridgeJournal & ArcClaimedBurnsJournal quarantine corrupt JSON and refuse silent overwrite.
        let tmpDir = try makeCloakTestTempDir("arc-journal")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let bridgeJournal = ArcBridgeJournal(file: tmpDir.appending(path: "arc-bridge-journal.json"))
        let claimsJournal = ArcClaimedBurnsJournal(file: tmpDir.appending(path: "arc-claimed-burns.json"))
        let snap = ArcBridgeJournal.Snapshot(
            pendingCCTPBurns: [.init(burnTxHash: Self.sampleTxHash, recipient: Self.sampleAddrA, amountMicroUnits: 5_000_000)],
            recentGatewayTransfers: (0..<14).map { i in .init(transferId: "gw-\(i)", recipient: Self.sampleAddrA, amountMicroUnits: 1_000_000) }
        )
        try bridgeJournal.saveChecked(snap)
        let loadedSnap = bridgeJournal.loadChecked()
        #expect(loadedSnap.corruption == nil && loadedSnap.snapshot.pendingCCTPBurns.count == 1 && loadedSnap.snapshot.recentGatewayTransfers.count == 10)

        try Data("not-json".utf8).write(to: bridgeJournal.file)
        try Data("not-json".utf8).write(to: claimsJournal.file)
        #expect(bridgeJournal.loadChecked().corruption != nil)
        #expect(claimsJournal.loadChecked().corruption != nil)
        #expect(throws: Error.self) { try bridgeJournal.saveChecked(.empty) }
        #expect(throws: Error.self) { try claimsJournal.save([Self.sampleTxHash]) }
        #expect(bridgeJournal.acknowledgeAndResetCorruptJournal() != nil)
        #expect(claimsJournal.acknowledgeAndResetCorruptJournal() != nil)
        #expect(bridgeJournal.loadChecked().corruption == nil && claimsJournal.loadChecked().corruption == nil)
    }

    // MARK: - Area #4C: CoW Protocol & Across Protocol

    @Test("CoW and Across verifier accepts engine-resolved Across token address, enforces 15% fee ceiling, and clamps clock rollback")
    func cowAndAcrossLiveQuoteBindingFeeCeilingAndClockRollback() async {
        // P0 Regression: UI sends symbol-only request (buyTokenAddress: nil), Rust session.rs returns canonical EIP-55 Base USDC.
        let acrossReq = PrivateSwapQuoteRequest(
            sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", sellTokenAddress: nil,
            buyTokenSymbol: "USDC", buyTokenAddress: nil,
            sellAmountDecimal: "100", maxSlippageBps: 50, preferredRail: .across
        )
        let oracle = ChainlinkOracleReference(
            feedAddress: Self.usdcUsdFeed, pairLabel: "USDC / USD",
            referenceRateDecimal: "1", updatedAtUnix: Self.nowUnix - 30, heartbeatSeconds: 3600, roundId: "42"
        )
        let liveAcrossQuote = PrivateSwapQuote(
            quoteId: "across-live-1", rail: .across, sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", sellTokenAddress: Self.usdcMainnet,
            buyTokenSymbol: "USDC", buyTokenAddress: Self.usdcBase,
            sellAmountDecimal: "100", expectedBuyAmountDecimal: "99.70", minBuyAmountDecimal: "99.21", feeDecimal: "0.30",
            slippageBps: 50, priceImpactBps: 30, chainlinkOracle: oracle,
            isolatedTorCircuitId: "tor-circuit-across-01", routerAddress: "0x5c7BCd6E7De5423a257D81B442095A1a6ced35C5",
            expiresAtUnix: Self.nowUnix + 240
        )
        let liveRes = PrivateSwapQuoteVerifier.verify(quote: liveAcrossQuote, against: acrossReq, securityProfile: .privateCloud, nowUnix: Self.nowUnix)
        #expect(liveRes.isApproved, "Expected live Across quote with canonical buyTokenAddress to pass: \(liveRes.reasons)")

        // Mis-checksummed buyTokenAddress still fails closed even when request.buyTokenAddress == nil.
        let badChecksumQuote = PrivateSwapQuote(
            quoteId: "across-bad-eip55", rail: .across, sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", sellTokenAddress: Self.usdcMainnet,
            buyTokenSymbol: "USDC", buyTokenAddress: "0x833589FCD6eDb6E08f4c7C32D4f71b54bdA02913",
            sellAmountDecimal: "100", expectedBuyAmountDecimal: "99.70", minBuyAmountDecimal: "99.21", feeDecimal: "0.30",
            slippageBps: 50, priceImpactBps: 30, chainlinkOracle: oracle,
            isolatedTorCircuitId: "tor-circuit-across-02", expiresAtUnix: Self.nowUnix + 240
        )
        let badChecksumRes = PrivateSwapQuoteVerifier.verify(quote: badChecksumQuote, against: acrossReq, nowUnix: Self.nowUnix)
        #expect(!badChecksumRes.isApproved)
        #expect(badChecksumRes.reasons.contains { if case .invalidEIP55Address(field: "buyTokenAddress", _) = $0 { return true }; return false })

        // Explicit request.buyTokenAddress must still match quote.buyTokenAddress exactly.
        let explicitReq = PrivateSwapQuoteRequest(
            sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", sellTokenAddress: Self.usdcMainnet,
            buyTokenSymbol: "USDC", buyTokenAddress: Self.usdcBase,
            sellAmountDecimal: "100", maxSlippageBps: 50, preferredRail: .across
        )
        let missingBuyAddrQuote = PrivateSwapQuote(
            quoteId: "across-missing-buy-addr", rail: .across, sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", sellTokenAddress: Self.usdcMainnet,
            buyTokenSymbol: "USDC", buyTokenAddress: nil,
            sellAmountDecimal: "100", expectedBuyAmountDecimal: "99.70", minBuyAmountDecimal: "99.21", feeDecimal: "0.30",
            slippageBps: 50, priceImpactBps: 30, chainlinkOracle: oracle,
            isolatedTorCircuitId: "tor-circuit-across-03", expiresAtUnix: Self.nowUnix + 240
        )
        let mismatchRes = PrivateSwapQuoteVerifier.verify(quote: missingBuyAddrQuote, against: explicitReq, nowUnix: Self.nowUnix)
        #expect(!mismatchRes.isApproved && mismatchRes.reasons.contains(.buyTokenMismatch(expected: Self.usdcBase, actual: "USDC")))

        // P1 Regression: Fee ratio > 15% (1500 bps) fails closed with .feeExceedsCeiling (including Break-UI extreme values).
        for excessiveFee in ["15.01", "50", "999999999999999"] {
            let predQuote = PrivateSwapQuote(
                quoteId: "cow-high-fee-\(excessiveFee)", rail: .cow, sourceChainId: .ethereum, destinationChainId: .base,
                sellTokenSymbol: "USDC", sellTokenAddress: Self.usdcMainnet,
                buyTokenSymbol: "USDC", buyTokenAddress: Self.usdcBase,
                sellAmountDecimal: "100", expectedBuyAmountDecimal: "99.70", minBuyAmountDecimal: "99.21", feeDecimal: excessiveFee,
                slippageBps: 50, priceImpactBps: 30, chainlinkOracle: oracle,
                isolatedTorCircuitId: "tor-circuit-cow-01", routerAddress: Self.cowRouter, expiresAtUnix: Self.nowUnix + 180
            )
            let predRes = PrivateSwapQuoteVerifier.verify(quote: predQuote, against: acrossReq, nowUnix: Self.nowUnix)
            #expect(!predRes.isApproved)
            #expect(predRes.reasons.contains { if case .feeExceedsCeiling(_, maxFeeRatioBps: 1_500) = $0 { return true }; return false })
        }

        // Far-future Int64.max expiry fails closed on TTL ceiling without trapping.
        let farFutureQuote = PrivateSwapQuote(
            quoteId: "cow-far-future", rail: .cow, sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", buyTokenSymbol: "USDC", sellAmountDecimal: "100",
            expectedBuyAmountDecimal: "99.70", minBuyAmountDecimal: "99.21", feeDecimal: "0.30",
            slippageBps: 50, priceImpactBps: 30, chainlinkOracle: oracle,
            isolatedTorCircuitId: "tor-circuit-cow-02", expiresAtUnix: Int64.max
        )
        let ttlRes = PrivateSwapQuoteVerifier.verify(quote: farFutureQuote, against: acrossReq, nowUnix: Self.nowUnix)
        #expect(!ttlRes.isApproved && ttlRes.reasons.contains { if case .quoteLifetimeExceedsCeiling = $0 { return true }; return false })

        // ConsumedSwapQuoteLedger monotonic clock clamping prevents reviving expired quotes on clock rollback.
        let ledger = ConsumedSwapQuoteLedger()
        #expect(await ledger.verifyAndConsumeSwap(quote: liveAcrossQuote, against: acrossReq, nowUnix: Self.nowUnix).isApproved)
        let expiredQuote = PrivateSwapQuote(
            quoteId: "across-expired-rollback", rail: .across, sourceChainId: .ethereum, destinationChainId: .base,
            sellTokenSymbol: "USDC", buyTokenSymbol: "USDC", sellAmountDecimal: "100",
            expectedBuyAmountDecimal: "99.70", minBuyAmountDecimal: "99.21", feeDecimal: "0.30",
            slippageBps: 50, priceImpactBps: 30, chainlinkOracle: oracle,
            isolatedTorCircuitId: "tor-circuit-across-04", expiresAtUnix: Self.nowUnix - 10
        )
        let rollbackRes = await ledger.verifyAndConsumeSwap(quote: expiredQuote, against: acrossReq, nowUnix: Self.nowUnix - 500)
        #expect(!rollbackRes.isApproved && rollbackRes.reasons.contains { if case .quoteExpired = $0 { return true }; return false })
    }

    // MARK: - RegentsCloak macOS UI & Mode Source-Contract Guards

    @Test("RegentsCloak macOS views and modes preserve external browser confirmation, post-Touch-ID rechecks, Tor banners, and mainnet preview gates")
    func regentsCloakUIHardeningContracts() throws {
        let appRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        func readSource(_ rel: String) throws -> String {
            try String(contentsOf: appRoot.appending(path: rel), encoding: .utf8)
        }

        let ogMode = try readSource("Sources/RegentsCloak/OpenGradientMode.swift")
        #expect(ogMode.contains("validatedCliAuthURL("))
        #expect(ogMode.contains("c.port == nil"))
        #expect(ogMode.contains("cb.user == nil, cb.password == nil"))
        #expect(ogMode.contains("pendingCliAuthURL"))
        #expect(ogMode.contains("authenticatePaidBase("))
        #expect(ogMode.contains("res.confirmed == true"))
        #expect(ogMode.contains("TMFFISpendPolicy(from:"))
        #expect(ogMode.contains("hasPrivateSession"))

        let ogPane = try readSource("Sources/RegentsCloak/Settings/OpenGradientPane.swift")
        #expect(ogPane.contains(".cloakExternalBrowserSheet($og.pendingCliAuthURL)"))
        #expect(ogPane.contains("refreshUncertain"))
        #expect(ogPane.contains("Cancel Sign-In"))
        #expect(ogPane.contains("og.hasPrivateSession"))
        #expect(ogPane.contains("verifiedX402 ? $0.x402Supported : $0.ohttpSupported"))
        #expect(ogPane.contains("model: effectiveModel"))
        #expect(!ogPane.contains("(/cli-auth)"))

        let bridgeSheet = try readSource("Sources/RegentsCloak/CrossRailBridgeSheet.swift")
        #expect(bridgeSheet.contains(".onChange(of: settings.effectiveSecurityProfile)"))
        #expect(bridgeSheet.components(separatedBy: "validateExecutionPosture(quote: quote, params: params)").count >= 3)
        #expect(bridgeSheet.contains("bypassGrace: true"))
        #expect(bridgeSheet.contains("saveRecordForPreBroadcast("))
        #expect(bridgeSheet.contains("guard currentParams == params"))
        #expect(bridgeSheet.contains("CopyButton(\"Copy transfer reference\""))
        #expect(bridgeSheet.contains("PagedListFooter(total: records.count, visible: $transfersLimit"))

        let arcMode = try readSource("Sources/RegentsCloak/ArcMode.swift")
        #expect(arcMode.contains("guard isAllowedByProfile, settings.walletTermsAccepted else { return nil }"))
        #expect(arcMode.contains("if !transportReady {"))
        #expect(arcMode.contains("OwnerAuth.authenticateForSigning(reason: authReason, bypassGrace: true)"))
        #expect(arcMode.components(separatedBy: "if requireCleanJournal, journalCorruption != nil {").count >= 3)
        #expect(arcMode.components(separatedBy: "guard networks.isEmpty || checkSpendNetworks(networks) else { return nil }").count >= 3)

        let arcSection = try readSource("Sources/RegentsCloak/ArcWalletSection.swift")
        #expect(arcSection.contains("if !arc.transportReady { Section { InlineStartTorBanner("))
        #expect(arcSection.contains("guard let q = await arc.estimateGatewayBridge(recipient: dest, amount: p)"))

        let phase3View = try readSource("Sources/RegentsCloak/ShieldedWalletPhase3View.swift")
        #expect(phase3View.contains(".filter { $0.isTestnet == sourceChainId.isTestnet }"))
        #expect(phase3View.contains("isAcrossCrossAsset"))
        #expect(phase3View.contains("!sourceChainId.isTestnet || !destinationChainId.isTestnet"))
        #expect(phase3View.contains("quote.sourceChainId.isTestnet, quote.destinationChainId.isTestnet"))
        #expect(phase3View.contains("Dry-quote audit only on mainnet"))
        #expect(phase3View.contains("canRefresh:"))
    }
}
