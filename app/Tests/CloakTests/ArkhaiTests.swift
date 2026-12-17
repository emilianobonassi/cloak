@testable import CloakControl
import Foundation
import Testing

@Suite("Arkhai SCM State Machines")
struct ArkhaiTests {
    private static let now = ISO8601DateFormatter().date(from: "2026-12-13T12:00:00Z")!

    @Test("Decode, length, and edit state transitions preserve invariants and fail closed")
    func storageAndEditTransitions() throws {
        #expect(ArkhaiDraft.decodeValidated(nil) == .empty)
        for bad in [Data("{bad".utf8), Data("null".utf8)] {
            #expect(ArkhaiDraft.decodeValidated(bad) == .corrupt)
        }
        var outOfRange = ArkhaiDraft()
        outOfRange.review = 4
        #expect(ArkhaiDraft.decodeValidated(try JSONEncoder().encode(outOfRange)) == .corrupt)

        var longField = ArkhaiDraft()
        longField.hours = String(repeating: "1", count: 17)
        #expect(ArkhaiDraft.decodeValidated(try JSONEncoder().encode(longField)) == .corrupt)

        // Pure tab browsing does not mark an empty draft as user content.
        var tabOnly = ArkhaiDraft()
        tabOnly.tab = .sell
        #expect(!tabOnly.hasUserContent)

        // Paste >4096 B and numeric field >16 UTF-8 bytes reject cleanly without clearing review.
        let base = ArkhaiDraft(
            count: "1",
            hours: "2",
            ceiling: "10.00",
            quotes: "A | H200 | 1 | 2 | USD | 3 | 0 | 2027-01-01T00:00Z",
            review: 1
        )
        var overPaste = base
        overPaste.quotes = String(repeating: "x", count: 4097)
        #expect(base.applyingEdit(overPaste) == .rejectedPaste)

        var overUtf8 = base
        overUtf8.hours = "一二三四五六" // 6 chars = 18 UTF-8 bytes
        #expect(base.applyingEdit(overUtf8) == .rejectedField)

        // Editing Sell fields preserves review; editing Market terms clears review.
        var sellEdit = base
        sellEdit.floor = "4.50"
        #expect(base.applyingEdit(sellEdit) == .saved(sellEdit, reviewCleared: false))

        var marketEdit = base
        marketEdit.hours = "3"
        var cleared = marketEdit
        cleared.review = nil
        #expect(base.applyingEdit(marketEdit) == .saved(cleared, reviewCleared: true))
    }

