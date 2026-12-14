@testable import CloakChat
@testable import CloakControl
import Foundation
import Testing

@Suite
struct CloudAdversarialAuditTests {
    private func quote(
        origin: BridgeAsset = .arcUSDC, dest: BridgeAsset = .tempoUSDCe, kind: RelayBridgeQuote.ExecutionKind = .depositAddress,
        deposit: String? = "0x3fb0acab8a1599adfe38c678fab17dd64ec86931", permit: RelayBasePermitPayload? = nil,
        inAtomic: String = "10000000000000000000", inUsd: String = "10.00", outFmt: String = "9.95",
        outUsd: String = "9.95", relayerUsd: String = "0.04", gasUsd: String = "0.01"
    ) -> RelayBridgeQuote {
        RelayBridgeQuote(
            requestId: "0x" + String(repeating: "ab", count: 32), originChainId: origin.chainID, destinationChainId: dest.chainID,
            executionKind: kind, depositAddress: deposit, basePermit: permit, amountInAtomic: inAtomic,
            amountInFormatted: inUsd, amountInSymbol: "USDC", amountInUsd: inUsd, amountOutFormatted: outFmt,
            amountOutSymbol: "USDC", amountOutUsd: outUsd, relayerFeeUsd: relayerUsd, gasFeeUsd: gasUsd, timeEstimateSeconds: 2)
    }

    @Test func smartRouterFailsClosedUnderLocalOnlyAndAnonCloud() {
        let allReady = PrivateCloudAvailability(nearReady: true, veniceReady: true, surplusReady: true, boundlessReady: true, zkapiReady: true)
        let localNoLocal = SmartPrivateRouter.selectAutoRoute(preset: .fast, availability: allReady, profile: .localOnly, prompt: "hello", localReady: false)
        #expect(localNoLocal.routes.isEmpty)
        let localOnly = SmartPrivateRouter.selectAutoRoute(preset: .fast, availability: allReady, profile: .localOnly, prompt: "hello", localReady: true)
        #expect(localOnly.routes == ["local"])
        let anon = SmartPrivateRouter.selectAutoRoute(preset: .fast, availability: allReady, profile: .anonCloud, prompt: "hello", localReady: false)
        #expect(anon.routes.allSatisfy { $0 == "zkapi" })
        let noZk = PrivateCloudAvailability(nearReady: true, veniceReady: true, surplusReady: true, boundlessReady: true, zkapiReady: false)
        let anonNoZk = SmartPrivateRouter.selectAutoRoute(preset: .fast, availability: noZk, profile: .anonCloud, prompt: "hello", localReady: false)
        #expect(anonNoZk.routes.isEmpty)
    }

    @Test func smartRouterNeverFallsBackOnSecurityOrAttestationRefusals() {
        let codes = [
            "attestation_failed", "phala_receipt_failed", "zdr_unavailable", "privacy_level_unavailable",
            "chutes_e2ee_not_configured", "chutes_attestation_failed", "signature_invalid", "signature_unavailable",
            "not_usdc", "exceeds_turn_spend_cap", "network_not_allowed",
        ]
        for code in codes {
            let out = SmartPrivateRouter.classifyOutcome(rail: .near, errorCode: code)
            #expect(!out.allowsFallback, "Expected fail-closed non-fallback for \(code)")
        }
        let phala = SmartPrivateRouter.classifyOutcome(rail: .near, errorCode: "phala_receipt_failed")
        #expect(!phala.allowsFallback && phala.requiresReconciliation)
    }

