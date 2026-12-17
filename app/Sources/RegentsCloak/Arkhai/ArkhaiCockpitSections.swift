import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

struct ArkhaiSmartExtractSection: View {
    @Binding var rawPaste: String
    let extraction: QuoteExtractionResultDTO?
    let feedback: ArkhaiInlineFeedback?
    let isBusy: Bool
    let onApplyDuration: (Int) -> Void
    let onExtractAndScrub: () -> Void
    let onLoadAndCompareSample: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                arkhaiVerbatimNote("Paste offers from Slack, Discord, or JSON. Cloak removes private details locally.", font: .callout)
            } trailing: {
                TMFlowLayout(spacing: 5) {
                    ForEach([1, 4, 24, 168], id: \.self) { hrs in
                        Button(hrs == 168 ? "7d" : "\(hrs)h") { onApplyDuration(hrs) }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                }
            }
            let rawBytes = rawPaste.utf8.count
            TextEditor(text: $rawPaste)
                .arkhaiCodeEditorBox(font: .callout.monospaced(), minHeight: 62, maxHeight: 108, label: "Paste raw GPU offers to compare")
            if rawBytes > 8_192 {
                Text(verbatim: "\(ArkhaiDraft.grouped(rawBytes)) / \(ArkhaiDraft.grouped(16_384)) B")
                    .font(.caption).foregroundStyle(rawBytes > 16_384 ? .red : (rawBytes >= 14_745 ? .orange : .secondary)).monospacedDigit()
            }
            TMFlowLayout(spacing: 8) {
                Button(action: onExtractAndScrub) {
                    ArkhaiBusyLabel(title: "Compare Offers", busyTitle: "Comparing…", symbol: "sparkles", isBusy: isBusy)
                }
                .buttonStyle(.cloakProminent).controlSize(.small)
                .disabled(isBusy)
                Button(action: onLoadAndCompareSample) {
                    ArkhaiBusyLabel(title: "Try Example Offers", busyTitle: "Loading…", isBusy: isBusy)
                }
                .buttonStyle(.cloakPush).controlSize(.small).disabled(isBusy)
            }
            if let feedback {
                ArkhaiFeedbackLine(feedback: feedback, onTryExamples: onLoadAndCompareSample)
            }
            if let ex = extraction {
                let capped: ([String]) -> String = { items in
                    let shown = items.prefix(8).joined(separator: "; ")
                    return items.count > 8 ? "\(shown) (+ \(ArkhaiDraft.grouped(items.count - 8)) more)" : shown
                }
                if ex.injectionFlagged {
                    arkhaiVerbatimBanner("Untrusted instructions blocked: \(capped(ex.injectionReasons))", color: .red, symbol: "xmark.octagon.fill")
                } else if ex.disclosureBlocked {
                    arkhaiVerbatimBanner("Private details blocked before comparison: \(capped(ex.disclosureFindings))", color: .red, symbol: "hand.raised.fill")
                }
            }
        }
    }
}

struct ArkhaiAlkahestDealsSection: View {
    let store: ArkhaiStore
    let deals: [AlkahestDealDTO]
    let now: Date
    let ephemeralSpecOverride: EphemeralNodeSpecDTO?
    let fundingPlanOverride: ShieldedFundingPlanDTO?
    @Binding var probeTextByDeal: [String: String]
    let onCopyText: (String, String) -> Void
    let onNotice: (String, Tone) -> Void
    @State private var dealsQuery = ""
    @State private var dealFilter: ArkhaiDraft.DealFilter = .all
    @State private var expandedDeals: Set<String> = []
    @State private var expandedProbes: Set<String> = []

