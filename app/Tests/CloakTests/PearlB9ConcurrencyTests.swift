import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("Pearl B9 Durable Spend, Generation Isolation & Turn Reconciliation")
struct PearlB9ConcurrencyTests {
    @Test("B9: Durable UTC-day ledger preserves spend after clearing or truncating receipts and rolls over at UTC midnight")
    func durableSpendSurvivesClearAndRollsOverUtcDay() {
        let day1 = Date(timeIntervalSince1970: 1_765_756_500) // 2025-12-14 23:55:00 UTC
        let day2 = day1.addingTimeInterval(600)              // 2025-12-15 00:05:00 UTC
        let utcDay1 = PearlFormatting.utcDayString(for: day1)
        let utcDay2 = PearlFormatting.utcDayString(for: day2)
        #expect(utcDay1 != utcDay2)

        let ledger = PearlDailySpendLedgerDTO(
            utcDay: utcDay1,
            settledMicroUsd: 850_000,
            settledTurns: 3,
            conservativeFallbackTurns: 1
        )
        // Even with receipts cleared (`[]`), durable spend + in-flight reservation stays enforced!
        #expect(
            PearlFormatting.effectiveDailySpentMicroUSD(
                ledger: ledger,
                receipts: [],
                inFlightReserved: 150_000,
                now: day1
            ) == 1_000_000
        )
        // Crossing UTC midnight rolls over cleanly to 0 settled (plus any day2 in-flight).
        #expect(
            PearlFormatting.effectiveDailySpentMicroUSD(
                ledger: ledger,
                receipts: [],
                inFlightReserved: 0,
                now: day2
            ) == 0
        )
        // Legacy state (`utcDay == ""`) migrates from today's receipts.
        let legacyReceipt = PearlUsageReceiptDTO(
            timestamp: day1,
            residency: .global,
            endpointHost: "inference.pearlresearch.ai",
            modelId: "pearl/legacy",
            estimatedMicroUsd: 320_000,
            status: "completed",
            redactedSummary: "Legacy turn"
        )
        #expect(
            PearlFormatting.effectiveDailySpentMicroUSD(
                ledger: PearlDailySpendLedgerDTO(),
                receipts: [legacyReceipt],
                inFlightReserved: 80_000,
                now: day1
            ) == 400_000
        )
    }

    @Test("§3: PearlGenerationTracker invalidates late probe, catalog, and stream responses on key/profile/stop/send changes")
    func generationTrackerRejectsStaleResponses() {
        var tracker = PearlGenerationTracker()
        let (p1, c1) = tracker.beginProbe()
        let s1 = tracker.beginSend()
        #expect(tracker.isCurrentProbe(p1))
        #expect(tracker.isCurrentCatalog(c1))
        #expect(tracker.isCurrentSend(s1))

        // Explicit stop invalidates active send without touching unrelated probe generation.
        tracker.invalidateSend()
        #expect(!tracker.isCurrentSend(s1))
        #expect(tracker.isCurrentProbe(p1))

        // New send supersedes prior send.
        let s2 = tracker.beginSend()
        #expect(tracker.isCurrentSend(s2))
        let s3 = tracker.beginSend()
        #expect(!tracker.isCurrentSend(s2))
        #expect(tracker.isCurrentSend(s3))

        // Key rotation or residency change invalidates BOTH probe/catalog AND in-flight send.
        tracker.invalidateAll()
        #expect(!tracker.isCurrentProbe(p1))
        #expect(!tracker.isCurrentCatalog(c1))
        #expect(!tracker.isCurrentSend(s3))
    }

    @Test("§3: PearlTurnReconciler enforces exactly-once settlement, pre-charge release, and conservative missing-usage fallback")
    func turnReconcilerExactlyOnceAndConservativeMissingUsage() {
        // 1. Pre-charge failure releases with $0 and ignores duplicate calls.
        var pre = PearlTurnReconciler(reservationId: 1, reservedMicroUsd: 250_000)
        let r1 = pre.settle(actualMicroUsd: nil, preChargeFailure: true)
        #expect(r1?.chargeMicroUsd == 0 && r1?.usedFallback == false)
        #expect(pre.settle(actualMicroUsd: 250_000, preChargeFailure: false) == nil)

        // 2. Sent turn missing usage (partial stream / cancel) charges conservative reserved amount once.
        var missing = PearlTurnReconciler(reservationId: 2, reservedMicroUsd: 180_000)
        missing.markSent()
        let r2 = missing.settle(actualMicroUsd: nil, preChargeFailure: false)
        #expect(r2?.chargeMicroUsd == 180_000 && r2?.usedFallback == true)
        #expect(missing.settle(actualMicroUsd: 90_000, preChargeFailure: false) == nil)

        // 3. Sent turn with actual usage settles actual amount and does not double-charge.
        var actual = PearlTurnReconciler(reservationId: 3, reservedMicroUsd: 200_000)
        actual.markSent()
        let r3 = actual.settle(actualMicroUsd: 75_000, preChargeFailure: false)
        #expect(r3?.chargeMicroUsd == 75_000 && r3?.usedFallback == false)
        #expect(actual.settle(actualMicroUsd: 75_000, preChargeFailure: false) == nil)
    }

    @Test("B9 & B11 FFI round-trip: reserve, settle, clear_receipts preserves spend, and stale catalog is rejected")
    func pearlFFIDurableSpendAndStaleCatalogRoundTrip() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "cloak-pearl-b9-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        // Save capped profile ($1.00 daily, $0.60 per-req, concurrency 2).
        let profile = PearlConnectionProfileDTO(
            residency: .global,
            maxConcurrency: 2,
            dailySpendCapMicroUsd: 1_000_000,
            perRequestCapMicroUsd: 600_000
        )
        struct SaveParams: Encodable { let dataDir: String; let profile: PearlConnectionProfileDTO }
        let _: PearlPersistedStateDTO = try CloakFFI.invoke("pearl.save_profile", params: SaveParams(dataDir: dir.path, profile: profile))

        // Reserve 600_000 and settle conservatively (missing usage).
        struct ReserveParams: Encodable { let dataDir: String; let estimatedMicroUsd: UInt64 }
        let res1: PearlTurnReservationDTO = try CloakFFI.invoke(
            "pearl.reserve_turn",
            params: ReserveParams(dataDir: dir.path, estimatedMicroUsd: 600_000)
        )
        #expect(res1.inFlightReservedMicroUsd == 600_000)

        struct SettleParams: Encodable {
            let dataDir: String
            let reservationId: UInt64
            let sentToUpstream: Bool
            let receipt: PearlUsageReceiptDTO?
        }
        let receiptNoUsage = PearlUsageReceiptDTO(
            residency: .global,
            endpointHost: "inference.pearlresearch.ai",
            modelId: "pearl/demo",
            estimatedMicroUsd: nil,
            status: "partial_stream",
            partialStream: true,
            redactedSummary: "Partial without usage"
        )
        let settle1: PearlTurnSettlementDTO = try CloakFFI.invoke(
            "pearl.settle_turn",
            params: SettleParams(dataDir: dir.path, reservationId: res1.reservationId, sentToUpstream: true, receipt: receiptNoUsage)
        )
        #expect(!settle1.alreadySettled)
        #expect(settle1.usedConservativeFallback)
        #expect(settle1.settledTodayMicroUsd == 600_000)
        #expect(settle1.inFlightReservedMicroUsd == 0)

        // Clear receipts -> durable spend MUST remain 600_000, blocking a 500_000 turn!
        struct ClearOut: Decodable { let cleared: Bool; let removedCount: Int; let spentTodayMicroUsd: UInt64 }
        let cleared: ClearOut = try CloakFFI.invoke("pearl.clear_receipts", params: CloakFFIDataDirParams(dataDir: dir.path))
        #expect(cleared.cleared && cleared.removedCount == 1 && cleared.spentTodayMicroUsd == 600_000)

        do {
            let _: PearlTurnReservationDTO = try CloakFFI.invoke(
                "pearl.reserve_turn",
                params: ReserveParams(dataDir: dir.path, estimatedMicroUsd: 500_000)
            )
            Issue.record("Expected spend cap block after clearing receipts")
        } catch let err as CloakFFIError {
            #expect(err.code == "pearl_spend_cap_exceeded")
        }

        // B11: parse_models with mismatched key fingerprint must fail closed with pearl_stale_catalog.
        let bodyB64 = Data(#"{"data":[{"id":"pearl/stale"}]}"#.utf8).base64EncodedString()
        struct ParseParams: Encodable {
            let dataDir, bodyBase64, endpointOrigin, keyFingerprint: String
            let residency: PearlResidency
            let currentKeyFingerprint: String
        }
        do {
            let _: PearlCatalogSnapshotDTO = try CloakFFI.invoke(
                "pearl.parse_models",
                params: ParseParams(
                    dataDir: dir.path,
                    bodyBase64: bodyB64,
                    endpointOrigin: "inference.pearlresearch.ai",
                    keyFingerprint: "aaaa1111bbbb",
                    residency: .global,
                    currentKeyFingerprint: "cccc2222dddd"
                )
            )
            Issue.record("Expected pearl_stale_catalog on key mismatch")
        } catch let err as CloakFFIError {
            #expect(err.code == "pearl_stale_catalog")
        }

        // SM-8a & SM-9: clear_catalog purges disk catalog without wiping durable spend, and set_via_tor preserves profile & spend.
        let okCatalog: PearlCatalogSnapshotDTO = try CloakFFI.invoke(
            "pearl.parse_models",
            params: ParseParams(
                dataDir: dir.path,
                bodyBase64: bodyB64,
                endpointOrigin: "inference.pearlresearch.ai",
                keyFingerprint: "cccc2222dddd",
                residency: .global,
                currentKeyFingerprint: "cccc2222dddd"
            )
        )
        #expect(okCatalog.models.count == 1)

        let afterClearCatalog: PearlPersistedStateDTO = try CloakFFI.invoke(
            "pearl.clear_catalog",
            params: CloakFFIDataDirParams(dataDir: dir.path)
        )
        #expect(afterClearCatalog.cachedCatalog == nil)
        #expect(afterClearCatalog.dailySpend?.settledMicroUsd == 600_000)

        struct TorParams: Encodable { let dataDir: String; let viaTor: Bool }
        let afterTorOn: PearlPersistedStateDTO = try CloakFFI.invoke(
            "pearl.set_via_tor",
            params: TorParams(dataDir: dir.path, viaTor: true)
        )
        #expect(afterTorOn.profile.viaTor)
        #expect(afterTorOn.dailySpend?.settledMicroUsd == 600_000)
        let afterTorOff: PearlPersistedStateDTO = try CloakFFI.invoke(
            "pearl.set_via_tor",
            params: TorParams(dataDir: dir.path, viaTor: false)
        )
        #expect(!afterTorOff.profile.viaTor)
        #expect(afterTorOff.dailySpend?.settledMicroUsd == 600_000)
    }

    @Test("SM-3/SM-6/SM-2 macOS contracts: PearlReservationHandle, Chat spend guard, Offline abort, and plain-English Tor copy")
    func macOSStateMachineContracts() throws {
        let appRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let pearlStore = try String(contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Pearl/PearlStore.swift"), encoding: .utf8)
        let pearlView = try String(contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Pearl/PearlWorkspaceView.swift"), encoding: .utf8)
        let chatSending = try String(contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Chat/Model/Chat+Sending.swift"), encoding: .utf8)
        let privateCloud = try String(contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Settings/PrivateCloudPane.swift"), encoding: .utf8)

        #expect(pearlStore.contains("final class PearlReservationHandle"))
        #expect(pearlStore.contains("func handlePolicyChange(settings: AppSettings)"))
        #expect(pearlStore.contains("pearl.clear_catalog"))
        #expect(pearlStore.contains("visionAttachmentGen"))
        #expect(pearlStore.contains("approvingToolID"))
        #expect(pearlStore.contains("limitsDirty"))
        #expect(pearlStore.contains("onBeforeNetworkSend"))
        #expect(pearlView.contains("await store.handlePolicyChange(settings: settings)"))
        #expect(pearlView.contains("supervisor.torSocket != nil"))
        #expect(pearlView.contains("PearlActionGuide.evaluate"))
        #expect(pearlView.contains("virtualizedList"))
        #expect(!pearlView.contains("PagedListFooter"))
        #expect(chatSending.contains("PearlReservationHandle.reserve"))
        #expect(chatSending.contains("onBeforeNetworkSend"))
        #expect(!privateCloud.contains("Fail-closed via Tor"))

        let chatModeSetup = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Chat/ChatModeSetup.swift"),
            encoding: .utf8
        )
        let chatView = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Chat/ChatView.swift"),
            encoding: .utf8
        )
        let chatComposer = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Chat/ChatComposer.swift"),
            encoding: .utf8
        )
        let chatModels = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Chat/Model/Chat+Models.swift"),
            encoding: .utf8
        )
        #expect(chatModeSetup.contains("activePay == .pearl"))
        #expect(chatModeSetup.contains("activePay != .boundless"))
        #expect(chatView.contains("activePayProvider(for: activeConversation).cloudTab"))
        #expect(chatComposer.contains("activePay.usesPearlTor"))
        #expect(chatComposer.contains("PearlStore.syncViaTor"))
        #expect(chatModels.contains("PearlStore.commitCatalogSnapshot"))
        #expect(chatModels.contains("expectedKeyFingerprint: initialKeyFP"))
        #expect(pearlStore.contains("liveFP == expectedKeyFingerprint"))
    }

    @Test("PearlActionGuide covers every blocked human state in strict priority order and PearlConnectionState.keySaved")
    func pearlActionGuideCoversAllBlockedStates() {
        #expect(PearlConnectionState.keySaved.badgeTitle == "Key saved")
        #expect(!PearlConnectionState.keySaved.isConnected)

        let textModel = PearlModelRecordDTO(id: "pearl/text-1", capabilities: [.chat, .tools])
        let visionModel = PearlModelRecordDTO(id: "pearl/vision-1", capabilities: [.chat, .vision])
        let catalog = PearlCatalogSnapshotDTO(
            residency: .global, endpointOrigin: "inference.pearlresearch.ai",
            keyFingerprintPrefix: "deadbeef", fetchedAt: .now, models: [textModel, visionModel]
        )
        let baseProfile = PearlConnectionProfileDTO(
            residency: .global, selectedModelId: "pearl/text-1", dailySpendCapMicroUsd: 1_000_000
        )

        func eval(
            offline: Bool = false, allowsCloud: Bool = true, hasKey: Bool = true,
            conn: PearlConnectionState = .connected(modelCount: 2, latencyMs: 80, host: "inference.pearlresearch.ai"),
            profile: PearlConnectionProfileDTO = baseProfile,
            residencyDraft: PearlResidency = .global, customURL: String = "",
            torRunning: Bool = true, cat: PearlCatalogSnapshotDTO? = catalog,
            spent: UInt64 = 0, vision: Bool = false, doorPaused: Bool = false, wired: Bool = false
        ) -> PearlActionGuide? {
            PearlActionGuide.evaluate(
                offlineSession: offline, allowsCloud: allowsCloud, profileRefusalMessage: "Blocked by profile.",
                hasAPIKey: hasKey, connectionState: conn, profile: profile,
                residencyDraft: residencyDraft, customBaseURLDraft: customURL,
                torRunning: torRunning, catalog: cat, spentTodayMicroUSD: spent,
                hasVisionAttachment: vision, doorPaused: doorPaused, hasWiredAgents: wired
            )
        }

        #expect(eval(offline: true, hasKey: false)?.kind == .offlineSession)
        #expect(eval(allowsCloud: false, hasKey: false)?.kind == .profileBlocked)
        #expect(eval(hasKey: false)?.kind == .noAPIKey)
        #expect(eval(conn: .authFailed("Invalid key"))?.kind == .authFailed)
        #expect(eval(conn: .creditExhausted("Balance $0"))?.kind == .creditExhausted)
        #expect(eval(residencyDraft: .enterpriseCustom, customURL: "http://127.0.0.1/v1")?.kind == .residencyInvalid)
        #expect(eval(residencyDraft: .enterpriseCustom, customURL: "https://eu.example.com/v1")?.kind == .residencyUnapplied)
        var torProf = baseProfile
        torProf.viaTor = true
        #expect(eval(profile: torProf, torRunning: false)?.kind == .torStopped)
        #expect(eval(cat: nil)?.kind == .catalogEmpty)
        var unselProf = baseProfile
        unselProf.selectedModelId = nil
        #expect(eval(profile: unselProf)?.kind == .modelUnselected)
        var missingProf = baseProfile
        missingProf.selectedModelId = "pearl/deleted"
        #expect(eval(profile: missingProf)?.kind == .modelRemoved("pearl/deleted"))
        #expect(eval(spent: 1_000_000)?.kind == .spendCapReached)
        #expect(eval(vision: true)?.kind == .visionUnsupported)
        var visProf = baseProfile
        visProf.selectedModelId = "pearl/vision-1"
        #expect(eval(profile: visProf, vision: true) == nil)
        #expect(eval(doorPaused: true, wired: true)?.kind == .doorPaused)
        #expect(eval() == nil)
    }

    @Test("10x Pearl parity: verified receipts, telemetry summary, preview_egress FFI, session cap reset, 8 agents, and isVisible")
    func pearl10xVerifiedReceiptsPreviewSessionCapAndContracts() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "cloak-pearl-10x-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let euOk = PearlUsageReceiptDTO(
            residency: .enterpriseEu, endpointHost: "inference-eu.pearlresearch.ai",
            modelId: "pearl/eu-1", promptTokens: 200, completionTokens: 80, cachedPromptTokens: 150,
            estimatedMicroUsd: 100_000, status: "completed", viaTor: true, latencyMs: 140,
            privacyMaskedCount: 3, redactedSummary: "EU ok"
        )
        let euBad = PearlUsageReceiptDTO(
            residency: .enterpriseEu, endpointHost: "proxy.evil.example",
            modelId: "pearl/eu-1", status: "completed", viaTor: false, latencyMs: 260,
            privacyMaskedCount: 1, redactedSummary: "Mismatch"
        )
        #expect(euOk.residencyVerified(customBaseURL: nil))
        #expect(!euBad.residencyVerified(customBaseURL: nil))
        #expect(euOk.transportLabel == "Tor · TLS 1.3")
        #expect(euBad.transportLabel == "Direct HTTPS · TLS 1.3")

        let tel = PearlFormatting.summarizeTelemetry(receipts: [euOk, euBad], customBaseURL: nil)
        #expect(tel.avgLatencyMs == 200)
        #expect(tel.cacheHitPct == 75)
        #expect(tel.cachedTokensSaved == 150)
        #expect(tel.verifiedReceiptCount == 1)
        #expect(tel.totalReceiptCount == 2)
        #expect(tel.totalPrivacyMasked == 4)

        // FFI: preview_egress blocks secrets & masks PII locally ($0) and reset_session_spend preserves daily spend.
        let profile = PearlConnectionProfileDTO(
            residency: .enterpriseEu, viaTor: true,
            dailySpendCapMicroUsd: 1_000_000, sessionSpendCapMicroUsd: 200_000, perRequestCapMicroUsd: 500_000
        )
        struct SaveP: Encodable {
            let dataDir: String
            let profile: PearlConnectionProfileDTO
        }
        let _: PearlPersistedStateDTO = try CloakFFI.invoke(
            "pearl.save_profile", params: SaveP(dataDir: dir.path, profile: profile)
        )

        struct PreviewP: Encodable {
            let dataDir: String
            let systemPrompt: String
            let userPrompt: String
        }
        let prevOk: PearlEgressPreviewDTO = try CloakFFI.invoke(
            "pearl.preview_egress",
            params: PreviewP(dataDir: dir.path, systemPrompt: "Sys", userPrompt: "Mail alice@example.com")
        )
        #expect(prevOk.allowed && prevOk.maskedPiiCount >= 1 && prevOk.localAiMicroUsd == 0)
        #expect(prevOk.residencyHost == "inference-eu.pearlresearch.ai")

        let prevBlocked: PearlEgressPreviewDTO = try CloakFFI.invoke(
            "pearl.preview_egress",
            params: PreviewP(dataDir: dir.path, systemPrompt: "Sys", userPrompt: "sk-prl-infapi-0123456789abcdef01234567")
        )
        #expect(!prevBlocked.allowed && !prevBlocked.blockedSecrets.isEmpty)

        struct ResP: Encodable {
            let dataDir: String
            let estimatedMicroUsd: UInt64
        }
        let r1: PearlTurnReservationDTO = try CloakFFI.invoke(
            "pearl.reserve_turn", params: ResP(dataDir: dir.path, estimatedMicroUsd: 180_000)
        )
        struct SetP: Encodable {
            let dataDir: String
            let reservationId: UInt64
            let sentToUpstream: Bool
            let receipt: PearlUsageReceiptDTO?
        }
        let _: PearlTurnSettlementDTO = try CloakFFI.invoke(
            "pearl.settle_turn",
            params: SetP(dataDir: dir.path, reservationId: r1.reservationId, sentToUpstream: true, receipt: euOk)
        )
        let afterReset: PearlSpendSummaryDTO = try CloakFFI.invoke(
            "pearl.reset_session_spend", params: CloakFFIDataDirParams(dataDir: dir.path)
        )
        #expect((afterReset.sessionSettledMicroUsd ?? 0) == 0 && afterReset.settledTodayMicroUsd == 100_000)

        // Overflow-safe telemetry aggregation on huge token counts.
        let huge = PearlUsageReceiptDTO(
            residency: .global, endpointHost: "inference.pearlresearch.ai", modelId: "pearl/m",
            promptTokens: UInt64.max, cachedPromptTokens: UInt64.max / 2,
            status: "completed", latencyMs: UInt64.max, redactedSummary: "huge"
        )
        let hugeTel = PearlFormatting.summarizeTelemetry(receipts: [huge, huge], customBaseURL: nil)
        #expect(hugeTel.cacheHitPct == 100 || hugeTel.cacheHitPct == 50)
        #expect(hugeTel.avgLatencyMs == UInt64.max / 2)

        let appRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let pearlStore = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Pearl/PearlStore.swift"), encoding: .utf8
        )
        let pearlView = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/Pearl/PearlWorkspaceView.swift"), encoding: .utf8
        )
        let localWork = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/LocalWork/LocalWorkWorkspaceView.swift"),
            encoding: .utf8
        )
        for agentID in ["claude-code", "codex", "hermes", "grok-build", "opencode", "aider", "continue", "cline"] {
            #expect(pearlStore.contains("\"\(agentID)\""))
        }
        #expect(pearlStore.contains("pearl.preview_egress"))
        #expect(pearlStore.contains("pearl.reset_session_spend"))
        #expect(pearlStore.contains("func teardownIfBlocked(settings: AppSettings)"))
        #expect(pearlView.contains("let isVisible: Bool"))
        #expect(pearlView.contains("guard isVisible else { return }"))
        let tdIdx = try #require(pearlView.range(of: "store.teardownIfBlocked(settings: settings)")?.lowerBound)
        let visIdx = try #require(pearlView.range(of: "guard isVisible else { return }")?.lowerBound)
        #expect(tdIdx < visIdx, "Hidden-view policy teardown must execute before guard isVisible")
        #expect(localWork.contains("PearlWorkspaceView(settings: settings, supervisor: supervisor, isVisible: isVisible)"))
    }
}
