import AppKit
import CloakChat
import CloakDoor
import SwiftUI

/// Editable-scope byte budget gauge, delta summary, and offline Privacy Shield leak pre-flight.
struct YukonScopePreflightCard: View {
    let current: YukonCandidate
    let previous: YukonCandidate?
    let maxBytes: UInt64?
    @State private var findingLimit = 25

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            StatusPill(
                current.isManifestVerified ? "Pinned manifest verified" : "Unpinned local pre-flight · revision unverified",
                current.isManifestVerified ? .ready : .attention
            )
            if let limit = maxBytes, limit > 0 {
                let ratio = min(Double(current.totalBytes) / Double(limit), 1.0)
                let over = UInt64(current.totalBytes) > limit
                AdaptiveSplitRow { Text("Upload byte budget").font(.caption.weight(.medium)) } trailing: {
                    Text(verbatim: "\(current.totalBytes.formatted()) / \(limit.formatted()) bytes")
                        .font(.caption.monospacedDigit()).foregroundStyle(over ? .red : .secondary)
                }
                ProgressView(value: ratio)
                    .tint(over ? .red : (ratio > 0.8 ? .orange : .accentColor))
                    .accessibilityLabel("Upload byte budget").accessibilityValue("\(Int(ratio * 100)) percent used")
            }
            if let previous {
                let d = YukonCandidate.diffSummary(current: current, previous: previous)
                Text(verbatim: "Delta vs prior inspection · +\(d.added.formatted()) added · ~\(d.changed.formatted()) changed · -\(d.removed.formatted()) removed · \(d.byteDelta >= 0 ? "+" : "")\(d.byteDelta.formatted()) bytes")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let findings = current.preflightFindings {
                if findings.isEmpty {
                    Label("Privacy Shield pre-flight: 0 secrets detected in editable text files.", systemImage: "checkmark.shield")
                        .font(.caption).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true)
                } else {
                    DisclosureGroup {
                        ForEach(findings.prefix(findingLimit)) { hit in
                            Text(verbatim: "\(hit.path):\(hit.line) · \(hit.kind)").font(.caption.monospaced()).foregroundStyle(.orange)
                                .fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
                        }
                        PagedListFooter(total: findings.count, visible: $findingLimit, step: 25, noun: "findings")
                    } label: {
                        Label { Text(verbatim: "Privacy Shield flagged \(findings.count.formatted()) potential secret\(findings.count == 1 ? "" : "s") before submission").font(.caption.weight(.medium)).monospacedDigit().fixedSize(horizontal: false, vertical: true) } icon: { Image(systemName: "exclamationmark.shield") }.foregroundStyle(.orange)
                    }
                }
            } else {
                Text("Privacy Shield pre-flight not recorded for this inventory. Re-inspect to scan.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// First-class Hypothesis & Dead-End Ledger with inline 5-trial entry and scrubbed Discussion export.
struct YukonExperimentLedgerSection: View {
    @Bindable var store: YukonStore
    let track: YukonTrack
    let attribution: YukonObservedAttribution
    let settings: AppSettings
    let chatAvailable: Bool
    let openDraft: (String) -> Void
    private enum LedgerFilter: String, CaseIterable {
        case all = "All", active = "Active", deadEnd = "Dead ends", wins = "Wins"
    }

    @State private var lens: YukonLens = .profiler
    @State private var filter: LedgerFilter = .all
    @State private var hypothesis = ""
    @State private var targetFile = ""
    @State private var baselineText = ""
    @State private var trialInputs: [UUID: String] = [:]
    @State private var experimentLimit = 20

    private var filteredList: [YukonExperiment] {
        store.trackState.experiments.filter { exp in
            switch filter {
            case .all: true
            case .active: exp.status == .planned || exp.status == .running
            case .deadEnd: exp.status == .deadEnd
            case .wins: exp.status == .win || exp.status == .promoted
            }
        }
    }

    var body: some View {
        let unit = track.labinius ? " ms" : ""
        Section("Research ledger & local trials") {
            YukonTrialStripView(
                trialsMs: store.bestLocalExperiment?.trialsMs ?? [],
                officialBest: track.bestScoreValue,
                higherWins: track.higherIsBetter == true,
                unitSuffix: unit
            )
            AdaptiveSplitRow {
                AdaptiveSegmentedPicker(title: "Show", selection: $filter) { ForEach(LedgerFilter.allCases, id: \.self) { Text($0.rawValue).tag($0) } }
            } trailing: {
                Button("Copy Track Brief") {
                    Task { @MainActor in await copyOrDraftYukonExport(store: store, kind: .trackBrief, track: track, attribution: attribution, settings: settings) }
                }.controlSize(.small).fixedSize()
            }.onChange(of: filter) { _, _ in experimentLimit = 20 }
            Picker("Lens", selection: $lens) { ForEach(YukonLens.allCases) { Text($0.title).tag($0) } }
            VStack(alignment: .trailing, spacing: 2) {
                TextField("Hypothesis", text: clamped($hypothesis, 240), prompt: Text("One falsifiable mechanism or optimization")).textFieldStyle(.roundedBorder)
                Text(verbatim: "\(hypothesis.count.formatted()) / 240").font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
            AdaptiveSplitRow(minSpacer: nil) {
                VStack(alignment: .trailing, spacing: 2) {
                    TextField("Target path", text: clamped($targetFile, 160), prompt: Text(verbatim: track.editablePaths?.first ?? "solution/"))
                        .textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
                    if !targetFile.isEmpty { Text(verbatim: "\(targetFile.count.formatted()) / 160").font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
                }
            } trailing: {
                HStack(spacing: 8) {
                    TextField("Baseline (ms)", text: clamped($baselineText, 32), prompt: Text("Optional")).textFieldStyle(.roundedBorder).frame(minWidth: 80, maxWidth: 130)
                    Button("Add") {
                        store.addExperiment(lens: lens, hypothesis: hypothesis, targetFile: targetFile, baselineMs: Double(baselineText))
                        hypothesis = ""; targetFile = ""; baselineText = ""
                    }.disabled(hypothesis.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty).fixedSize()
                }
            }
            let list = filteredList
            if list.isEmpty {
                Text(store.trackState.experiments.isEmpty
                    ? "Log hypotheses, local 5-trial timings, and dead ends here so parallel runs don’t repeat failed ideas."
                    : "No experiments match this filter.")
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(list.prefix(experimentLimit)) { exp in
                    YukonExperimentRow(
                        exp: exp, unitSuffix: unit,
                        trialText: Binding(get: { trialInputs[exp.id] ?? "" }, set: { trialInputs[exp.id] = String($0.prefix(32)) }),
                        notesBinding: Binding(get: { exp.notes }, set: { store.updateExperimentNotes(String($0.prefix(600)), for: exp.id) }),
                        chatAvailable: chatAvailable,
                        onRecordTrial: { raw in
                            if let val = Double(raw), val.isFinite, val > 0 {
                                store.recordTrial(val, for: exp.id)
                                trialInputs[exp.id] = ""
                            }
                        },
                        onStatus: { store.updateExperimentStatus($0, for: exp.id, attribution: attribution) },
                        onExport: { toChat in
                            Task { @MainActor in
                                await copyOrDraftYukonExport(
                                    store: store, kind: .discussionDraft, track: track, experiment: exp,
                                    attribution: attribution, settings: settings, openDraft: toChat ? openDraft : nil
                                )
                            }
                        },
                        onDelete: { store.deleteExperiment(exp.id) }
                    )
                }
                PagedListFooter(total: list.count, visible: $experimentLimit, step: 20, noun: "experiments")
            }
        }
    }
}

private struct YukonExperimentRow: View {
    let exp: YukonExperiment
    let unitSuffix: String
    @Binding var trialText: String
    @Binding var notesBinding: String
    let chatAvailable: Bool
    let onRecordTrial: (String) -> Void
    let onStatus: (YukonExperiment.Status) -> Void
    let onExport: (Bool) -> Void
    let onDelete: () -> Void
    @State private var isHovered = false

    private var statusTone: Tone {
        switch exp.status {
        case .promoted, .win: .ready
        case .running: .working
        case .deadEnd: .attention
        case .planned: .off
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow {
                TMFlowLayout(spacing: 6) {
                    StatusPill(exp.status.rawValue, statusTone)
                    Text(verbatim: exp.lens.title).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                }
            } trailing: {
                Menu("Status") {
                    ForEach(YukonExperiment.Status.allCases, id: \.self) { st in Button(st.rawValue) { onStatus(st) } }
                    Divider()
                    Button("Delete", role: .destructive, action: onDelete)
                }.menuStyle(.borderlessButton).fixedSize()
            }
            Text(verbatim: exp.hypothesis).fixedSize(horizontal: false, vertical: true)
            if !exp.targetFile.isEmpty {
                Text(verbatim: exp.targetFile).font(.caption.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
            }
            if let med = exp.medianMs {
                let n = exp.validTrialsMs.count
                Text(verbatim: "Local p50 · \(med.formatted(.number.precision(.fractionLength(2))))\(unitSuffix) (\(n == 1 ? "1 trial" : "\(n.formatted()) trials") · unverified)")
                    .font(.caption.monospacedDigit()).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let model = exp.observedModel {
                Text(verbatim: "Observed · \(model) · \(exp.observedRoute ?? "Incognito") · \(ArcUSDC(microUnits: exp.observedSpendMicroUSD).formattedUSD)")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .trailing, spacing: 2) {
                TextField("Notes", text: $notesBinding, prompt: Text("Dead-end takeaway or profiler note (scrubbed on export)")).textFieldStyle(.roundedBorder).font(.caption)
                if !notesBinding.isEmpty { Text(verbatim: "\(notesBinding.count.formatted()) / 600").font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
            }
            AdaptiveSplitRow(trailingWrap: .flow) {
                HStack(spacing: 8) {
                    TextField("Trial (ms)", text: $trialText).textFieldStyle(.roundedBorder).frame(minWidth: 76, maxWidth: 110)
                    Button("+ Trial") { onRecordTrial(trialText) }.controlSize(.small).fixedSize().disabled(Double(trialText).map { !$0.isFinite || $0 <= 0 } ?? true)
                }
            } trailing: {
                Button("Copy Discussion") { onExport(false) }.controlSize(.small).fixedSize()
                Button("Draft in Chat") { onExport(true) }.controlSize(.small).fixedSize().disabled(!chatAvailable)
            }
        }
        .padding(10)
        .background(Color.primary.opacity(isHovered ? 0.05 : 0.025), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(isHovered ? 0.16 : 0.07), lineWidth: 1))
        .onHover { isHovered = $0 }
    }
}

/// Cross-Cloak fabric: Observed Incognito attribution, guardrails, Local AI / Private Cloud / Private Money / Regents cards, and Copy-Only Agent Command.
struct YukonCrossCloakStackSection: View {
    @Bindable var store: YukonStore
    @Bindable var settings: AppSettings
    let track: YukonTrack?
    let agentName: String
    let attribution: YukonObservedAttribution
    let door: Door

    private static let stealthRoutes: Set<Door.MacRoute> = [
        .phala, .near, .orbioIncognito, .chutes, .openGradientPrivate, .openGradientVerified, .venice, .surplus, .zkapi,
    ]

    private func planBinding<T>(_ keyPath: WritableKeyPath<YukonCampaignPlan, T>) -> Binding<T> {
        Binding(get: { store.cache.campaign[keyPath: keyPath] }, set: { val in store.updateCampaign { $0[keyPath: keyPath] = val } })
    }

    var body: some View {
        let campaign = store.cache.campaign
        let apps = door.apps.filter { $0.name.caseInsensitiveCompare(agentName) == .orderedSame }
        let singleApp = apps.count == 1 ? apps.first : nil
        let route = singleApp.map { door.effectiveRoute(for: $0) }
        let stealthReady = route.map { Self.stealthRoutes.contains($0) || $0 == .local } ?? false
        let privateFundsReady = ShieldedWallet.ifInitialized != nil || ZcashWallet.ifInitialized != nil
        let gatewayOpen = door.state == .open && !door.isPaused && !settings.doorPaused
        let dailyCap = settings.spendGuardEnabled ? ArcUSDC.parseUSD(settings.spendDailyLimitUSD) : nil

        Section("Cloak Incognito & observed attribution") {
            LabeledContent("Preferred agent", value: agentName)
            if attribution.hasTraffic {
                let usd = ArcUSDC(microUnits: attribution.chargedMicroUSD).formattedUSD
                yukonKV("Observed model (this session)", attribution.modelSummary)
                yukonKV("Observed route", attribution.routeSummary)
                LabeledContent("Session traffic", value: "\(attribution.requestCount.formatted()) req · \((attribution.promptTokens + attribution.completionTokens).formatted()) tok · \(usd)").monospacedDigit()
                if attribution.teeVerifiedCount > 0 || attribution.secretsBlockedCount > 0 {
                    let sec = attribution.secretsBlockedCount
                    LabeledContent("Protections", value: "\(attribution.teeVerifiedCount.formatted()) TEE/OHTTP · \(sec == 1 ? "1 secret blocked" : "\(sec.formatted()) secrets blocked")").monospacedDigit()
                }
            } else {
                LabeledContent("Actual solver model", value: "Unknown")
                Text(verbatim: "No matching Cloak Incognito traffic observed for \(agentName) in this session. Route your coding agent through 127.0.0.1:\(settings.doorPort) for live attribution.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let app = singleApp, let route {
                LabeledContent("Matching app", value: app.policy.isPaused ? "Paused" : "Registered · \(route.providerName)")
                yukonKV("Model override", app.policy.modelOverride ?? (settings.doorModel.isEmpty ? "None" : settings.doorModel))
            } else {
                Text("No unique matching app. Review the connection and model in Connected Apps.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            LabeledContent("Gateway", value: gatewayOpen ? "Open" : "Unavailable")
            if let cap = dailyCap {
                LabeledContent("Shared daily cap", value: "\(cap.formattedUSD) · no per-run allowance granted").monospacedDigit()
            } else {
                Text("Set a daily spend cap in Connected Apps.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if door.spendSnapshot.corruption != nil { Text("Spend history needs attention in Connected Apps.").foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
        }

        Section("Cross-Cloak research stack") {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 10)], spacing: 10) {
                YukonStackCard(
                    symbol: "cpu", title: "Local AI hybrid loop", status: campaign.localHybridTriage ? "Triage on" : "Off",
                    tone: campaign.localHybridTriage ? .ready : .off,
                    detail: "Route edit/compile/log cycles to local MLX or llama-server before escalating breakthroughs.",
                    actionTitle: "Local Models", toggleTitle: "Local triage first",
                    isOn: planBinding(\.localHybridTriage), onOpen: { AppDelegate.current?.openLocalModels() }
                )
                YukonStackCard(
                    symbol: "lock.shield", title: "Private Cloud Stealth R&D", status: stealthReady ? "TEE / ZDR ready" : "Review route",
                    tone: stealthReady ? .ready : .attention,
                    detail: "Keep pre-submission algorithms on TEE-attested (Phala, NEAR, Orbio, Chutes) or OHTTP/ZDR providers.",
                    actionTitle: "Cloud AI", toggleTitle: "Stealth cloud only",
                    isOn: planBinding(\.stealthPrivateCloudOnly), onOpen: { AppDelegate.current?.showCloudAndFunds() }
                )
                YukonStackCard(
                    symbol: "dollarsign.circle", title: "Private Money budget", status: privateFundsReady ? "Wallet initialized" : "Not opened",
                    tone: privateFundsReady ? .working : .off,
                    detail: "Plan a hard-capped campaign via \(campaign.fundingRail.rawValue). Cloak never spends funds automatically.",
                    actionTitle: "Private Funds", toggleTitle: nil, isOn: nil, onOpen: { AppDelegate.current?.showShieldedWallet() }
                )
                YukonStackCard(
                    symbol: "point.3.connected.trianglepath.dotted", title: "Regents Research Hub", status: "Local only",
                    tone: .off,
                    detail: "Sync Keyfleet saves a preference only. Fleet sharing is unavailable. Copied commands omit your fleet ID.",
                    actionTitle: "Open Regents", toggleTitle: "Sync Keyfleet",
                    isOn: planBinding(\.syncKeyfleet), onOpen: { AppDelegate.current?.showMain(sphere: .regents) }
                )
            }
            AdaptiveSplitRow(minSpacer: nil) {
                TextField("Campaign cap (USD)", text: clamped(planBinding(\.budgetCapUSD), 32))
                    .textFieldStyle(.roundedBorder).frame(minWidth: 100, maxWidth: 160)
            } trailing: {
                Picker("Funding rail", selection: planBinding(\.fundingRail)) {
                    ForEach(YukonCampaignPlan.FundingRail.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }.fixedSize()
            }
            if let track {
                Text(verbatim: YukonStore.commandWarning).font(.callout)
                TMFlowLayout(spacing: 8) {
                    Button("Copy command for review") {
                        let cmd = store.buildGuardedAgentCommand(config: settings.yukonRunnerConfig, track: track, doorPort: settings.doorPort)
                        NSPasteboard.general.clearContents()
                        store.notice = NSPasteboard.general.setString(cmd, forType: .string)
                            ? "Command copied for review. Nothing was run."
                            : "Couldn’t copy the command."
                    }
                    Button("Open Connected Apps") { AppDelegate.current?.showAgents() }
                }
            }
        }
    }
}

private struct YukonStackCard: View {
    let symbol, title, status: String
    let tone: Tone
    let detail, actionTitle: String
    let toggleTitle: String?
    let isOn: Binding<Bool>?
    let onOpen: () -> Void
    @State private var isHovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: symbol).foregroundStyle(Color.accentColor).accessibilityHidden(true)
                    Text(verbatim: title).font(.subheadline.weight(.semibold)).lineLimit(1).help(title)
                }
            } trailing: { StatusPill(status, tone) }
            Text(verbatim: detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            AdaptiveSplitRow(spacing: 6) {
                if let toggleTitle, let isOn { Toggle(toggleTitle, isOn: isOn).toggleStyle(.checkbox).font(.caption) }
            } trailing: { Button(actionTitle, action: onOpen).controlSize(.small).fixedSize() }
        }
        .padding(10).frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(isHovered ? 0.055 : 0.025), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Color.primary.opacity(isHovered ? 0.18 : 0.08), lineWidth: 1))
        .onHover { isHovered = $0 }
    }
}

/// 3-step Receipt Provenance Timeline + Claimed vs Official comparison + Scrubbed Note copy.
struct YukonReceiptProvenanceView: View {
    let receipt: YukonReceipt
    let onCopyNote: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                stepChip("Submitted", value: receipt.submittedRev.map { String($0.prefix(8)) }, ok: receipt.submittedRev != nil)
                Image(systemName: "arrow.forward").font(.caption2).foregroundStyle(.secondary).accessibilityHidden(true)
                stepChip("Evaluated", value: receipt.evaluatedRev.map { String($0.prefix(8)) }, ok: receipt.evaluatedRev != nil)
                Image(systemName: "arrow.forward").font(.caption2).foregroundStyle(.secondary).accessibilityHidden(true)
                stepChip(receipt.decision, value: receipt.promotedRev.map { String($0.prefix(8)) } ?? receipt.promotionStatus, ok: receipt.isAccepted == true)
            }
            if let claimed = receipt.claimedScoreText {
                Text(verbatim: "Claimed \(claimed) vs Official \(receipt.score ?? "Unavailable")")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Button("Copy scrubbed submission note", action: onCopyNote).controlSize(.small)
        }.padding(.vertical, 2)
    }

    private func stepChip(_ label: String, value: String?, ok: Bool) -> some View {
        let text = value.map { "\(label) · \($0)" } ?? label
        return Text(verbatim: text).font(.caption2.monospaced()).lineLimit(1).truncationMode(.middle).help(text)
            .padding(.horizontal, 7).padding(.vertical, 3)
            .background((ok ? Color.accentColor : Color.primary).opacity(0.1), in: Capsule())
            .environment(\.layoutDirection, .leftToRight)
    }
}

/// Frozen candidates, agent-proposed submissions, local `ApprovalBindingV3` review, and reconciliation.
struct YukonProposalsSection: View {
    let store: YukonStore
    let track: YukonTrack
    let now: Date
    let defaultHarness: String
    let observedModel: String?
    let privateTerms: [String]
    @State private var modelDrafts: [UUID: String] = [:]
    @State private var harnessDrafts: [UUID: String] = [:]
    @State private var noteDrafts: [UUID: String] = [:]
    @State private var remoteIdDrafts: [UUID: String] = [:]
    @State private var resolutionNoteDrafts: [UUID: String] = [:]

    private func draftBinding(_ map: Binding<[UUID: String]>, id: UUID, max: Int) -> Binding<String> {
        Binding(get: { map.wrappedValue[id] ?? "" }, set: { map.wrappedValue[id] = String($0.prefix(max)) })
    }

    var body: some View {
        let ops = store.stagedOps.filter { $0.trackId == track.id && $0.phase != "withdrawn" }
        if !ops.isEmpty {
            Section("Staged candidates & frozen review") {
                ForEach(ops.prefix(10)) { op in
                    let busy = store.busyOpIDs.contains(op.opId)
                    let expired = op.isApprovalExpired(at: now)
                    VStack(alignment: .leading, spacing: 6) {
                        AdaptiveSplitRow(spacing: 6) {
                            Text(verbatim: "\(op.scopeLabel) · \(op.files.count.formatted()) files · \(ByteCountFormatter.string(fromByteCount: Int64(op.totalBytes), countStyle: .file))")
                                .font(.subheadline.weight(.semibold))
                        } trailing: {
                            StatusPill(
                                expired ? "Approval expired" : op.phaseLabel,
                                expired || op.phase == "needsAttention" ? .attention : (op.phase == "approved" || op.phase == "promoted" ? .ready : .off)
                            )
                        }
                        Text(verbatim: "Digest · \(op.candidateSha256)").font(.caption2.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                        if let m = op.model, let h = op.harness {
                            Text(verbatim: "Attribution · \(m) via \(h) · Proposed by \(op.proposedBy)").font(.caption).foregroundStyle(.secondary)
                        }
                        if let note = op.statusNote { Text(verbatim: note).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                        if op.phase == "staged" {
                            TextField("Model (explicit, never guessed)", text: draftBinding($modelDrafts, id: op.opId, max: 128)).textFieldStyle(.roundedBorder).font(.caption)
                            TextField("Harness", text: draftBinding($harnessDrafts, id: op.opId, max: 128)).textFieldStyle(.roundedBorder).font(.caption)
                            TextField("Public note (Privacy Shield checked)", text: draftBinding($noteDrafts, id: op.opId, max: 600)).textFieldStyle(.roundedBorder).font(.caption)
                            TMFlowLayout(spacing: 8) {
                                Button("Prepare for review") {
                                    let rawModel = modelDrafts[op.opId] ?? ""
                                    let rawHarness = harnessDrafts[op.opId] ?? ""
                                    let rawNote = noteDrafts[op.opId] ?? ""
                                    let m = rawModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? (observedModel ?? "") : rawModel
                                    let h = rawHarness.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? defaultHarness : rawHarness
                                    Task { @MainActor in
                                        if await store.proposeSubmission(opId: op.opId, model: m, harness: h, publicNote: rawNote, privateTerms: privateTerms) != nil {
                                            modelDrafts.removeValue(forKey: op.opId)
                                            harnessDrafts.removeValue(forKey: op.opId)
                                            noteDrafts.removeValue(forKey: op.opId)
                                        }
                                    }
                                }.controlSize(.small).disabled(busy)
                                Button("Withdraw", role: .destructive) {
                                    Task { @MainActor in
                                        await store.withdrawProposal(opId: op.opId)
                                        modelDrafts.removeValue(forKey: op.opId)
                                        harnessDrafts.removeValue(forKey: op.opId)
                                        noteDrafts.removeValue(forKey: op.opId)
                                    }
                                }.controlSize(.small).disabled(busy)
                            }
                        } else if op.phase == "pendingOwnerApproval" {
                            TMFlowLayout(spacing: 8) {
                                Button("Approve frozen plan") { Task { @MainActor in _ = await store.approveSubmission(opId: op.opId) } }.controlSize(.small).disabled(busy)
                                Button("Withdraw", role: .destructive) { Task { @MainActor in await store.withdrawProposal(opId: op.opId) } }.controlSize(.small).disabled(busy)
                            }
                        } else if op.phase == "approved" {
                            if let d = op.approvalDigest { Text(verbatim: "ApprovalBindingV3 · \(d)").font(.caption2.monospaced()).foregroundStyle(.secondary).textSelection(.enabled) }
                            TMFlowLayout(spacing: 8) {
                                if expired, let m = op.model, let h = op.harness {
                                    Button("Re-open for review") {
                                        Task { @MainActor in _ = await store.proposeSubmission(opId: op.opId, model: m, harness: h, publicNote: op.publicNote, privateTerms: privateTerms) }
                                    }.controlSize(.small).disabled(busy)
                                }
                                Button("Withdraw", role: .destructive) { Task { @MainActor in await store.withdrawProposal(opId: op.opId) } }.controlSize(.small).disabled(busy)
                            }
                        } else if op.phase == "needsAttention" {
                            let parsedRemote = UUID(uuidString: (remoteIdDrafts[op.opId] ?? "").trimmingCharacters(in: .whitespacesAndNewlines))
                            TextField("Remote submission UUID (if found on Yukon)", text: draftBinding($remoteIdDrafts, id: op.opId, max: 64)).textFieldStyle(.roundedBorder).font(.caption).environment(\.layoutDirection, .leftToRight)
                            TextField("Manual resolution note (optional)", text: draftBinding($resolutionNoteDrafts, id: op.opId, max: 240)).textFieldStyle(.roundedBorder).font(.caption)
                            TMFlowLayout(spacing: 8) {
                                Button("Reconcile with history") { Task { @MainActor in await store.reconcileSubmission(opId: op.opId) } }.controlSize(.small).disabled(busy)
                                Button("Link remote ID") {
                                    guard let rid = parsedRemote else { return }
                                    let note = resolutionNoteDrafts[op.opId] ?? ""
                                    Task { @MainActor in
                                        if await store.resolveNeedsAttention(opId: op.opId, remoteSubmissionId: rid, resolutionNote: note) != nil {
                                            remoteIdDrafts.removeValue(forKey: op.opId)
                                            resolutionNoteDrafts.removeValue(forKey: op.opId)
                                        }
                                    }
                                }.controlSize(.small).disabled(busy || parsedRemote == nil)
                                Button("Mark not submitted", role: .destructive) {
                                    let note = resolutionNoteDrafts[op.opId] ?? ""
                                    Task { @MainActor in
                                        if await store.resolveNeedsAttention(opId: op.opId, remoteSubmissionId: nil, resolutionNote: note) != nil {
                                            remoteIdDrafts.removeValue(forKey: op.opId)
                                            resolutionNoteDrafts.removeValue(forKey: op.opId)
                                        }
                                    }
                                }.controlSize(.small).disabled(busy)
                            }
                        } else if ["dispatched", "checkingSubmission"].contains(op.phase) {
                            Button("Reconcile with history") { Task { @MainActor in await store.reconcileSubmission(opId: op.opId) } }.controlSize(.small).disabled(busy)
                        }
                    }.padding(.vertical, 3)
                }
            }
        }
    }
}

private func clamped(_ b: Binding<String>, _ max: Int) -> Binding<String> { Binding(get: { b.wrappedValue }, set: { b.wrappedValue = String($0.prefix(max)) }) }
private func yukonKV(_ label: String, _ value: String) -> some View {
    VStack(alignment: .leading, spacing: 2) {
        Text(verbatim: label).font(.caption).foregroundStyle(.secondary)
        Text(verbatim: value).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }.padding(.vertical, 1)
}

struct YukonDraftPrivacy: Equatable {
    let projectID: UUID?
    let terms: [String]

    @MainActor init(_ settings: AppSettings) {
        projectID = settings.activeProjectProfileID
        terms = ProjectProfileResolver.mergedPrivateTermsRaw(active: settings.activeProjectProfile, globalTermsRaw: settings.doorPrivateTerms)
            .split { $0 == "," || $0 == "\n" || $0 == "\r" || $0 == ";" }
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { $0.count >= 2 }
    }
}

@MainActor
func copyOrDraftYukonExport(
    store: YukonStore, kind: YukonExportKind, track: YukonTrack,
    experiment: YukonExperiment? = nil, receipt: YukonReceipt? = nil,
    attribution: YukonObservedAttribution, settings: AppSettings,
    openDraft: ((String) -> Void)? = nil
) async {
    let privacy = YukonDraftPrivacy(settings)
    guard let out = await store.buildScrubbedExport(
        kind: kind, track: track, experiment: experiment, receipt: receipt,
        attribution: attribution, privateTerms: privacy.terms
    ), privacy == YukonDraftPrivacy(settings) else { return }
    if let openDraft {
        openDraft(out.text)
    } else {
        NSPasteboard.general.clearContents()
        if !NSPasteboard.general.setString(out.text, forType: .string) {
            store.notice = "Couldn’t copy the draft. Try again."
            return
        }
        let name = kind.rawValue.lowercased()
        store.notice = out.scrubbedCount > 0
            ? "Copied scrubbed \(name) (\(out.scrubbedCount) sensitive item\(out.scrubbedCount == 1 ? "" : "s") masked)."
            : "Copied Privacy Shield–checked \(name)."
    }
}