    @Test("Quote comparison enforces BOM trim, NFC dedup, expiry schedule, overflow guard, and sanitized brief")
    func compareExpiryReviewAndBrief() throws {
        let base = ArkhaiDraft(gpu: .H200, count: " 2 ", hours: "\u{FEFF}4 ", ceiling: " 50.00 ")
        #expect(base.requestIssue == nil)
        #expect(ArkhaiDraft(floor: "99999999.99", sellHours: "9999").gross == ArkhaiDraft.usd(99_989_999_990_001))
        #expect(ArkhaiDraft.grouped(9999) == "9,999")

        // >3 rows returns sentinel id=0 without comparing any row.
        let four = (1...4)
            .map { "V\($0) | H200 | 2 | 4 | USD | 5 | 0 | 2027-01-01T00:00Z" }
            .joined(separator: "\n")
        let res4 = ArkhaiDraft(gpu: .H200, count: "2", hours: "4", ceiling: "50", quotes: four).compare(at: Self.now)
        #expect(res4.count == 1)
        #expect(res4[0].id == 0)
        #expect(res4[0].reason?.contains("up to three") == true)

        // BOM trim + NFC duplicate + bidi/control + Feb 30 + exact expiry boundary.
        let bad = [
            "\u{FEFF}Bad\u{202E}Ref | H200 | 2 | 4 | USD | 5 | 0 | 2027-01-01T00:00Z",
            "Feb30 | H200 | 2 | 4 | USD | 5 | 0 | 2026-02-30T00:00Z",
            "Expired | H200 | 2 | 4 | USD | 5 | 0 | 2026-12-13T12:00Z",
        ].joined(separator: "\n")
        let resBad = ArkhaiDraft(gpu: .H200, count: "2", hours: "4", ceiling: "50", quotes: bad).compare(at: Self.now)
        #expect(resBad.allSatisfy { $0.reason != nil })
        #expect(resBad[1].reason?.contains("UTC expiry") == true)
        #expect(resBad[2].reason?.contains("Expired") == true)

        let mixed = [
            "Cafe\u{0301} | H200 | 2 | 4 | USD | 10 | 0 | 2026-12-13T12:05Z",
            "Caf\u{00E9} | H200 | 2 | 4 | USD | 8 | 0 | 2026-12-13T12:05Z",
            "\u{FEFF}SecretSeller | H200 | 2 | 4 | USD | 10.00 | 5.00 | 2026-12-13T12:01Z",
        ].joined(separator: "\n")
        var draft = base
        draft.quotes = mixed
        let rows = draft.compare(at: Self.now)
        #expect(rows[0].reference == "SecretSeller")
        #expect(rows[0].total == 4500)
        #expect(rows[0].reason == nil)
        #expect(rows[1].reason == "Duplicate reference.")
        #expect(rows[2].reason == "Duplicate reference.")
        #expect(draft.nextExpiry(after: Self.now) == ISO8601DateFormatter().date(from: "2026-12-13T12:01:00Z"))

        // Review selection, exact expiry invalidation, orphaned review, and brief verification.
        let selected = try #require(draft.selectReview(3, at: Self.now))
        #expect(selected.review == 3)
        #expect(selected.tab == .deals)
        #expect(selected.reviewState(in: rows) == .active(rows[0]))

        let atExpiry = ISO8601DateFormatter().date(from: "2026-12-13T12:01:00Z")!
        #expect(draft.selectReview(3, at: atExpiry) == nil)

        let brief = try #require(selected.brief(rows))
        #expect(brief.contains("Row 3 (under review) · \(ArkhaiDraft.usd(4500)) total"))
        #expect(!brief.contains("SecretSeller"))
        #expect(selected.verifiedBrief(displayed: brief, at: Self.now) == brief)
        #expect(selected.verifiedBrief(displayed: brief, at: atExpiry) == nil)
        #expect(ArkhaiDraft(review: 2).reviewState(in: []) == .orphaned(2))

        // CloakReturnLink preserves localWorkTabRaw across Work -> Chat -> Back.
        var nav = CloakNavigationState(sphere: .localWork)
        nav.openChat(returnTo: CloakReturnLink(sphere: .localWork, localWorkTabRaw: "Arkhai SCM", label: "Arkhai SCM"))
        #expect(nav.followReturnLink()?.localWorkTabRaw == "Arkhai SCM")
    }

    @Test("Break-UI worst-case dataset handles unbreakable emails, RTL+ZWJ+diacritics, XSS literals, max USD, and 1-char refs")
    func breakUIWorstCaseDatasetInvariants() throws {
        let worstQuotes = [
            "bartholomew.fitzgerald@northwind-industries-holdings.example.com | H200 | 999 | 9999 | USD | 9999.99 | 10000.00 | 2028-02-29T23:59Z",
            "نور الهدى · 👩🏽‍💻 Priya · Đặng Thị Ngọc Hân <script>alert(1)</script> | H200 | 999 | 9999 | USD | 99999999.99 | 99999999.99 | 2028-12-31T23:59Z",
            "J | H200 | 999 | 9999 | USD | 1.00 | 0 | 2025-12-31T23:59Z",
        ].joined(separator: "\n")
        let worst = ArkhaiDraft(
            count: "999",
            hours: "9999",
            ceiling: "99999999.99",
            quotes: worstQuotes,
            review: 1,
            floor: "99999999.99",
            sellHours: "9999"
        )
        #expect(worst.validLength)
        let rows = worst.compare(at: Self.now)
        #expect(rows.count == 3)
        #expect(rows[0].id == 1 && rows[0].reason == nil && rows[0].total == 9_999_990_001)
        #expect(rows[1].id == 2 && rows[1].reason == "Over budget." && rows[1].total == 99_999_999_990_000)
        #expect(rows[2].id == 3 && rows[2].reason == "Expired. Get a fresh quote.")
        let brief = try #require(worst.brief(rows))
        #expect(!brief.contains("bartholomew"))
        #expect(!brief.contains("<script>"))
        #expect(brief.contains("9,999 h"))
    }