    var body: some View {
        let inFlightCount = deals.filter {
            ArkhaiDraft.isInFlightBroadcast($0.broadcastStatus, isLive: $0.isLive)
        }.count
        let filteredDeals = deals.filter { deal in
            ArkhaiDraft.dealMatchesFilter(
                stage: deal.stage,
                isLive: deal.isLive,
                broadcastStatus: deal.broadcastStatus,
                filter: dealFilter
            ) && ArkhaiDraft.matchesSearch(
                dealsQuery,
                fields: [deal.reference, deal.dealId, deal.gpu, deal.stage, deal.escrowTxHash, deal.escrowUid]
            )
        }
        let activeSpec = ephemeralSpecOverride ?? store.ephemeralNodeSpec
        let activePlan = fundingPlanOverride ?? store.shieldedFundingPlan
        Section("Escrow Deals") {
            InlineNoticeBanner(
                store.snapshot?.honestyNotice ?? "Simulation mode — no funds leave your wallet.",
                tone: store.liveModeEnabled ? .working : .off,
                symbol: store.liveModeEnabled ? "network" : "shield"
            )
            if deals.isEmpty {
                arkhaiVerbatimNote("No deals yet. Compare an offer in Market and select Start Escrow.", font: .callout)
            } else {
                if deals.count > 1 || inFlightCount > 0 {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 4) {
                        TMFlowLayout(spacing: 6) {
                            ForEach(ArkhaiDraft.DealFilter.allCases, id: \.self) { f in
                                if dealFilter == f {
                                    Button(f.rawValue) { dealFilter = f }
                                        .buttonStyle(.cloakProminent).controlSize(.small)
                                } else {
                                    Button(f.rawValue) { dealFilter = f }
                                        .buttonStyle(.cloakPush).controlSize(.small)
                                }
                            }
                        }
                    } trailing: {
                        if inFlightCount > 0 {
                            let postureAllowed = store.settings.effectiveSecurityProfile == .privateCloud
                                && !store.settings.offlineSessionEnforced
                            Button { Task { await store.reconcileAllPending() } } label: {
                                ArkhaiBusyLabel(
                                    title: "Check All Pending (\(ArkhaiDraft.grouped(inFlightCount)))",
                                    busyTitle: "Checking…",
                                    symbol: "arrow.clockwise",
                                    isBusy: store.isReconcilingAll
                                )
                            }
                            .buttonStyle(.cloakProminent).controlSize(.small)
                            .disabled(store.isReconcilingAll || !postureAllowed)
                        }
                    }
                }
                YukonInlineFilterBar(
                    prompt: "Filter deals by provider, GPU, or tx hash",
                    query: $dealsQuery,
                    shownCount: filteredDeals.count,
                    totalCount: deals.count
                )
                if filteredDeals.isEmpty {
                    arkhaiVerbatimNote("No deals match your current filter.", font: .callout)
                } else {
                    YukonBoundedList(count: filteredDeals.count, threshold: 4, height: 420, spacing: 10) {
                        ForEach(filteredDeals) { dealCard($0) }
                    }
                }
            }
            if let spec = activeSpec {
                let engineTag = ArkhaiDraft.cleanDisplay(spec.engine).map { " (\($0.uppercased()))" } ?? ""
                let specDealSuffix = (ephemeralSpecOverride == nil ? ArkhaiDraft.cleanDisplay(store.ephemeralSpecDealId) : nil).map { " · \($0)" } ?? ""
                let transportLine = [ArkhaiDraft.cleanDisplay(spec.transport), CloakDateFormat.isoTimestamp(spec.leaseExpiresUtc).map { "Auto-teardown \($0)" }].compactMap { $0 }.joined(separator: " · ")
                VStack(alignment: .leading, spacing: 6) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                        TMFlowLayout(spacing: 6) {
                            arkhaiVerbatimNote("Private Node Setup\(engineTag)\(specDealSuffix)", font: .callout.weight(.semibold), color: .primary)
                            CalmStatusLabel(spec.allowed ? "Lease-Bounded" : "Blocked", spec.allowed ? .ready : .blocked)
                        }
                    } trailing: {
                        if ephemeralSpecOverride == nil {
                            Button("Done") { store.ephemeralNodeSpec = nil }.buttonStyle(.link).font(.caption)
                        }
                    }
                    if !transportLine.isEmpty { arkhaiVerbatimNote(transportLine) }
                    if let reason = spec.blockReason {
                        arkhaiVerbatimBanner(reason, color: .red, symbol: "hand.raised.fill")
                    } else {
                        ScrollView(.vertical) {
                            Text(verbatim: spec.launchCommand).font(.caption2.monospaced()).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxHeight: 96).environment(\.layoutDirection, .leftToRight)
                        Button("Copy Launch Command") { onCopyText(spec.launchCommand, "Launch command copied") }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                }.padding(.vertical, 4)
            }
            if let plan = activePlan {
                let planDealSuffix = (fundingPlanOverride == nil ? ArkhaiDraft.cleanDisplay(store.fundingPlanDealId) : nil).map { " · \($0)" } ?? ""
                let planMeta = [ArkhaiDraft.cleanDisplay(plan.privacyRail), ArkhaiDraft.cleanDisplay(plan.ephemeralBuyerNote)].compactMap { $0 }.joined(separator: " · ")
                VStack(alignment: .leading, spacing: 6) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                        TMFlowLayout(spacing: 6) {
                            arkhaiVerbatimNote("Private Funding Plan\(planDealSuffix)", font: .callout.weight(.semibold), color: .primary)
                            CalmStatusLabel("Exact Amount", .ready, symbol: "lock.shield")
                        }
                    } trailing: {
                        if fundingPlanOverride == nil {
                            Button("Done") { store.shieldedFundingPlan = nil }.buttonStyle(.link).font(.caption)
                        }
                    }
                    if !planMeta.isEmpty { arkhaiVerbatimNote(planMeta) }
                    CopyableAddressRow("Exact U256", value: plan.exactU256Hex) { onCopyText(plan.exactU256Hex, "Exact amount hex copied") }
                }.padding(.vertical, 4)
            }
        }
    }

    private func dealCard(_ deal: AlkahestDealDTO) -> some View {
        let probe = Binding<String>(get: { probeTextByDeal[deal.dealId] ?? "" }, set: { probeTextByDeal[deal.dealId] = $0 })
        let probeOpen = Binding<Bool>(get: { expandedProbes.contains(deal.dealId) }, set: { if $0 { expandedProbes.insert(deal.dealId) } else { expandedProbes.remove(deal.dealId) } })
        let isExpanded = expandedDeals.contains(deal.dealId)
        let ref = ArkhaiDraft.cleanDisplay(deal.reference)
        let heading = ref.map { "\u{2068}\($0)\u{2069}" } ?? (ArkhaiDraft.cleanDisplay(deal.dealId) ?? "Deal")
        let metaParts = [
            "\(ArkhaiDraft.grouped(Int(deal.gpuCount))) × \(deal.gpu)",
            "\(ArkhaiDraft.grouped(Int(deal.hours))) h",
            CloakDateFormat.isoTimestamp(deal.reclaimDeadlineUtc).map { "Reclaim after \($0)" },
            CloakDateFormat.isoTimestamp(deal.lastReconciledAtUtc).map { "Checked \($0)" },
        ].compactMap { $0 }
        let dealAction = ArkhaiDealActionState.evaluate(
            stage: deal.stage, isLive: deal.isLive, broadcastStatus: deal.broadcastStatus,
            escrowUid: deal.escrowUid, reclaimDeadlineUtc: deal.reclaimDeadlineUtc, now: now
        )
        let canProbe = dealAction == .readyToVerifyHardware || deal.stage == "disputed"
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                TMFlowLayout(spacing: 6) {
                    Text(verbatim: heading)
                        .font(.callout.weight(.semibold)).monospacedDigit().textSelection(.enabled)
                        .lineLimit(isExpanded ? nil : 4).fixedSize(horizontal: false, vertical: true)
                    if deal.isLive {
                        CalmStatusLabel(ArkhaiStore.networkTitle(deal.network), .working, symbol: "network")
                    }
                    if let st = ArkhaiDraft.cleanDisplay(deal.broadcastStatus), deal.isLive {
                        let tone: Tone = (st == "confirmed" || st == "reclaimed") ? .ready
                            : ((st == "reverted" || st == "approveReverted" || st == "reclaimReverted") ? .blocked : .attention)
                        CalmStatusLabel(ArkhaiStore.broadcastStatusDisplay(st), tone)
                    }
                    if let src = ArkhaiDraft.cleanDisplay(deal.proposalSource) {
                        let badgeSrc = src.count > 32 ? "\(src.prefix(31))…" : src
                        CalmStatusLabel("Via \u{2068}\(badgeSrc)\u{2069}", .off, sep: true).help("Proposed by \(src)")
                    }
                }
            } trailing: {
                Text(verbatim: ArkhaiDraft.usd(Int(clamping: deal.totalCents)))
                    .font(.headline).monospacedDigit().fixedSize()
            }
            if (ref?.count ?? 0) > 160 {
                Button(isExpanded ? "Show less" : "Show full reference") { if isExpanded { expandedDeals.remove(deal.dealId) } else { expandedDeals.insert(deal.dealId) } }
                    .buttonStyle(.link).font(.caption2)
            }
            arkhaiVerbatimNote(metaParts.joined(separator: " · "))
            AlkahestLifecycleRail(stage: deal.stage)
            if let atx = ArkhaiDraft.cleanDisplay(deal.approveTxHash) {
                CopyableAddressRow("USDC Approve Tx", value: atx) { onCopyText(atx, "Approve transaction hash copied") }
            }
            if let tx = ArkhaiDraft.cleanDisplay(deal.escrowTxHash) {
                CopyableAddressRow("Escrow Tx", value: tx) { onCopyText(tx, "Transaction hash copied") }
            }
            if let uid = ArkhaiDraft.cleanDisplay(deal.escrowUid) {
                CopyableAddressRow("Escrow UID", value: uid) { onCopyText(uid, "Escrow UID copied") }
            }
            if let rtx = ArkhaiDraft.cleanDisplay(deal.reclaimTxHash) {
                CopyableAddressRow("Reclaim Tx", value: rtx) { onCopyText(rtx, "Reclaim hash copied") }
            }
            let dealBusy = store.isDealBusy(deal.dealId)
            let canDismiss = ArkhaiDraft.canDismissDeal(
                stage: deal.stage,
                approveTxHash: deal.approveTxHash,
                escrowTxHash: deal.escrowTxHash,
                reclaimTxHash: deal.reclaimTxHash,
                escrowUid: deal.escrowUid,
                broadcastStatus: deal.broadcastStatus
            )
            TMFlowLayout(spacing: 8) {
                switch dealAction {
                case .readyToLock(let resume):
                    Button { store.beginSigning(deal: deal, actionKind: "lock") } label: {
                        Label(resume ? "Resume Lock USDC" : "Review & Lock", systemImage: "touchid")
                    }.buttonStyle(.cloakProminent).controlSize(.small)
                case .demandExpired:
                    CalmStatusLabel("Deadline Passed", .attention, symbol: "clock.badge.xmark")
                    Button { Task { await store.restageDeal(deal) } } label: {
                        ArkhaiBusyLabel(title: "Re-stage Fresh Terms", busyTitle: "Re-staging…", isBusy: dealBusy)
                    }.buttonStyle(.cloakProminent).controlSize(.small).disabled(dealBusy)
                    if canDismiss {
                        Button("Dismiss", role: .destructive) { Task { await store.dismissDeal(dealId: deal.dealId) } }
                            .buttonStyle(.cloakPush).controlSize(.small).disabled(dealBusy)
                    }
                case .awaitingApproveTx, .awaitingEscrowConfirm, .awaitingReclaimConfirm:
                    Button { Task { await store.reconcileOnchain(dealId: deal.dealId) } } label: {
                        ArkhaiBusyLabel(title: "Check Status", busyTitle: "Checking…", isBusy: dealBusy)
                    }.buttonStyle(.cloakProminent).controlSize(.small).disabled(dealBusy)
                case .readyToVerifyHardware:
                    if !probeOpen.wrappedValue {
                        Button("Verify Hardware") { expandedProbes.insert(deal.dealId) }
                            .buttonStyle(.cloakProminent).controlSize(.small)
                    }
                case .fulfilledSim:
                    Button { Task { await store.settleOrReclaim(dealId: deal.dealId, action: "settle") } } label: {
                        ArkhaiBusyLabel(title: "Settle Escrow", busyTitle: "Settling…", isBusy: dealBusy)
                    }.buttonStyle(.cloakProminent).controlSize(.small).disabled(dealBusy)
                case .fulfilledLive:
                    CalmStatusLabel("Verified · Provider Release Ready", .ready, symbol: "checkmark.seal")
                case .disputedWaitingDeadline(let remaining):
                    CalmStatusLabel("Reclaim unlocks \(remaining)", .attention, symbol: "clock")
                case .readyToReclaim:
                    if deal.isLive {
                        Button { store.beginSigning(deal: deal, actionKind: "reclaim") } label: {
                            ArkhaiBusyLabel(
                                title: "Review & Reclaim USDC",
                                busyTitle: "Reclaiming…",
                                symbol: "touchid",
                                isBusy: dealBusy
                            )
                        }.buttonStyle(.cloakProminent).controlSize(.small).disabled(dealBusy || deal.escrowUid == nil)
                    } else {
                        Button { Task { await store.settleOrReclaim(dealId: deal.dealId, action: "reclaim") } } label: {
                            ArkhaiBusyLabel(title: "Reclaim Full Escrow", busyTitle: "Reclaiming…", isBusy: dealBusy)
                        }.buttonStyle(.cloakProminent).controlSize(.small).disabled(dealBusy)
                    }
                case .terminal:
                    EmptyView()
                }
                let isInFlightAction = [
                    ArkhaiDealActionState.awaitingApproveTx,
                    .awaitingEscrowConfirm,
                    .awaitingReclaimConfirm,
                ].contains(dealAction)
                if deal.isLive && !isInFlightAction
                    && (deal.escrowTxHash != nil || deal.approveTxHash != nil || deal.reclaimTxHash != nil)
                {
                    Button { Task { await store.reconcileOnchain(dealId: deal.dealId) } } label: {
                        ArkhaiBusyLabel(title: "Check Status", busyTitle: "Checking…", isBusy: dealBusy)
                    }.buttonStyle(.cloakPush).controlSize(.small).disabled(dealBusy)
                }
                Menu("More") {
                    Button("Private Node Setup") { Task { await store.loadEphemeralNodeSpec(dealId: deal.dealId) } }
                    Button("Private Funding Plan") { Task { await store.loadShieldedFundingPlan(dealId: deal.dealId) } }
                    if canDismiss && dealAction != .demandExpired {
                        Button("Dismiss Draft Deal", role: .destructive) {
                            Task { await store.dismissDeal(dealId: deal.dealId) }
                        }
                    }
                }
                .menuStyle(.borderlessButton).controlSize(.small).fixedSize()
            }
            if let dealFeedback = store.dealFeedbackById[deal.dealId] {
                ArkhaiFeedbackLine(
                    feedback: dealFeedback,
                    onOpenPrivacySettings: { AppDelegate.current?.showSettings(on: .general) }
                )
            }
            if canProbe {
                DisclosureGroup("Verify delivered hardware", isExpanded: probeOpen) {
                    VStack(alignment: .leading, spacing: 7) {
                        TextEditor(text: probe)
                            .arkhaiCodeEditorBox(font: .caption.monospaced(), minHeight: 54, maxHeight: 104, label: "Paste nvidia-smi CSV for \(deal.dealId)")
                        TMFlowLayout(spacing: 8) {
                            Button {
                                let trimmed = probe.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines)
                                if trimmed.isEmpty {
                                    store.dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(
                                        text: "Paste nvidia-smi output above, or select Try Valid \(deal.gpu) or Try Spoofed GPU first.",
                                        tone: .attention
                                    )
                                    return
                                }
                                Task { await store.verifyHardware(dealId: deal.dealId, rawText: trimmed) }
                            } label: {
                                ArkhaiBusyLabel(title: "Verify Hardware", busyTitle: "Verifying…", isBusy: dealBusy)
                            }
                            .buttonStyle(.cloakProminent).controlSize(.small).disabled(dealBusy)
                            Button("Copy SSH Command") {
                                onCopyText(
                                    ArkhaiDraft.guardedHardwareProbeCommand(reference: deal.reference, dealId: deal.dealId),
                                    "Hardware check command copied"
                                )
                                store.dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(text: "Hardware check SSH command copied.", tone: .ready)
                            }.buttonStyle(.cloakPush).controlSize(.small)
                            Button("Try Valid \(deal.gpu)") {
                                let sample = ArkhaiDraft.sampleHardwareProbe(gpu: deal.gpu, count: Int(deal.gpuCount))
                                probe.wrappedValue = sample.text
                                store.dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(
                                    text: sample.truncated
                                        ? "Loaded valid \(deal.gpu) sample (capped at 16 lines). Select Verify Hardware to test."
                                        : "Loaded valid \(deal.gpu) probe. Select Verify Hardware to confirm.",
                                    tone: .off
                                )
                            }.buttonStyle(.cloakPush).controlSize(.small)
                            Button("Try Spoofed GPU") {
                                probe.wrappedValue = "NVIDIA L40S, 48 GiB, ECC Off"
                                store.dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(
                                    text: "Loaded spoofed GPU probe (L40S 48 GiB). Select Verify Hardware to trigger mismatch + reclaim.",
                                    tone: .attention
                                )
                            }.buttonStyle(.cloakPush).controlSize(.small)
                        }
                    }.padding(.top, 4)
                }.font(.callout)
            }
            if let report = deal.hardwareReport {
                HardwareTruthScorecard(
                    report: report, receipt: deal.receipt,
                    onCopyProof: { onCopyText($0, "Verification proof copied") },
                    onCopyReceiptHash: { onCopyText($0, "Receipt hash copied") }
                )
            }
        }.padding(.vertical, 4)
    }
}

