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
        #expect(pearlView.contains("await store.handlePolicyChange(settings: settings)"))
        #expect(pearlView.contains("supervisor.torSocket == nil"))
        #expect(chatSending.contains("PearlReservationHandle.reserve"))
        #expect(!privateCloud.contains("Fail-closed via Tor"))
    }
}