    @Test("Finding #17: upcomingExpiries schedules all staggered future quote expiries in ascending order")
    func staggeredUpcomingExpiriesTransitionAllQuotes() throws {
        let iso = ISO8601DateFormatter()
        let t0 = iso.date(from: "2026-12-13T12:00:00Z")!
        let t1 = iso.date(from: "2026-12-13T12:01:00Z")!
        let t2 = iso.date(from: "2026-12-13T12:05:00Z")!
        let t3 = iso.date(from: "2026-12-13T12:12:00Z")!

        let staggered = [
            "Alpha | H200 | 2 | 4 | USD | 6.00 | 6.00 | 2026-12-13T12:12Z",
            "Beta | H200 | 2 | 4 | USD | 5.00 | 0 | 2026-12-13T12:01Z",
            "Gamma | H200 | 2 | 4 | USD | 5.50 | 2.00 | 2026-12-13T12:05Z",
        ].joined(separator: "\n")
        let draft = ArkhaiDraft(gpu: .H200, count: "2", hours: "4", ceiling: "40.00", quotes: staggered)

        // All 3 future expiry instants are scheduled (not just the earliest).
        #expect(draft.upcomingExpiries(after: t0) == [t1, t2, t3])
        #expect(draft.nextExpiry(after: t0) == t1)

        // Check enriched quote breakdown metrics (base, fees, fee share %, per-GPU-hr).
        let atT0 = draft.compare(at: t0)
        #expect(atT0.allSatisfy { $0.reason == nil })
        let alpha = try #require(atT0.first { $0.reference == "Alpha" })
        #expect(alpha.total == 3000)
        #expect(alpha.baseCents == 2400)
        #expect(alpha.feeCents == 600)
        #expect(alpha.feeSharePercent == 20)
        #expect(alpha.effectiveHourlyPerGpuCents == 375)

        // Tick 1: Beta expires at 12:01Z; Gamma and Alpha remain scheduled.
        #expect(draft.upcomingExpiries(after: t1) == [t2, t3])
        #expect(draft.compare(at: t1).filter { $0.reason == nil }.count == 2)

        // Tick 2: Gamma expires at 12:05Z; Alpha remains scheduled.
        #expect(draft.upcomingExpiries(after: t2) == [t3])
        #expect(draft.compare(at: t2).filter { $0.reason == nil }.count == 1)

        // Tick 3: Alpha expires at 12:12Z; zero upcoming ticks remain.
        #expect(draft.upcomingExpiries(after: t3).isEmpty)
        #expect(draft.compare(at: t3).allSatisfy { $0.reason?.hasPrefix("Expired") == true })
    }

    @Test func exactCentsRejectsNonFiniteAndOverflowInputs() {
        #expect(ArkhaiDraft.cents("500.00") == 50_000)
        #expect(ArkhaiDraft.cents("0", allowZero: true) == 0)
        #expect(ArkhaiDraft.cents("0", allowZero: false) == nil)
        for bad in ["nan", "NaN", "inf", "-inf", "1e30", "-5.00", "999999999.99", "12.345", ""] {
            #expect(ArkhaiDraft.cents(bad) == nil)
            #expect(ArkhaiDraft.cents(bad, allowZero: true) == nil)
        }
    }

