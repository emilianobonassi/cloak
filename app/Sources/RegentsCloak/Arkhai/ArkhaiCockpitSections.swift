import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

struct ArkhaiSmartExtractSection: View {
    @Binding var rawPaste: String
    let extraction: QuoteExtractionResultDTO?
    let isBusy: Bool
    let onApplyPreset: (ArkhaiDraft.GPU?, Int?) -> Void
    let onExtractAndScrub: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            TMFlowLayout(spacing: 6) {
                ForEach(ArkhaiDraft.GPU.allCases, id: \.self) { gpu in
                    Button(gpu.rawValue) { onApplyPreset(gpu, nil) }.buttonStyle(.cloakPush).controlSize(.small)
                }
                ForEach([1, 4, 24, 168], id: \.self) { hrs in
                    Button(hrs == 168 ? "7d" : "\(hrs)h") { onApplyPreset(nil, hrs) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            arkhaiVerbatimNote("Paste messy Slack, Telegram, Discord, or JSON quotes — Cloak extracts & disclosure-scrubs them locally.")
            let rawBytes = rawPaste.utf8.count
            TextEditor(text: $rawPaste)
                .arkhaiCodeEditorBox(font: .callout.monospaced(), minHeight: 58, maxHeight: 104, label: "Raw unstructured quotes to extract and scrub")
            Text(verbatim: "\(ArkhaiDraft.grouped(rawBytes)) / \(ArkhaiDraft.grouped(16_384)) B")
                .font(.caption).foregroundStyle(rawBytes > 16_384 ? .red : (rawBytes >= 14_745 ? .orange : .secondary)).monospacedDigit()
            TMFlowLayout(spacing: 8) {
                Button(action: onExtractAndScrub) { Label("Extract & Scrub Locally", systemImage: "wand.and.stars") }
                    .buttonStyle(.cloakProminent).controlSize(.small)
                    .disabled(isBusy || rawPaste.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("Sample Slack Quotes") {
                    rawPaste = "rack-west: 1x H200 for 4h at $3.15/hr plus $1.50 fee, dedicated non-preemptible, valid 3h\ncluster-eu: 1x H200 4h $2.95/hr $4.00 fees auto-renew warning, expires in 2h"
                }.buttonStyle(.cloakPush).controlSize(.small)
            }
            if let ex = extraction {
                let capped: ([String]) -> String = { items in
                    let shown = items.prefix(8).joined(separator: "; ")
                    return items.count > 8 ? "\(shown) (+ \(ArkhaiDraft.grouped(items.count - 8)) more)" : shown
                }
                if ex.injectionFlagged {
                    arkhaiVerbatimBanner("Prompt injection blocked: \(capped(ex.injectionReasons))", color: .red, symbol: "xmark.octagon.fill")
                } else if ex.disclosureBlocked {
                    arkhaiVerbatimBanner("Disclosure Firewall blocked sensitive data: \(capped(ex.disclosureFindings))", color: .red, symbol: "hand.raised.fill")
                }
            }
        }
    }
}

struct ArkhaiAlkahestDealsSection: View {
    let store: ArkhaiStore
    let deals: [AlkahestDealDTO]
    let ephemeralSpecOverride: EphemeralNodeSpecDTO?
    let fundingPlanOverride: ShieldedFundingPlanDTO?
    @Binding var probeTextByDeal: [String: String]
    let onCopyText: (String, String) -> Void
    let onNotice: (String, Tone) -> Void
    @State private var dealsLimit = 20
    @State private var expandedDeals: Set<String> = []
    @State private var expandedProbes: Set<String> = []

    var body: some View {
        let visibleDeals = Array(deals.prefix(dealsLimit))
        let activeSpec = ephemeralSpecOverride ?? store.ephemeralNodeSpec
        let activePlan = fundingPlanOverride ?? store.shieldedFundingPlan
        Section("Alkahest Escrow Deals & Hardware Truth Verifier") {
            InlineNoticeBanner(
                "Local simulation · Alkahest contract not yet pinned — zero on-chain funds moved. Crash-recovery journal saved 0o600 locally.",
                tone: .off, symbol: "internaldrive"
            )
            if deals.isEmpty {
                arkhaiVerbatimNote("No staged Alkahest deals yet. Compare a quote in Market and click “Stage Alkahest Deal” to run the 5-track lifecycle.", font: .callout)
            } else {
                ForEach(visibleDeals) { dealCard($0) }
                arkhaiPagedRow(shown: visibleDeals.count, total: deals.count, limit: $dealsLimit, singular: "deal")
            }
            if let spec = activeSpec {
                let engineTag = ArkhaiDraft.cleanDisplay(spec.engine).map { " (\($0.uppercased()))" } ?? ""
                let specDealSuffix = (ephemeralSpecOverride == nil ? ArkhaiDraft.cleanDisplay(store.ephemeralSpecDealId) : nil).map { " · \($0)" } ?? ""
                let transportLine = [ArkhaiDraft.cleanDisplay(spec.transport), ArkhaiDraft.cleanDisplay(spec.leaseExpiresUtc).map { "Auto-teardown \($0)" }].compactMap { $0 }.joined(separator: " · ")
                VStack(alignment: .leading, spacing: 5) {
                    TMFlowLayout(spacing: 6) {
                        arkhaiVerbatimNote("Ephemeral Private Cloud Node\(engineTag)\(specDealSuffix)", font: .callout.weight(.semibold), color: .primary)
                        StatusPill(spec.allowed ? "Lease-Bounded" : "Blocked by Posture", spec.allowed ? .ready : .blocked)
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
                }.padding(.vertical, 3)
            }
            if let plan = activePlan {
                let planDealSuffix = (fundingPlanOverride == nil ? ArkhaiDraft.cleanDisplay(store.fundingPlanDealId) : nil).map { " · \($0)" } ?? ""
                let planMeta = [ArkhaiDraft.cleanDisplay(plan.privacyRail), ArkhaiDraft.cleanDisplay(plan.ephemeralBuyerNote)].compactMap { $0 }.joined(separator: " · ")
                VStack(alignment: .leading, spacing: 5) {
                    TMFlowLayout(spacing: 6) {
                        arkhaiVerbatimNote("Shielded Escrow Funding Plan\(planDealSuffix)", font: .callout.weight(.semibold), color: .primary)
                        StatusPill("Zero Dust ($0.00)", .ready, symbol: "lock.shield")
                    }
                    if !planMeta.isEmpty { arkhaiVerbatimNote(planMeta) }
                    CopyableAddressRow("Exact U256", value: plan.exactU256Hex) { onCopyText(plan.exactU256Hex, "Exact U256 copied") }
                }.padding(.vertical, 3)
            }
        }
    }

    private func dealCard(_ deal: AlkahestDealDTO) -> some View {
        let probe = Binding<String>(get: { probeTextByDeal[deal.dealId] ?? "" }, set: { probeTextByDeal[deal.dealId] = $0 })
        let probeOpen = Binding<Bool>(get: { expandedProbes.contains(deal.dealId) }, set: { if $0 { expandedProbes.insert(deal.dealId) } else { expandedProbes.remove(deal.dealId) } })
        let isExpanded = expandedDeals.contains(deal.dealId)
        let ref = ArkhaiDraft.cleanDisplay(deal.reference)
        let heading = [ArkhaiDraft.cleanDisplay(deal.dealId), ref.map { "\u{2068}\($0)\u{2069}" }].compactMap { $0 }.joined(separator: " · ")
        let metaParts = [
            "\(ArkhaiDraft.grouped(Int(deal.gpuCount))) × \(deal.gpu)",
            "\(ArkhaiDraft.grouped(Int(deal.hours))) h",
            ArkhaiDraft.cleanDisplay(deal.reclaimDeadlineUtc).map { "Reclaim deadline \($0)" },
        ].compactMap { $0 }
        return VStack(alignment: .leading, spacing: 7) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: heading.isEmpty ? "Deal" : heading)
                    .font(.callout.weight(.semibold)).monospacedDigit().textSelection(.enabled)
                    .lineLimit(isExpanded ? nil : 4).fixedSize(horizontal: false, vertical: true)
                StatusPill(ArkhaiDraft.usd(Int(clamping: deal.totalCents)), .off, symbol: "dollarsign.circle", truncatable: false)
                if let src = ArkhaiDraft.cleanDisplay(deal.proposalSource) {
                    let badgeSrc = src.count > 32 ? "\(src.prefix(31))…" : src
                    Text(verbatim: "Agent · \u{2068}\(badgeSrc)\u{2069}")
                        .font(.caption.weight(.medium)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                        .padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Color.accentColor.opacity(0.12), in: Capsule()).help("Proposed by \(src)")
                }
            }
            if (ref?.count ?? 0) > 160 {
                Button(isExpanded ? "Show less" : "Show full reference") { if isExpanded { expandedDeals.remove(deal.dealId) } else { expandedDeals.insert(deal.dealId) } }
                    .buttonStyle(.link).font(.caption2)
            }
            arkhaiVerbatimNote(metaParts.joined(separator: " · "))
            AlkahestLifecycleRail(stage: deal.stage)
            TMFlowLayout(spacing: 8) {
                if deal.stage == "demand" {
                    Button("Review & Sign (Touch ID)") { store.signingDeal = deal }.buttonStyle(.cloakProminent).controlSize(.small)
                }
                if deal.stage == "fulfilled" {
                    Button("Settle Simulated Escrow") { Task { await store.settleOrReclaim(dealId: deal.dealId, action: "settle") } }
                        .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                }
                if deal.stage == "reclaimable" || deal.stage == "disputed" {
                    Button("Reclaim 100% Escrow") { Task { await store.settleOrReclaim(dealId: deal.dealId, action: "reclaim") } }
                        .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                }
                Button("Ephemeral vLLM Spec") { Task { await store.loadEphemeralNodeSpec(dealId: deal.dealId) } }.buttonStyle(.cloakPush).controlSize(.small)
                Button("Shielded Funding Plan") { Task { await store.loadShieldedFundingPlan(dealId: deal.dealId) } }.buttonStyle(.cloakPush).controlSize(.small)
            }
            if ["escrowLocked", "arbiterCheck", "disputed"].contains(deal.stage) {
                DisclosureGroup("Hardware probe (nvidia-smi CSV)", isExpanded: probeOpen) {
                    VStack(alignment: .leading, spacing: 6) {
                        TextEditor(text: probe)
                            .arkhaiCodeEditorBox(font: .caption.monospaced(), minHeight: 52, maxHeight: 104, label: "Hardware probe nvidia-smi CSV for \(deal.dealId)")
                        TMFlowLayout(spacing: 8) {
                            Button("Verify Hardware") { Task { await store.verifyHardware(dealId: deal.dealId, rawText: probe.wrappedValue) } }
                                .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy || probe.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                            Button("Copy nvidia-smi Probe") {
                                onCopyText(
                                    ArkhaiDraft.guardedHardwareProbeCommand(reference: deal.reference, dealId: deal.dealId),
                                    "nvidia-smi probe command copied"
                                )
                            }.buttonStyle(.cloakPush).controlSize(.small)
                            Button("Sample Matching Probe") {
                                let sample = ArkhaiDraft.sampleHardwareProbe(gpu: deal.gpu, count: Int(deal.gpuCount))
                                probe.wrappedValue = sample.text
                                if sample.truncated {
                                    onNotice("Sample capped at 16 lines to keep editing responsive; paste full nvidia-smi output for larger clusters.", .off)
                                }
                            }.buttonStyle(.cloakPush).controlSize(.small)
                            Button("Sample Spoofed GPU") { probe.wrappedValue = "NVIDIA L40S, 48 GiB, ECC Off" }.buttonStyle(.cloakPush).controlSize(.small)
                        }
                    }.padding(.top, 4)
                }.font(.caption)
            }
            if let report = deal.hardwareReport {
                HardwareTruthScorecard(
                    report: report, receipt: deal.receipt,
                    onCopyProof: { onCopyText($0, "Redacted Keyfleet proof copied") },
                    onCopyReceiptHash: { onCopyText($0, "JCS receipt SHA-256 copied") }
                )
            }
        }.padding(.vertical, 3)
    }
}