struct ArkhaiAgentsFabricSection: View {
    let store: ArkhaiStore
    let doorPort: UInt16
    let now: Date
    let proposals: [AgentDealProposalDTO]
    let actionGraph: ArkhaiActionGraphDTO?
    let bountyMarginOverride: BountyMarginReportDTO?
    @Binding var bountyPayoutUSD: String
    @Binding var bountyComputeUSD: String
    let onNotice: (String, Tone) -> Void
    let onNavigateSphere: ((CloakSphere) -> Void)?
    let onOpenWorkTab: ((LocalWorkTab) -> Void)?
    var door: Door? = nil
    @State private var proposalsQuery = ""
    @State private var expandedProposals: Set<String> = []
    @State private var showMcpDetails = false
    @State private var agentPromptCopiedAt: Date?
    @Environment(\.layoutDirection) private var layoutDirection

    private static let mcpTools = [
        "cloak_arkhai_fetch_live_listings", "cloak_arkhai_compare_quotes", "cloak_arkhai_route_intent",
        "cloak_arkhai_propose_deal", "cloak_arkhai_verify_hardware", "cloak_arkhai_deal_status",
    ]

    var body: some View {
        let pending = proposals.filter { $0.status == "pendingOwnerApproval" }
        let filteredPending = pending.filter { prop in
            ArkhaiDraft.matchesSearch(
                proposalsQuery,
                fields: [prop.callerLabel, prop.reference, prop.gpu, prop.rationale]
            )
        }
        let activeMargin = bountyMarginOverride ?? store.bountyMargin
        Section("Coding Agents") {
            arkhaiVerbatimNote("Claude Code, Codex, OpenCode, and Hermes can compare offers and draft escrow proposals. Every spend pauses for Touch ID.", font: .callout)
            TMFlowLayout(spacing: 8) {
                Button {
                    Clipboard.copy("Use Cloak MCP tools cloak_arkhai_fetch_live_listings, cloak_arkhai_route_intent, and cloak_arkhai_compare_quotes to check whether my workload fits locally or needs an Arkhai H200 burst, then call cloak_arkhai_propose_deal so I can approve with Touch ID.")
                    agentPromptCopiedAt = .now
                    onNotice("Agent prompt copied.", .ready)
                } label: {
                    Label(agentPromptCopiedAt == nil ? "Copy Agent Prompt" : "Prompt Copied", systemImage: agentPromptCopiedAt == nil ? "doc.on.doc" : "checkmark")
                }
                .buttonStyle(.cloakProminent).controlSize(.small)
                .task(id: agentPromptCopiedAt) {
                    guard agentPromptCopiedAt != nil, (try? await Task.sleep(for: .seconds(1.5))) != nil else { return }
                    agentPromptCopiedAt = nil
                }
                if let onNavigateSphere {
                    Button("Connected Apps") { onNavigateSphere(.connectedApps) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            if let door {
                let summary = DoorAttributionSummary.summarize(door.requests)
                let (tokenSum, tokenOverflow) = summary.totalPromptTokens.addingReportingOverflow(summary.totalCompletionTokens)
                let totalTokens = tokenOverflow ? Int.max : tokenSum
                let spendUSD = Double(summary.totalChargedMicroUSD) / 1_000_000.0
                TMFlowLayout(spacing: 6) {
                    CalmStatusLabel(
                        summary.requestCount > 0 ? ArkhaiDraft.plural(summary.requestCount, singular: "Incognito request") : "Cloak Incognito · Idle",
                        summary.requestCount > 0 ? .working : .off,
                        symbol: "eye.slash"
                    )
                    if summary.teeVerifiedCount > 0 {
                        CalmStatusLabel("\(ArkhaiDraft.grouped(summary.teeVerifiedCount)) TEE verified", .ready, symbol: "checkmark.shield")
                    }
                    if totalTokens > 0 { CalmStatusLabel("\(ArkhaiDraft.grouped(totalTokens)) tokens", .off) }
                    if summary.totalChargedMicroUSD > 0 { CalmStatusLabel(String(format: "$%.4f", spendUSD), .off) }
                }
            }
            DisclosureGroup("MCP Endpoint & Tools (6)", isExpanded: $showMcpDetails) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: "http://127.0.0.1:\(doorPort)/v1/context/mcp")
                        .font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight).textSelection(.enabled)
                    TMFlowLayout(spacing: 6) {
                        ForEach(Self.mcpTools, id: \.self) { tool in
                            Text(verbatim: tool).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                                .padding(.horizontal, 6).padding(.vertical, 2).background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
                                .environment(\.layoutDirection, .leftToRight).help(tool)
                        }
                    }
                    if let blocked = actionGraph?.blockedAgentTools, !blocked.isEmpty {
                        ForEach(blocked) { item in
                            arkhaiVerbatimNote("Blocked · \(item.code): \(item.humanAction)", font: .caption, color: .orange)
                        }
                    }
                }.padding(.top, 4)
            }.font(.callout)
        }
        Section {
            if pending.isEmpty {
                arkhaiVerbatimNote("No pending proposals from connected agents.", font: .callout)
            } else {
                let arrow = layoutDirection == .rightToLeft ? "←" : "→"
                YukonInlineFilterBar(
                    prompt: "Filter proposals by agent, reference, or GPU",
                    query: $proposalsQuery,
                    shownCount: filteredPending.count,
                    totalCount: pending.count
                )
                if filteredPending.isEmpty {
                    arkhaiVerbatimNote("No proposals match your filter.", font: .callout)
                } else {
                    YukonBoundedList(count: filteredPending.count, threshold: 5, height: 320, spacing: 8) {
                        ForEach(filteredPending) { prop in
                            let caller = ArkhaiDraft.cleanDisplay(prop.callerLabel) ?? "Connected Agent"
                            let ref = ArkhaiDraft.cleanDisplay(prop.reference)
                            let propTitle = ref.map { "\u{2068}\(caller)\u{2069} \(arrow) \u{2068}\($0)\u{2069}" }
                                ?? "\u{2068}\(caller)\u{2069}"
                            let rationale = ArkhaiDraft.cleanDisplay(prop.rationale)
                            let isExpanded = expandedProposals.contains(prop.proposalId)
                            let propExpired = ArkhaiDraft.isDeadlineExpired(prop.reclaimDeadlineUtc, at: now)
                            let propMeta = [
                                "\(ArkhaiDraft.grouped(Int(prop.gpuCount))) × \(prop.gpu)",
                                "\(ArkhaiDraft.grouped(Int(prop.hours))) h",
                                rationale,
                            ].compactMap { $0 }.joined(separator: " · ")
                            VStack(alignment: .leading, spacing: 6) {
                                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                                    TMFlowLayout(spacing: 6) {
                                        Text(verbatim: propTitle)
                                            .font(.callout.weight(.semibold))
                                            .monospacedDigit()
                                            .textSelection(.enabled)
                                            .lineLimit(isExpanded ? nil : 4)
                                            .fixedSize(horizontal: false, vertical: true)
                                        if prop.isRemote { CalmStatusLabel("Remote", .working) }
                                        if prop.approvalBindingSha256 != nil {
                                            CalmStatusLabel("V3 Bound", .ready, symbol: "checkmark.seal")
                                        }
                                        if propExpired {
                                            CalmStatusLabel("Expired", .attention, symbol: "clock.badge.xmark")
                                        }
                                    }
                                } trailing: {
                                    Text(verbatim: ArkhaiDraft.usd(Int(clamping: prop.totalCents)))
                                        .font(.callout.weight(.semibold)).monospacedDigit().fixedSize()
                                }
                                Text(verbatim: propMeta)
                                    .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                                    .lineLimit(isExpanded ? nil : 4)
                                    .fixedSize(horizontal: false, vertical: true)
                                if (rationale?.count ?? 0) > 160 || (ref?.count ?? 0) > 160 {
                                    Button(isExpanded ? "Show less" : "Show more") {
                                        if isExpanded { expandedProposals.remove(prop.proposalId) }
                                        else { expandedProposals.insert(prop.proposalId) }
                                    }
                                    .buttonStyle(.link).font(.caption2)
                                }
                                TMFlowLayout(spacing: 8) {
                                    if !propExpired {
                                        Button("Review & Stage") {
                                            Task { await store.resolveProposal(proposalId: prop.proposalId, approve: true) }
                                        }
                                        .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                                    }
                                    Button(propExpired ? "Dismiss Expired" : "Decline", role: .destructive) {
                                        Task { await store.resolveProposal(proposalId: prop.proposalId, approve: false) }
                                    }
                                    .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                                }
                            }.padding(.vertical, 3)
                        }
                    }
                }
            }
        } header: {
            Text(verbatim: pending.isEmpty ? "Pending Proposals" : "Pending Proposals (\(ArkhaiDraft.grouped(pending.count)))").monospacedDigit()
        }
        Section("Bounty Margin") {
            arkhaiVerbatimNote("Keep compute costs under 60% of a bounty payout.", font: .callout)
            ArkhaiBorderedField(title: "Bounty payout (USD)", placeholder: "500.00", text: $bountyPayoutUSD)
            ArkhaiBorderedField(title: "Compute cap (USD)", placeholder: "120.00", text: $bountyComputeUSD)
            Button {
                guard let payout = ArkhaiDraft.cents(bountyPayoutUSD),
                      let cost = ArkhaiDraft.cents(bountyComputeUSD, allowZero: true)
                else {
                    store.marginFeedback = ArkhaiInlineFeedback(text: "Enter valid USD amounts (for example, 500.00 and 120.00).", tone: .attention)
                    return
                }
                Task { await store.evaluateBountyMargin(payoutCents: payout, costCents: cost) }
            } label: {
                ArkhaiBusyLabel(title: "Check Margin", busyTitle: "Checking…", isBusy: store.isCheckingMargin)
            }.buttonStyle(.cloakPush).controlSize(.small).disabled(store.isCheckingMargin)
            if let feedback = store.marginFeedback {
                ArkhaiFeedbackLine(feedback: feedback)
            } else if let m = activeMargin {
                arkhaiVerbatimBanner(m.rationale, color: m.withinSafeMargin ? .green : .orange, symbol: m.withinSafeMargin ? "checkmark.shield.fill" : "exclamationmark.triangle.fill")
            }
            if onNavigateSphere != nil || onOpenWorkTab != nil {
                TMFlowLayout(spacing: 8) {
                    if let onNavigateSphere {
                        Button("Local AI") { onNavigateSphere(.local) }.buttonStyle(.cloakPush).controlSize(.small)
                        Button("Private Cloud") { onNavigateSphere(.cloudAndCredits) }.buttonStyle(.cloakPush).controlSize(.small)
                        Button("Private Funds") { onNavigateSphere(.privateFunds) }.buttonStyle(.cloakPush).controlSize(.small)
                        Button("Regents") { onNavigateSphere(.regents) }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                    if let onOpenWorkTab { Button("Taskmarket") { onOpenWorkTab(.taskmarket) }.buttonStyle(.cloakPush).controlSize(.small) }
                }
            }
        }
    }
}