    @Test("Break-UI hardening: pluralization, bounded expiry countdown, cleanDisplay, and capped sample hardware probe")
    func breakUIFormattingAndSafetyHelpers() {
        #expect(ArkhaiDraft.plural(0, singular: "agent proposal") == "0 agent proposals")
        #expect(ArkhaiDraft.plural(1, singular: "agent proposal") == "1 agent proposal")
        #expect(ArkhaiDraft.plural(1_284, singular: "agent proposal") == "1,284 agent proposals")

        #expect(ArkhaiDraft.cleanDisplay(nil) == nil)
        #expect(ArkhaiDraft.cleanDisplay("   \n\t ") == nil)
        #expect(ArkhaiDraft.cleanDisplay("  gpu-west-1 ") == "gpu-west-1")

        let now = Self.now
        let expired = ArkhaiDraft.formatExpiryCountdown(until: now.addingTimeInterval(-10), now: now)
        #expect(expired.text == "Expired" && expired.isExpired)

        let urgent = ArkhaiDraft.formatExpiryCountdown(until: now.addingTimeInterval(600), now: now)
        #expect(urgent.text == "Expires in 10m" && urgent.isUrgent && !urgent.isExpired)

        let hours = ArkhaiDraft.formatExpiryCountdown(until: now.addingTimeInterval(5 * 3600 + 15 * 60), now: now)
        #expect(hours.text == "Expires in 5h 15m" && !hours.isUrgent)

        let days = ArkhaiDraft.formatExpiryCountdown(until: now.addingTimeInterval(10 * 86_400), now: now)
        #expect(days.text == "Expires in 10d")

        let farFuture = ArkhaiDraft.formatExpiryCountdown(until: Date.distantFuture, now: now)
        #expect(farFuture.text.hasPrefix("Expires ") && !farFuture.isExpired)

        let small = ArkhaiDraft.sampleHardwareProbe(gpu: "H200", count: 4)
        #expect(!small.truncated)
        #expect(small.text.split(whereSeparator: \.isNewline).count == 4)

        let huge = ArkhaiDraft.sampleHardwareProbe(gpu: "H200", count: 999)
        #expect(huge.truncated)
        #expect(huge.text.split(whereSeparator: \.isNewline).count == 16)

        let probeCmd = ArkhaiDraft.guardedHardwareProbeCommand(
            reference: "rack-1\nrm -rf /\r\u{202E}ok",
            dealId: "deal-7\t\u{2028}id"
        )
        let probeLines = probeCmd.components(separatedBy: "\n")
        #expect(probeLines.count == 2)
        #expect(probeLines[0].hasPrefix("# Arkhai SCM hardware probe"))
        #expect(!probeLines[0].contains("\r"))
        #expect(!probeLines[0].contains("\u{202E}"))
        #expect(!probeLines[0].contains("\u{2028}"))
        #expect(probeLines[1] == "nvidia-smi --query-gpu=name,memory.total,ecc.mode.current --format=csv,noheader")
    }

    @Test("State-machine audit P1 #5 & #8: monotonic epoch gate discards stale async responses and deal deadline scheduler sorts unique future dates")
    func epochGateAndDealDeadlineScheduling() {
        var gate = ArkhaiEpochGate()
        let w1 = gate.begin(.wallet)
        let o1 = gate.begin(.orderbook)
        let s1 = gate.begin(.snapshot)
        let r1 = gate.begin(.route)
        #expect(gate.isCurrent(w1, for: .wallet))
        #expect(gate.isCurrent(o1, for: .orderbook))
        #expect(gate.isCurrent(s1, for: .snapshot))
        #expect(gate.isCurrent(r1, for: .route))

        // Starting a newer wallet request (e.g. switching Ethereum Mainnet -> Base Sepolia) invalidates w1 only.
        let w2 = gate.begin(.wallet)
        #expect(!gate.isCurrent(w1, for: .wallet))
        #expect(gate.isCurrent(w2, for: .wallet))
        #expect(gate.isCurrent(s1, for: .snapshot))

        // Invalidating network-bound caches (e.g. clearJournal) discards wallet/orderbook/route while keeping snapshot.
        gate.invalidateNetworkBound()
        #expect(!gate.isCurrent(w2, for: .wallet))
        #expect(!gate.isCurrent(o1, for: .orderbook))
        #expect(!gate.isCurrent(r1, for: .route))
        #expect(gate.isCurrent(s1, for: .snapshot))

        // Profile/Offline change invalidates all 4 domains.
        gate.invalidateAll()
        #expect(!gate.isCurrent(s1, for: .snapshot))

        // Deal deadline scheduling deduplicates, parses fractional & plain RFC3339, and filters past/invalid dates.
        let iso = ISO8601DateFormatter()
        let t0 = iso.date(from: "2026-12-13T12:00:00Z")!
        let deadlines = ArkhaiDraft.upcomingDealDeadlines(from: [
            "2026-12-13T11:59:59Z", // past
            "not-a-date",
            "2026-12-13T14:00:00.250Z",
            "2026-12-13T13:00:00Z",
            "2026-12-13T13:00:00Z", // duplicate
        ], after: t0)
        #expect(deadlines.count == 2)
        #expect(deadlines[0] == iso.date(from: "2026-12-13T13:00:00Z"))
        #expect(deadlines[1] > deadlines[0])
    }