    @Test func crossRailBridgeBlocksHiddenSlippageZeroUsdTraversalAndUint64MaxOverflow() {
        let zeroIn = CrossRailBridgePolicy.validate(quote: quote(inUsd: "0"), origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        if case .failure(.malformedExecutionTarget) = zeroIn {} else { Issue.record("Expected malformedExecutionTarget for zero inputUSD, got \(zeroIn)") }

        let hiddenRatio = CrossRailBridgePolicy.validate(quote: quote(inUsd: "10.00", outFmt: "6.00", outUsd: "6.00", relayerUsd: "0.01", gasUsd: "0.00"), origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        if case .failure(.feeRatioTooHigh) = hiddenRatio {} else { Issue.record("Expected feeRatioTooHigh for hidden slippage, got \(hiddenRatio)") }

        let hiddenHardCap = CrossRailBridgePolicy.validate(quote: quote(inUsd: "200.00", outFmt: "170.00", outUsd: "170.00", relayerUsd: "0.01", gasUsd: "0.00"), origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        if case .failure(.feeExceedsHardCap) = hiddenHardCap {} else { Issue.record("Expected feeExceedsHardCap for >$25 slippage, got \(hiddenHardCap)") }

        let badApi = RelayBasePermitPayload(to: "0xccc88a9d1b4ed6b0eaba998850414b24f1c315be", value: "5000000", validAfter: 100, validBefore: 9999999999, nonce: "0x" + String(repeating: "11", count: 32), api: "../escape")
        let badPermit = CrossRailBridgePolicy.validate(quote: quote(origin: .baseUSDC, dest: .tempoUSDCe, kind: .baseEip3009Permit, deposit: nil, permit: badApi, inAtomic: "5000000", inUsd: "5.00", outFmt: "4.95", outUsd: "4.95"), origin: .baseUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        if case .failure(.malformedExecutionTarget) = badPermit {} else { Issue.record("Expected traversal permit rejection, got \(badPermit)") }

        let maxPermit = RelayBasePermitPayload(to: "0xccc88a9d1b4ed6b0eaba998850414b24f1c315be", value: "5000000", validAfter: 0, validBefore: UInt64.max, nonce: "0x" + String(repeating: "22", count: 32), api: "swap")
        let q = quote(origin: .baseUSDC, dest: .tempoUSDCe, kind: .baseEip3009Permit, deposit: nil, permit: maxPermit, inAtomic: "5000000", inUsd: "5.00", outFmt: "4.95", outUsd: "4.95")
        let params = CrossRailQuoteParams(origin: .baseUSDC, destination: .tempoUSDCe, amountText: "5", recipient: "0x1111111111111111111111111111111111111111")
        let state = CrossRailQuoteState.quoted(id: UUID(), params: params, quote: q, fetchedAt: .now)
        if case .failure(let err) = state.validateReadyToExecute(currentParams: params, now: .now) {
            Issue.record("UInt64.max validBefore should not trap or fail expiry check: \(err)")
        }
    }

    @Test func surplusUptoWithoutFacilitatorOrAllowanceNeverDowngradesToExactAndHeadersAreCaseInsensitive() async {
        let uptoOnly = """
        {"x402Version":2,"accepts":[{"scheme":"upto","network":"eip155:8453","amount":"500000","asset":"0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913","payTo":"0x1111111111111111111111111111111111111111","maxTimeoutSeconds":60,"extra":{"name":"USD Coin","version":"2","facilitatorAddress":"0x2222222222222222222222222222222222222222"}}]}
        """
        let signer = VeniceSigner(address: "0x3333333333333333333333333333333333333333", personal: { _ in Issue.record("EIP-3009 personal signer must not be called"); return "0x00" }, typed: { _ in Issue.record("EIP-3009 exact typed signer must not be called"); return "0x00" })
        let client = Surplus(auth: .wallet(signer, permit2Typed: { _ in Issue.record("Permit2 signer must not be called when allowance is insufficient"); return "0x00" })) { _ in
            SurplusResponse(status: 402, headers: ["Content-Type": "application/json"], body: AsyncThrowingStream { c in c.yield(Data(uptoOnly.utf8)); c.finish() })
        }
        do {
            let body = Data("{\"model\":\"test\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}".utf8)
            _ = try await client.complete(body: body, chat: SurplusChat(model: "test"), preferPermit2Upto: true, permit2AllowanceMicroUSD: 100_000)
            Issue.record("Expected permit2AllowanceRequired error")
        } catch {
            #expect(error.kind == .permit2AllowanceRequired && !error.sent)
        }

        let rcpt = SurplusTurnReceipt.from(headers: ["X-Request-Id": "req-1", "X-Si-Served-By": "seller-a", "X-Si-Buyer-Cost-Micro": "1234"], modelRequested: "m")
        #expect(rcpt.requestID == "req-1" && rcpt.servedBy == "seller-a" && rcpt.buyerCostMicro == 1234)
        let cfStop = SurplusStop.answered(status: 403, headers: ["CF-Mitigated": "challenge"], body: Data(), auth: nil)
        #expect(cfStop.kind == .torExitBlocked)
    }

    @Test func veniceCompleteForcesWebSearchOffAndEventsEnforcesLineCap() async throws {
        actor Capture { var body: Data?; func set(_ d: Data?) { body = d } }
        let cap = Capture()
        let v = Venice(auth: .key("test-key")) { req in
            await cap.set(req.body)
            return VeniceResponse(status: 200, headers: [:], body: AsyncThrowingStream { c in c.yield(Data("{\"ok\":true}".utf8)); c.finish() })
        }
        let caller = try JSONSerialization.data(withJSONObject: ["model": "m", "messages": [], "venice_parameters": ["enable_web_search": "on", "include_venice_system_prompt": false]])
        _ = try await v.complete(body: caller)
        let sent = try #require(await cap.body)
        let obj = try #require(JSONSerialization.jsonObject(with: sent) as? [String: Any])
        let vp = try #require(obj["venice_parameters"] as? [String: Any])
        #expect(vp["enable_web_search"] as? String == "off")
        #expect(vp["include_venice_system_prompt"] as? Bool == false)

        var ev = Events()
        #expect(try ev.addChecked(Data("data: one\r\n".utf8)).isEmpty)
        #expect(try ev.addChecked(Data("data: two\r\n\r\n".utf8)) == ["one\ntwo"])
        let huge = Data(repeating: UInt8(ascii: "a"), count: Events.maxLineBytes + 16)
        #expect(throws: Events.LimitError.lineTooLong) { _ = try ev.addChecked(huge) }
    }

    @Test func spendAnalyticsAttributesNewProvidersAndNeutralizesCsvInjection() {
        #expect(CloudSpendAnalytics.matchProvider("Phala TEE", fallback: "zkapi", matchAnon: false) == "phala")
        #expect(CloudSpendAnalytics.matchProvider("Orbio Gateway", fallback: "zkapi", matchAnon: false) == "orbio_gateway")
        #expect(CloudSpendAnalytics.matchProvider("OpenGradient Verified ($OPG)", fallback: "zkapi", matchAnon: false) == "opengradient_verified")
        #expect(CloudSpendAnalytics.matchProvider("OpenRouter ZDR", fallback: "zkapi", matchAnon: false) == "openrouter")
        #expect(CloudSpendAnalytics.displayName(for: "prime_inference") == "Prime")
        #expect(CloudSpendAnalytics.escapeCSVFieldFallback("=CMD|'/C calc'!A0").hasPrefix("\"'="))
        #expect(CloudSpendAnalytics.escapeCSVFieldFallback("  +1+1").hasPrefix("\"'  +"))
        #expect(CloudSpendAnalytics.escapeCSVFieldFallback("a,\"b\"") == "\"a,\"\"b\"\"\"")
        #expect(CloudSpendAnalytics.escapeCSVFieldFallback("plain") == "plain")
    }

    @Test func arcBoundsAndSecurityProfileAndHexParsingHold() async {
        let unusedExchange: Exchange = { _, _ in Issue.record("Exchange must not run on invalid local args"); throw RemoteStop(code: .failed, detail: "unreachable") }
        let dummyKey: Remote.Key = { Data(repeating: 1, count: 32) }
        do {
            _ = try await ArcClient.gatewayTransfer(recipient: "0x1111111111111111111111111111111111111111", amount: ArcUSDC(microUnits: 1_000_000), maxFee: ArcUSDC(microUnits: 50_000_001), key: dummyKey, exchange: unusedExchange)
            Issue.record("Expected maxFee cap rejection")
        } catch { #expect(error.code == .failed) }

        do {
            _ = try await ArcClient.cctpMint(message: "0x123", attestation: "0xabcd", key: dummyKey, exchange: unusedExchange)
            Issue.record("Expected invalid odd-length hex rejection")
        } catch { #expect(error.code == .failed) }

        let msg = SecurityProfile.localOnly.refusalMessage(for: "Venice (Anonymized)")
        #expect(msg.contains("All modes") && !msg.contains("Anon only"))
        #expect(Data(hex: "0Xdeadbeef") == Data([0xde, 0xad, 0xbe, 0xef]))
    }
}