struct ArkhaiAgentsFabricSection: View {
    let store: ArkhaiStore
    let doorPort: UInt16
    let proposals: [AgentDealProposalDTO]
    let bountyMarginOverride: BountyMarginReportDTO?
    @Binding var bountyPayoutUSD: String
    @Binding var bountyComputeUSD: String
    let onNotice: (String, Tone) -> Void
    let onNavigateSphere: ((CloakSphere) -> Void)?
    let onOpenWorkTab: ((LocalWorkTab) -> Void)?
    var door: Door? = nil
    @State private var proposalsLimit = 20
    @State private var expandedProposals: Set<String> = []
    @Environment(\.layoutDirection) private var layoutDirection

    private static let mcpTools = [
        "cloak_arkhai_compare_quotes", "cloak_arkhai_route_intent", "cloak_arkhai_propose_deal",
        "cloak_arkhai_verify_hardware", "cloak_arkhai_deal_status",
    ]

    var body: some View {
        let pending = proposals.filter { $0.status == "pendingOwnerApproval" }
        let visiblePending = Array(pending.prefix(proposalsLimit))
        let activeMargin = bountyMarginOverride ?? store.bountyMargin
        Section("Coding Agent MCP Control Plane (5 Tools)") {
            TMFlowLayout(spacing: 6) {
                StatusPill("PermissionCenter Gated", .ready, symbol: "checkmark.shield")
                StatusPill("Zero Autonomous Spend", .ready, symbol: "touchid")
                StatusPill("Zero Wallet Balance Access", .off, symbol: "eye.slash")
            }
            arkhaiVerbatimNote("Claude Code, Codex, OpenCode, and Hermes drive Arkhai via Cloak Context MCP. Proposals always pause for Touch ID.")
            Text(verbatim: "http://127.0.0.1:\(doorPort)/v1/context/mcp")
                .font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                .environment(\.layoutDirection, .leftToRight).textSelection(.enabled).help("http://127.0.0.1:\(doorPort)/v1/context/mcp")
            TMFlowLayout(spacing: 6) {
                ForEach(Self.mcpTools, id: \.self) { tool in
                    Text(verbatim: tool).font(.caption2.monospaced()).lineLimit(1).truncationMode(.middle)
                        .padding(.horizontal, 7).padding(.vertical, 3).background(Color.primary.opacity(0.06), in: Capsule())
                        .environment(\.layoutDirection, .leftToRight).help(tool)
                }
            }
            TMFlowLayout(spacing: 8) {
                Button("Copy Claude Code / Codex Prompt") {
                    Clipboard.copy("Use Cloak MCP tools cloak_arkhai_route_intent and cloak_arkhai_compare_quotes to check whether my workload fits locally or needs an Arkhai H200 burst, then call cloak_arkhai_propose_deal (never spend autonomously) so I can approve with Touch ID.")
                    onNotice("Coding-agent MCP prompt copied.", .ready)
                }.buttonStyle(.cloakProminent).controlSize(.small)
                if let onNavigateSphere {
                    Button("Manage Connected Apps") { onNavigateSphere(.connectedApps) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            if let door {
                let summary = DoorAttributionSummary.summarize(door.requests)
                let (tokenSum, tokenOverflow) = summary.totalPromptTokens.addingReportingOverflow(summary.totalCompletionTokens)
                let totalTokens = tokenOverflow ? Int.max : tokenSum
                let spendUSD = Double(summary.totalChargedMicroUSD) / 1_000_000.0
                VStack(alignment: .leading, spacing: 4) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill(
                            summary.requestCount > 0
                                ? ArkhaiDraft.plural(summary.requestCount, singular: "Incognito request")
                                : "Incognito · Idle",
                            summary.requestCount > 0 ? .working : .off,
                            symbol: "eye.slash"
                        )
                        if summary.teeVerifiedCount > 0 {
                            StatusPill("\(ArkhaiDraft.grouped(summary.teeVerifiedCount)) TEE verified", .ready, symbol: "checkmark.shield")
                        }
                        if totalTokens > 0 {
                            StatusPill("\(ArkhaiDraft.grouped(totalTokens)) tok", .off)
                        }
                        if summary.totalChargedMicroUSD > 0 {
                            StatusPill(String(format: "$%.4f", spendUSD), .off)
                        }
                    }
                    arkhaiVerbatimNote("Live Cloak Incognito session · \(summary.modelSummary)")
                }
                .padding(.top, 2)
            }
        }
        Section {
            if pending.isEmpty {
                arkhaiVerbatimNote("No pending agent proposals. Calls to cloak_arkhai_propose_deal queue here with JCS digests for Touch ID review.")
            } else {
                let arrow = layoutDirection == .rightToLeft ? "←" : "→"
                ForEach(visiblePending) { prop in
                    let caller = ArkhaiDraft.cleanDisplay(prop.callerLabel) ?? "Connected Agent"
                    let ref = ArkhaiDraft.cleanDisplay(prop.reference)
                    let propTitle = ref.map { "\u{2068}\(caller)\u{2069} \(arrow) \u{2068}\($0)\u{2069}" } ?? "\u{2068}\(caller)\u{2069}"
                    let rationale = ArkhaiDraft.cleanDisplay(prop.rationale)
                    let isExpanded = expandedProposals.contains(prop.proposalId)
                    let propMeta = ["\(ArkhaiDraft.grouped(Int(prop.gpuCount))) × \(prop.gpu)", "\(ArkhaiDraft.grouped(Int(prop.hours))) h", rationale].compactMap { $0 }.joined(separator: " · ")
                    VStack(alignment: .leading, spacing: 5) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: propTitle).font(.callout.weight(.semibold)).monospacedDigit().textSelection(.enabled)
                                .lineLimit(isExpanded ? nil : 4).fixedSize(horizontal: false, vertical: true)
                            StatusPill(ArkhaiDraft.usd(Int(clamping: prop.totalCents)), .attention, truncatable: false)
                            if prop.isRemote { StatusPill("Remote Lease", .working) }
                        }
                        Text(verbatim: propMeta).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                            .lineLimit(isExpanded ? nil : 4).fixedSize(horizontal: false, vertical: true)
                        if (rationale?.count ?? 0) > 160 || (ref?.count ?? 0) > 160 {
                            Button(isExpanded ? "Show less" : "Show more") { if isExpanded { expandedProposals.remove(prop.proposalId) } else { expandedProposals.insert(prop.proposalId) } }
                                .buttonStyle(.link).font(.caption2)
                        }
                        TMFlowLayout(spacing: 8) {
                            Button("Stage for Touch ID") { Task { await store.resolveProposal(proposalId: prop.proposalId, approve: true) } }
                                .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                            Button("Reject", role: .destructive) { Task { await store.resolveProposal(proposalId: prop.proposalId, approve: false) } }
                                .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                        }
                    }.padding(.vertical, 2)
                }
                arkhaiPagedRow(shown: visiblePending.count, total: pending.count, limit: $proposalsLimit, singular: "proposal")
            }
        } header: {
            Text(verbatim: "Pending Agent Proposals (\(ArkhaiDraft.grouped(pending.count)))").monospacedDigit()
        }
        Section("Cross-Cloak Sovereign Compute Fabric") {
            arkhaiVerbatimNote("Bounty-Coupled Compute Margin Guardrail (60% max compute share)", font: .callout.weight(.medium), color: .primary)
            TextField("Bounty payout (USD)", text: $bountyPayoutUSD, prompt: Text(verbatim: "e.g. 500.00")).monospacedDigit()
            TextField("Compute cap (USD)", text: $bountyComputeUSD, prompt: Text(verbatim: "e.g. 120.00")).monospacedDigit()
            Button("Check Bounty Margin") {
                guard let payout = ArkhaiDraft.cents(bountyPayoutUSD),
                      let cost = ArkhaiDraft.cents(bountyComputeUSD, allowZero: true)
                else {
                    onNotice("Enter valid USD amounts (0.01–99,999,999.99 payout; 0–99,999,999.99 compute).", .attention)
                    return
                }
                Task { await store.evaluateBountyMargin(payoutCents: payout, costCents: cost) }
            }.buttonStyle(.cloakPush).controlSize(.small)
            if let m = activeMargin {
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

@MainActor @ViewBuilder
private func arkhaiPagedRow(shown: Int, total: Int, limit: Binding<Int>, singular: String) -> some View {
    if total > 20 {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
            arkhaiVerbatimNote("Showing \(ArkhaiDraft.grouped(shown)) of \(ArkhaiDraft.plural(total, singular: singular))")
        } trailing: {
            TMFlowLayout(spacing: 8) {
                PagedListFooter(total: total, visible: limit, step: 20, style: .push)
                if limit.wrappedValue > 20 { Button("Show fewer") { limit.wrappedValue = 20 }.buttonStyle(.cloakPush).controlSize(.small) }
            }
        }
    }
}