    @Test("P1-1: ArkhaiWalletPolicy blocks wallet creation and live signing until Wallet Terms are accepted")
    func walletTermsGatePolicy() {
        #expect(ArkhaiWalletPolicy.createWalletBlockReason(walletTermsAccepted: false)?.contains("Wallet Terms") == true)
        #expect(ArkhaiWalletPolicy.liveSigningBlockReason(walletTermsAccepted: false)?.contains("Wallet Terms") == true)
        #expect(ArkhaiWalletPolicy.createWalletBlockReason(walletTermsAccepted: true) == nil)
        #expect(ArkhaiWalletPolicy.liveSigningBlockReason(walletTermsAccepted: true) == nil)
    }

    @Test("State-machine action graph: deal action states, next-action priority across onboarding states, and dedup listing merge")
    func dealActionStatesNextActionAndMergeListingQuote() {
        let iso = ISO8601DateFormatter()
        let now = iso.date(from: "2026-12-15T12:00:00Z")!
        let past = "2026-12-15T11:00:00Z"
        let future = "2026-12-15T14:00:00Z"

        #expect(ArkhaiDealActionState.evaluate(stage: "demand", isLive: false, broadcastStatus: nil, escrowUid: nil, reclaimDeadlineUtc: past, now: now) == .demandExpired)
        #expect(ArkhaiDealActionState.evaluate(stage: "demand", isLive: true, broadcastStatus: "approvePending", escrowUid: nil, reclaimDeadlineUtc: future, now: now) == .awaitingApproveTx)
        #expect(ArkhaiDealActionState.evaluate(stage: "demand", isLive: true, broadcastStatus: "approveConfirmed", escrowUid: nil, reclaimDeadlineUtc: future, now: now) == .readyToLock(resumeAfterApprove: true))
        #expect(ArkhaiDealActionState.evaluate(stage: "escrowLocked", isLive: true, broadcastStatus: "pendingReceipt", escrowUid: nil, reclaimDeadlineUtc: future, now: now) == .awaitingEscrowConfirm)
        #expect(ArkhaiDealActionState.evaluate(stage: "escrowLocked", isLive: true, broadcastStatus: "confirmed", escrowUid: "0x11", reclaimDeadlineUtc: future, now: now) == .readyToVerifyHardware)
        #expect(ArkhaiDealActionState.evaluate(stage: "fulfilled", isLive: false, broadcastStatus: nil, escrowUid: nil, reclaimDeadlineUtc: future, now: now) == .fulfilledSim)
        #expect(ArkhaiDealActionState.evaluate(stage: "fulfilled", isLive: true, broadcastStatus: "confirmed", escrowUid: "0x11", reclaimDeadlineUtc: future, now: now) == .fulfilledLive)
        let disputedWait = ArkhaiDealActionState.evaluate(stage: "disputed", isLive: true, broadcastStatus: "confirmed", escrowUid: "0x11", reclaimDeadlineUtc: future, now: now)
        if case .disputedWaitingDeadline(let rem) = disputedWait { #expect(rem.contains("2h")) } else { Issue.record("expected disputedWaitingDeadline") }
        #expect(ArkhaiDealActionState.evaluate(stage: "disputed", isLive: true, broadcastStatus: "confirmed", escrowUid: "0x11", reclaimDeadlineUtc: past, now: now) == .readyToReclaim)
        #expect(ArkhaiDealActionState.evaluate(stage: "disputed", isLive: false, broadcastStatus: nil, escrowUid: nil, reclaimDeadlineUtc: future, now: now) == .readyToReclaim)
        #expect(ArkhaiDealActionState.evaluate(stage: "reclaimable", isLive: true, broadcastStatus: "reclaimPending", escrowUid: "0x11", reclaimDeadlineUtc: past, now: now) == .awaitingReclaimConfirm)
        #expect(ArkhaiDealActionState.evaluate(stage: "settled", isLive: false, broadcastStatus: nil, escrowUid: nil, reclaimDeadlineUtc: past, now: now) == .terminal(settled: true))

        // Next-action priority across onboarding & portfolio states
        #expect(ArkhaiDraft.nextAction(liveMode: true, network: "ethereumMainnet", postureAllowed: false, walletTermsAccepted: false, hasWallet: false, walletChecked: false, hasMinGas: false, usdcMicro: 0, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.kind == .openPrivacySettings)
        #expect(ArkhaiDraft.nextAction(liveMode: true, network: "baseMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: true, usdcMicro: 100, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.kind == .switchToMainnet)
        #expect(ArkhaiDraft.nextAction(liveMode: true, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: false, hasWallet: false, walletChecked: false, hasMinGas: false, usdcMicro: 0, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.kind == .reviewWalletTerms)
        #expect(ArkhaiDraft.nextAction(liveMode: true, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: false, walletChecked: false, hasMinGas: false, usdcMicro: 0, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.kind == .createWallet)
        #expect(ArkhaiDraft.nextAction(liveMode: true, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: false, hasMinGas: false, usdcMicro: 0, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.kind == .checkBalances)
        #expect(ArkhaiDraft.nextAction(liveMode: true, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: false, usdcMicro: 0, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.kind == .fundWallet)
        #expect(ArkhaiDraft.nextAction(liveMode: false, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: true, usdcMicro: 100, dealStates: [.awaitingEscrowConfirm, .readyToReclaim], pendingLiveProposals: 1, hasQuotes: true)?.kind == .checkPendingTx)
        #expect(ArkhaiDraft.nextAction(liveMode: false, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: true, usdcMicro: 100, dealStates: [.readyToReclaim], pendingLiveProposals: 1, hasQuotes: true)?.kind == .reclaimDeal)
        #expect(ArkhaiDraft.nextAction(liveMode: false, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: true, usdcMicro: 100, dealStates: [.demandExpired], pendingLiveProposals: 0, hasQuotes: false)?.kind == .lockDeal)
        #expect(ArkhaiDraft.nextAction(liveMode: false, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: true, usdcMicro: 100, dealStates: [], pendingLiveProposals: 0, hasQuotes: false)?.primaryLabel == "Try Example Offers")
        #expect(ArkhaiDraft.nextAction(liveMode: false, network: "ethereumMainnet", postureAllowed: true, walletTermsAccepted: true, hasWallet: true, walletChecked: true, hasMinGas: true, usdcMicro: 100, dealStates: [.terminal(settled: true)], pendingLiveProposals: 0, hasQuotes: false) == nil)

        // mergeListingQuote deduplicates canonical NFC references and keeps <= 3 rows
        let line1 = "Cafe\u{0301} | H200 | 1 | 4 | USD | 3.15 | 0.00 | 2028-01-01T00:00Z"
        let line2 = "rack-b | H200 | 1 | 4 | USD | 3.20 | 0.00 | 2028-01-01T00:00Z"
        let updated = "Caf\u{00E9} | H200 | 1 | 4 | USD | 2.95 | 0.00 | 2028-01-01T00:00Z"
        let merged = ArkhaiDraft.mergeListingQuote(existing: "\(line1)\n\(line2)", newLine: updated)
        #expect(merged.split(whereSeparator: \.isNewline).count == 2)
        #expect(merged.contains("2.95"))
        #expect(!merged.contains("3.15"))

        // P0-3, P0-4, P1-2, P1-3(1): restage mode resolution, dismiss guard, and env epoch vs snapshot epoch isolation
        #expect(!ArkhaiDraft.resolvedRestageLiveMode(requestedLive: false, liveModeEnabled: true, network: "ethereumMainnet"))
        #expect(!ArkhaiDraft.resolvedRestageLiveMode(requestedLive: nil, liveModeEnabled: false, network: "ethereumMainnet"))
        #expect(ArkhaiDraft.resolvedRestageLiveMode(requestedLive: nil, liveModeEnabled: true, network: "ethereumMainnet"))
        #expect(!ArkhaiDraft.resolvedRestageLiveMode(requestedLive: true, liveModeEnabled: true, network: "baseMainnet"))

        #expect(ArkhaiDraft.canDismissDeal(stage: "demand", approveTxHash: nil, escrowTxHash: nil, reclaimTxHash: nil, escrowUid: nil, broadcastStatus: "simulated"))
        #expect(!ArkhaiDraft.canDismissDeal(stage: "demand", approveTxHash: "0xabc", escrowTxHash: nil, reclaimTxHash: nil, escrowUid: nil, broadcastStatus: "approveConfirmed"))
        #expect(!ArkhaiDraft.canDismissDeal(stage: "demand", approveTxHash: nil, escrowTxHash: nil, reclaimTxHash: nil, escrowUid: nil, broadcastStatus: "lockSubmitting"))
        #expect(!ArkhaiDraft.canDismissDeal(stage: "escrowLocked", approveTxHash: nil, escrowTxHash: nil, reclaimTxHash: nil, escrowUid: nil, broadcastStatus: "simulated"))

        var gate = ArkhaiEpochGate()
        let env0 = gate.env
        let sA = gate.begin(.snapshot)
        let sB = gate.begin(.snapshot)
        #expect(!gate.isCurrent(sA, for: .snapshot))
        #expect(gate.isCurrent(sB, for: .snapshot))
        #expect(gate.isCurrentEnv(env0))
        gate.invalidateAll()
        #expect(!gate.isCurrentEnv(env0))

        // 10x upgrade: (generation, revision) EpochToken & inline virtual list filter helpers
        let csTok = gate.beginToken(.clearSign)
        #expect(gate.isCurrent(csTok, for: .clearSign))
        gate.invalidateNetworkBound()
        #expect(!gate.isCurrent(csTok, for: .clearSign))
        let snapTok = gate.beginToken(.snapshot)
        #expect(gate.isCurrent(snapTok, for: .snapshot))
        gate.invalidateAll()
        #expect(!gate.isCurrent(snapTok, for: .snapshot))

        #expect(ArkhaiDraft.isInFlightBroadcast("approvePending", isLive: true))
        #expect(!ArkhaiDraft.isInFlightBroadcast("approvePending", isLive: false))
        #expect(!ArkhaiDraft.isInFlightBroadcast("confirmed", isLive: true))
        #expect(ArkhaiDraft.dealMatchesFilter(stage: "escrowLocked", isLive: true, broadcastStatus: "pendingReceipt", filter: .pendingTx))
        #expect(ArkhaiDraft.dealMatchesFilter(stage: "disputed", isLive: false, broadcastStatus: nil, filter: .reclaimable))
        #expect(ArkhaiDraft.dealMatchesFilter(stage: "settled", isLive: false, broadcastStatus: nil, filter: .done))
        #expect(!ArkhaiDraft.dealMatchesFilter(stage: "demand", isLive: false, broadcastStatus: nil, filter: .done))
        #expect(ArkhaiDraft.matchesSearch("h200", fields: ["rack-west", "H200", nil]))
        #expect(!ArkhaiDraft.matchesSearch("b200", fields: ["rack-west", "H200", nil]))
        #expect(ArkhaiDraft.matchesSearch("   ", fields: [nil]))
    }
}
