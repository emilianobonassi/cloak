@testable import CloakChat
@testable import CloakControl
import Foundation
import Testing
@Suite
struct V06BridgeRouterTrustTests {
    // MARK: - 1. Cross-Rail Bridge (Relay.link) Parsing & Fail-Closed Guardrails
    @Test func bridgeAssetParsesExactAtomicAmountsAcrossAllFourCurrencies() {
        #expect(BridgeAsset.arcUSDC.parseAtomicAmount("5") == "5000000000000000000")
        #expect(BridgeAsset.arcUSDC.parseAtomicAmount("$12.50") == "12500000000000000000")
        #expect(BridgeAsset.baseUSDC.parseAtomicAmount("5.25") == "5250000")
        #expect(BridgeAsset.tempoUSDCe.parseAtomicAmount("10.000001") == "10000001")
        #expect(BridgeAsset.ethereumETH.parseAtomicAmount("0.005") == "5000000000000000")
        // Rejects zero, negative, non-numeric, and over-precision inputs.
        #expect(BridgeAsset.arcUSDC.parseAtomicAmount("0") == nil)
        #expect(BridgeAsset.baseUSDC.parseAtomicAmount("-5") == nil)
        #expect(BridgeAsset.tempoUSDCe.parseAtomicAmount("1.1234567") == nil)
        #expect(BridgeAsset.ethereumETH.parseAtomicAmount("$0.01") == nil)
        // P0 Relay Arc 18-dec vs 6-dec, >= $18.45 UInt64 overflow, and $0.01 native gas reserve.
        #expect(!BridgeAsset.arcUSDC.exceedsOriginBalance("5", availableMicros: 50_000_000))
        #expect(BridgeAsset.arcUSDC.exceedsOriginBalance("25", availableMicros: 20_000_000))
        #expect(BridgeAsset.arcUSDC.exceedsOriginBalance("20", availableMicros: 20_000_000))
        #expect(!BridgeAsset.arcUSDC.exceedsOriginBalance("19.99", availableMicros: 20_000_000))
        #expect(BridgeAsset.tempoUSDCe.exceedsOriginBalance("10", availableMicros: 10_000_000))
        #expect(!BridgeAsset.tempoUSDCe.exceedsOriginBalance("9.99", availableMicros: 10_000_000))
        #expect(!BridgeAsset.baseUSDC.exceedsOriginBalance("10", availableMicros: 10_000_000))
        #expect(!BridgeAsset.arcUSDC.isValidAmount("5.1234567") && BridgeAsset.arcUSDC.isValidAmount("5.123456"))
    }
    @Test func crossRailBridgePolicyEnforcesProfileNetworksFeeCapsAndPermitIntegrity() {
        let reqID = "0x17960969676800bf1123ebdffe17aae2f58c99cb6e2ddd6eaaa38e4112761581"
        func mkQuote(
            originChainId: UInt64 = 5042, kind: RelayBridgeQuote.ExecutionKind = .depositAddress,
            deposit: String? = "0x3fb0acab8a1599adfe38c678fab17dd64ec86931", permitValue: String? = nil,
            inAtomic: String = "5000000000000000000", inFmt: String = "5", inUsd: String = "5.00",
            outFmt: String = "4.971455", outUsd: String = "4.97", relayerFee: String = "0.0285", gasFee: String = "0.001"
        ) -> RelayBridgeQuote {
            RelayBridgeQuote(
                requestId: reqID, originChainId: originChainId, destinationChainId: 4217, executionKind: kind,
                depositAddress: deposit,
                basePermit: permitValue.map {
                    RelayBasePermitPayload(
                        to: "0xccc88a9d1b4ed6b0eaba998850414b24f1c315be", value: $0, validAfter: 0, validBefore: 1_796_097_567,
                        nonce: "0x3358cef1263c4363cefecc1a130d0677e81b42212fade35c1b43ad93208e8efb", api: "swap")
                },
                amountInAtomic: inAtomic, amountInFormatted: inFmt, amountInSymbol: "USDC", amountInUsd: inUsd,
                amountOutFormatted: outFmt, amountOutSymbol: "USDC", amountOutUsd: outUsd,
                relayerFeeUsd: relayerFee, gasFeeUsd: gasFee, timeEstimateSeconds: 1)
        }
        func violation(_ result: Result<Void, CrossRailBridgePolicy.Violation>) -> CrossRailBridgePolicy.Violation? {
            if case .failure(let v) = result { return v }; return nil
        }
        let validArcToTempo = mkQuote()
        // Valid under All modes + disabled SpendPolicy; hard-blocked under Local only, Anon only, or disallowed network.
        #expect(violation(CrossRailBridgePolicy.validate(quote: validArcToTempo, origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)) == nil)
        #expect(validArcToTempo.feeDetailSummary == "Relayer $0.03 · Gas $0.0010")
        #expect(violation(CrossRailBridgePolicy.validate(quote: validArcToTempo, origin: .arcUSDC, destination: .tempoUSDCe, profile: .localOnly, spendPolicy: .disabled)) == .profileDisabled(.localOnly))
        #expect(violation(CrossRailBridgePolicy.validate(quote: validArcToTempo, origin: .arcUSDC, destination: .tempoUSDCe, profile: .anonCloud, spendPolicy: .disabled)) == .profileDisabled(.anonCloud))
        let noTempoPolicy = SpendPolicy(enabled: true, allowedNetworks: [.arc, .base, .ethereum])
        #expect(violation(CrossRailBridgePolicy.validate(quote: validArcToTempo, origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: noTempoPolicy)) == .networkDisallowed(.tempo))
        // Blocked when fee ratio exceeds 15% on a $10 transfer.
        let predatoryFeeQuote = mkQuote(inAtomic: "10000000000000000000", inFmt: "10", inUsd: "10.00", outFmt: "7.50", outUsd: "7.50", relayerFee: "2.40", gasFee: "0.10")
        let blockedFee = CrossRailBridgePolicy.validate(quote: predatoryFeeQuote, origin: .arcUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)
        if case .failure(.feeRatioTooHigh) = blockedFee {} else { Issue.record("Expected feeRatioTooHigh rejection, got \(blockedFee)") }
        // Valid gasless Base USDC EIP-3009 permit passes; tampered value fails closed.
        let validBasePermit = mkQuote(originChainId: 8453, kind: .baseEip3009Permit, deposit: nil, permitValue: "5000000", inAtomic: "5000000", outFmt: "4.975", outUsd: "4.975", relayerFee: "0.025", gasFee: "0")
        #expect(violation(CrossRailBridgePolicy.validate(quote: validBasePermit, origin: .baseUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled)) == nil)
        let tamperedBasePermit = mkQuote(originChainId: 8453, kind: .baseEip3009Permit, deposit: nil, permitValue: "99000000", inAtomic: "5000000", outFmt: "4.975", outUsd: "4.975", relayerFee: "0.025", gasFee: "0")
        if case .failure(.malformedExecutionTarget) = CrossRailBridgePolicy.validate(quote: tamperedBasePermit, origin: .baseUSDC, destination: .tempoUSDCe, profile: .privateCloud, spendPolicy: .disabled) {} else {
            Issue.record("Expected tampered permit value to be rejected")
        }
    }
    // MARK: - 2. Smart Private Router Health Cooldowns & Profile Enforcement
    @Test func smartPrivateRouterHonorsSecurityProfileAndDemotesCooledDownRails() {
        let allReady = PrivateCloudAvailability(
            nearReady: true, veniceReady: true, boundlessReady: true, zkapiReady: true)
        let now = Date(timeIntervalSince1970: 1_796_000_000)
        // Local only -> strictly empty cloud plan.
        let localPlan = SmartPrivateRouter.plan(preset: .coding, availability: allReady, profile: .localOnly, now: now)
        #expect(localPlan.orderedRails.isEmpty)
        // Anon only -> strictly [.zkapi] only.
        let anonPlan = SmartPrivateRouter.plan(preset: .fast, availability: allReady, profile: .anonCloud, now: now)
        #expect(anonPlan.orderedRails == [.zkapi])
        // All modes + healthy -> coding prefers NEAR AI -> Boundless -> Venice -> Anon Inference.
        let tracker = SmartRouterHealthTracker()
        let healthyPlan = SmartPrivateRouter.plan(
            preset: .coding, availability: allReady, profile: .privateCloud,
            health: tracker.snapshot(now: now), now: now)
        #expect(healthyPlan.orderedRails == [.near, .boundless, .venice, .zkapi])
        // Rate-limit NEAR -> Boundless becomes primary; NEAR moves to tail as last resort.
        tracker.recordFailure(for: .near, kind: .rateLimited, now: now)
        let failoverPlan = SmartPrivateRouter.plan(
            preset: .coding, availability: allReady, profile: .privateCloud,
            health: tracker.snapshot(now: now.addingTimeInterval(10)), now: now.addingTimeInterval(10))
        #expect(failoverPlan.primary == .boundless)
        #expect(failoverPlan.orderedRails == [.boundless, .venice, .zkapi, .near])
        #expect(failoverPlan.degradedReasons[.near] != nil)
        // Recovery clears cooldown immediately.
        tracker.recordSuccess(for: .near)
        let recovered = SmartPrivateRouter.plan(
            preset: .coding, availability: allReady, profile: .privateCloud,
            health: tracker.snapshot(now: now.addingTimeInterval(20)), now: now.addingTimeInterval(20))
        #expect(recovered.primary == .near)
    }
    @Test func normalizedRoutingOutcomesAndExactTargetEvidenceParityAcrossSwiftAndRust() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let tracker = SmartRouterHealthTracker()
        // UserCancelled & Auth failures never penalize provider health.
        let cancelled = SmartPrivateRouter.classifyOutcome(rail: .near, errorCode: "user_cancelled")
        #expect(cancelled.kind == .userCancelled && cancelled.cooldownSecs == 0 && !cancelled.penalizesProviderHealth)
        tracker.recordOutcome(for: .near, modelID: "deepseek-v3", outcome: cancelled, now: now)
        #expect(tracker.snapshot(now: now).activeCooldown(for: .near, at: now) == nil)
        let auth = SmartPrivateRouter.classifyOutcome(rail: .venice, errorCode: "venice_unauthorized")
        #expect(auth.kind == .authOrAuthorizationFailure && auth.cooldownSecs == 0 && SmartRouterFailureKind.classify(errorCode: "venice_unauthorized") == nil)
        // TemporarilyBusy scopes cooldown to the saturated model without marking the whole provider down.
        let busy = SmartPrivateRouter.classifyOutcome(rail: .venice, errorCode: "429_rate_limit", retryAfterSeconds: 30)
        #expect(busy.kind == .temporarilyBusy && busy.modelScopedCooldown && busy.cooldownSecs == 30)
        tracker.recordOutcome(for: .venice, modelID: "qwen3-235b", outcome: busy, now: now)
        #expect(tracker.isModelBusy(rail: .venice, modelID: "qwen3-235b", at: now))
        #expect(!tracker.isModelBusy(rail: .venice, modelID: "llama-3.3-70b", at: now))
        #expect(tracker.snapshot(now: now).activeCooldown(for: .venice, at: now) == nil)
        // AcceptedOutcomeUncertain requires reconciliation and is never inferred from a pre-accept timeout.
        let preTimeout = SmartPrivateRouter.classifyOutcome(rail: .boundless, errorCode: "timed_out", acceptedPaidWork: false)
        let postTimeout = SmartPrivateRouter.classifyOutcome(rail: .boundless, errorCode: "timed_out", acceptedPaidWork: true)
        #expect(preTimeout.kind == .unavailable && !preTimeout.requiresReconciliation)
        #expect(postTimeout.kind == .acceptedOutcomeUncertain && postTimeout.requiresReconciliation && !postTimeout.allowsFallback)
        // Exact-target capability evidence distinguishes two endpoints sharing one model ID & refuses unsafe fallback.
        let epA = TargetEvidence(providerId: "Ollama", endpointId: "http://127.0.0.1:11434", exactModelId: "qwen3-vl:8b", advertisedCapabilities: ["chat"], servingContextLimit: 4096, observedAtUnix: 1_800_000_000, expiresAtUnix: 1_800_000_300, source: .providerDeclared)
        let epB = TargetEvidence(providerId: "LM Studio", endpointId: "http://127.0.0.1:1234", exactModelId: "qwen3-vl:8b", advertisedCapabilities: ["chat", "vision", "tools"], servingContextLimit: 32768, observedAtUnix: 1_800_000_000, expiresAtUnix: 1_800_000_300, source: .providerDeclared)
        let req = ExecutionRequirements(requiredInputModalities: [.text, .image], toolMode: .required, requestedContextBudget: 16384, minimumEvidence: .providerDeclared, strictCapabilityMatching: true)
        let decision = LocalServerDiscovery.evaluateTargets(candidates: [epA, epB], requirements: req, nowUnix: 1_800_000_010)
        #expect(decision?.selected?.endpointId == "http://127.0.0.1:1234")
        #expect(decision?.shadowDiffersFromLegacy == true)
        #expect(LocalServerDiscovery.evaluateTargets(candidates: [epA], requirements: req, nowUnix: 1_800_000_010)?.selected == nil)
    }
    // MARK: - 3. Monthly Global & Per-App Spend Caps
    @Test func spendLedgerEnforcesGlobalAndPerAppMonthlyCapsAcrossDaysAndHistoryClear() async throws {
        let tmpDir = try makeCloakTestTempDir("cloak-v06-spend")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let file = tmpDir.appending(path: "spend-receipts.json"), ledger = SpendLedger(file: file)
        let appA = UUID(), appB = UUID()
        var cal = Calendar(identifier: .gregorian); cal.timeZone = .current
        let day1 = cal.date(from: DateComponents(year: 2026, month: 11, day: 1, hour: 12))!
        let day2 = cal.date(from: DateComponents(year: 2026, month: 11, day: 2, hour: 12))!
        let nextMonth = cal.date(from: DateComponents(year: 2026, month: 12, day: 1, hour: 12))!
        let policy = SpendPolicy(enabled: true, dailyLimitMicroUSD: 5_000_000, monthlyLimitMicroUSD: 6_000_000, perCallLimitMicroUSD: 5_000_000)
        func mkSpend(_ key: String, app: UUID, svc: String, max: UInt64) -> SpendQuote {
            SpendQuote(idempotencyKey: key, appID: app, service: svc, provider: "venice", network: .base, expectedChainID: 8453, asset: "USDC", maxMicroUSD: max, leavesThisMac: "test")
        }
        guard case .approved(let r1) = await ledger.authorize(mkSpend("m1", app: appA, svc: "App A", max: 4_000_000), policy: policy, appMonthlyLimitMicroUSD: 4_500_000, now: day1) else {
            Issue.record("Expected first spend to approve"); return
        }
        await ledger.settle(reservationID: r1, actualMicroUSD: 4_000_000)
        await ledger.clearHistory()
        let dAppOver = await ledger.authorize(mkSpend("m2", app: appA, svc: "App A", max: 1_000_000), policy: policy, appMonthlyLimitMicroUSD: 4_500_000, now: day2)
        if case .rejected(.exceedsMonthlyLimit(requested: 1_000_000, remaining: 500_000, limit: 4_500_000)) = dAppOver {} else {
            Issue.record("Expected per-app monthly cap rejection, got \(dAppOver)")
        }
        let dGlobalOver = await ledger.authorize(mkSpend("m3", app: appB, svc: "App B", max: 2_500_000), policy: policy, now: day2)
        if case .rejected(.exceedsMonthlyLimit(requested: 2_500_000, remaining: 2_000_000, limit: 6_000_000)) = dGlobalOver {} else {
            Issue.record("Expected global monthly cap rejection, got \(dGlobalOver)")
        }
        let reloaded = SpendLedger(file: file), snapNov = await reloaded.snapshot(now: day2)
        #expect(snapNov.spentThisMonthMicroUSD == 4_000_000 && snapNov.spendSummary(for: appA).spentThisMonthMicroUSD == 4_000_000)
        if case .approved = await reloaded.authorize(mkSpend("m4", app: appA, svc: "App A", max: 3_000_000), policy: policy, appMonthlyLimitMicroUSD: 4_500_000, now: nextMonth) {} else {
            Issue.record("Expected approval in next calendar month")
        }
    }
    // MARK: - 4. Tamper-Evident Redacted Cloud Receipt Bundle Export
    @Test func cloudReceiptBundleStripsAllRawPIIAndVerifiesIntegrityDigest() throws {
        let prepared = PreparedCloudRequest(
            conversationID: UUID(),
            turnID: UUID(),
            providerName: "NEAR AI",
            modelName: "Qwen/Qwen3.8-27B",
            destination: "NEAR · Qwen3.8-27B",
            transport: "Direct HTTPS · hardware-attested NEAR enclave · E2EE v4",
            outgoingText: "Draft an email to [PERSON_1] at [EMAIL_1] about Project Orion.",
            wireMessages: [
                CloudWireMessage(index: 0, role: "user", content: "Draft an email to [PERSON_1] at [EMAIL_1] about Project Orion."),
            ],
            replacements: [
                CloudRequestReplacement(alias: "[PERSON_1]", original: "SUPER_SECRET_PERSON_NAME", kind: "PERSON"),
                CloudRequestReplacement(alias: "[EMAIL_1]", original: "secret.founder@privatecorp.internal", kind: "EMAIL"),
            ],
            replacementCount: 2,
            includedContext: CloudIncludedContext(priorTurnCount: 0, projectName: "Internal"),
            spending: CloudSpendingSummary(method: "NEAR API key", detail: "Billed to NEAR"),
            rewrittenLocally: false,
            restoresInReply: true)
        let receipt = SentCloudReceipt(from: prepared, restoredPlaceholderCount: 2)
        let bundle = CloudReceiptBundleExporter.makeBundle(
            receipts: [receipt, receipt], // verifies deduplication by turnID
            build: CloudReceiptBundle.BuildPosture(
                release: "0.6.0-dev",
                securityProfile: "All modes",
                binarySHA256: "deadbeef",
                appleCDHash: "cafebabe",
                appleTeamID: "367G3Z7G3J",
                pqKeyFingerprint: "pq1234"))
        #expect(bundle.entries.count == 1)
        #expect(bundle.hasValidIntegrityDigest)
        #expect(bundle.entries[0].replacedKinds == ["EMAIL", "PERSON"])
        #expect(bundle.entries[0].outgoingTextSHA256.count == 64)
        let jsonBytes = try CloudReceiptBundleExporter.encodeJSON(bundle)
        let jsonString = String(decoding: jsonBytes, as: UTF8.self)
        // Strict privacy invariant: neither raw PII originals nor plaintext outgoing text appear in JSON.
        #expect(!jsonString.contains("SUPER_SECRET_PERSON_NAME"))
        #expect(!jsonString.contains("secret.founder@privatecorp.internal"))
        #expect(!jsonString.contains("Project Orion"))
        // Verify owner-only file save (0o600).
        let outURL = FileManager.default.temporaryDirectory
            .appending(path: "cloak-audit-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: outURL) }
        try CloudReceiptBundleExporter.saveOwnerOnly(bundle, to: outURL)
        let attrs = try FileManager.default.attributesOfItem(atPath: outURL.path)
        let perms = (attrs[.posixPermissions] as? Int) ?? 0
        #expect((perms & 0o777) == 0o600)
    }
}
