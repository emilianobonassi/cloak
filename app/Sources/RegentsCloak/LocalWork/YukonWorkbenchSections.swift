import AppKit
import CloakChat
import CloakDoor
import SwiftUI

/// Editable-scope byte budget gauge, delta summary, and offline Privacy Shield leak pre-flight.
struct YukonScopePreflightCard: View {
    let current: YukonCandidate
    let previous: YukonCandidate?
    let maxBytes: UInt64?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            StatusPill(
                current.isManifestVerified ? "Pinned manifest verified" : "Unpinned local pre-flight · revision unverified",
                current.isManifestVerified ? .ready : .attention
            ).fixedSize()
            if let limit = maxBytes, limit > 0 {
                let ratio = min(Double(current.totalBytes) / Double(limit), 1.0)
                let over = UInt64(current.totalBytes) > limit
                HStack {
                    Text("Upload byte budget").font(.caption.weight(.medium))
                    Spacer(minLength: 8)
                    Text(verbatim: "\(current.totalBytes.formatted()) / \(limit.formatted()) bytes")
                        .font(.caption.monospacedDigit()).foregroundStyle(over ? .red : .secondary)
                }
                ProgressView(value: ratio)
                    .tint(over ? .red : (ratio > 0.8 ? .orange : .accentColor))
                    .accessibilityLabel("Upload byte budget").accessibilityValue("\(Int(ratio * 100)) percent used")
            }
            if let previous {
                let d = YukonCandidate.diffSummary(current: current, previous: previous)
                Text(verbatim: "Delta vs prior inspection · +\(d.added) added · ~\(d.changed) changed · -\(d.removed) removed · \(d.byteDelta >= 0 ? "+" : "")\(d.byteDelta.formatted()) bytes")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let findings = current.preflightFindings {
                if findings.isEmpty {
                    Label("Privacy Shield pre-flight: 0 secrets detected in editable text files.", systemImage: "checkmark.shield")
                        .font(.caption).foregroundStyle(.green)
                } else {
                    DisclosureGroup {
                        ForEach(findings.prefix(25)) { hit in
                            Text(verbatim: "\(hit.path):\(hit.line) · \(hit.kind)")
                                .font(.caption.monospaced()).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                        }
                    } label: {
                        Label { Text(verbatim: "Privacy Shield flagged \(findings.count) potential secret\(findings.count == 1 ? "" : "s") before submission").font(.caption.weight(.medium)) }
                            icon: { Image(systemName: "exclamationmark.shield") }
                            .foregroundStyle(.orange)
                    }
                }
            } else {
                Text("Privacy Shield pre-flight not recorded for this inventory. Re-inspect to scan.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

/// First-class Hypothesis & Dead-End Ledger with inline 5-trial entry and scrubbed Discussion export.
struct YukonExperimentLedgerSection: View {
    @Bindable var store: YukonStore
    let track: YukonTrack
    let attribution: YukonObservedAttribution
    let privateTerms: [String]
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
                trialsMs: store.trackState.experiments.first?.trialsMs ?? [],
                officialBest: track.bestScoreValue,
                higherWins: track.higherIsBetter == true,
                unitSuffix: unit
            )
            HStack(spacing: 8) {
                Picker("Show", selection: $filter) { ForEach(LedgerFilter.allCases, id: \.self) { Text($0.rawValue).tag($0) } }
                    .pickerStyle(.segmented).labelsHidden().fixedSize()
                Spacer(minLength: 4)
                Button("Copy Track Brief") {
                    Task { @MainActor in
                        await copyOrDraftYukonExport(
                            store: store, kind: .trackBrief, track: track,
                            attribution: attribution, privateTerms: privateTerms
                        )
                    }
                }.controlSize(.small)
            }
            Picker("Lens", selection: $lens) { ForEach(YukonLens.allCases) { Text($0.title).tag($0) } }
            TextField("Hypothesis", text: $hypothesis, prompt: Text("One falsifiable mechanism or optimization"))
                .textFieldStyle(.roundedBorder)
            HStack(spacing: 8) {
                TextField("Target path", text: $targetFile, prompt: Text(verbatim: track.editablePaths?.first ?? "solution/"))
                    .textFieldStyle(.roundedBorder)
                TextField("Baseline (ms)", text: $baselineText, prompt: Text("Optional"))
                    .textFieldStyle(.roundedBorder).frame(width: 110)
                Button("Add") {
                    store.addExperiment(lens: lens, hypothesis: hypothesis, targetFile: targetFile, baselineMs: Double(baselineText))
                    hypothesis = ""
                    targetFile = ""
                    baselineText = ""
                }.disabled(hypothesis.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty).fixedSize()
            }
            let list = filteredList
            if list.isEmpty {
                Text(store.trackState.experiments.isEmpty
                    ? "Log hypotheses, local 5-trial timings, and dead ends here so parallel runs don’t repeat failed ideas."
                    : "No experiments match this filter.")
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(list.prefix(20)) { exp in
                    YukonExperimentRow(
                        exp: exp, unitSuffix: unit,
                        trialText: Binding(get: { trialInputs[exp.id] ?? "" }, set: { trialInputs[exp.id] = $0 }),
                        notesBinding: Binding(get: { exp.notes }, set: { store.updateExperimentNotes($0, for: exp.id) }),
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
                                    attribution: attribution, privateTerms: privateTerms, openDraft: toChat ? openDraft : nil
                                )
                            }
                        },
                        onDelete: { store.deleteExperiment(exp.id) }
                    )
                }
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
            HStack(spacing: 8) {
                StatusPill(exp.status.rawValue, statusTone).fixedSize()
                Text(verbatim: exp.lens.title).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                Spacer(minLength: 8)
                Menu("Status") {
                    ForEach(YukonExperiment.Status.allCases, id: \.self) { st in Button(st.rawValue) { onStatus(st) } }
                    Divider()
                    Button("Delete", role: .destructive, action: onDelete)
                }.menuStyle(.borderlessButton).fixedSize()
            }
            Text(verbatim: exp.hypothesis).fixedSize(horizontal: false, vertical: true)
            if !exp.targetFile.isEmpty { Text(verbatim: exp.targetFile).font(.caption.monospaced()).foregroundStyle(.secondary) }
            if let med = exp.medianMs {
                Text(verbatim: String(format: "Local p50 · %.2f%@ (%d trials · unverified)", med, unitSuffix, exp.validTrialsMs.count))
                    .font(.caption.monospacedDigit()).foregroundStyle(.orange)
            }
            if let model = exp.observedModel {
                Text(verbatim: "Observed · \(model) · \(exp.observedRoute ?? "Incognito") · \(ArcUSDC(microUnits: exp.observedSpendMicroUSD).formattedUSD)")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }
            TextField("Notes", text: $notesBinding, prompt: Text("Dead-end takeaway or profiler note (scrubbed on export)"))
                .textFieldStyle(.roundedBorder).font(.caption)
            HStack(spacing: 8) {
                TextField("Trial (ms)", text: $trialText).textFieldStyle(.roundedBorder).frame(width: 96)
                Button("+ Trial") { onRecordTrial(trialText) }.controlSize(.small)
                    .disabled(Double(trialText).map { !$0.isFinite || $0 <= 0 } ?? true)
                Spacer(minLength: 4)
                Button("Copy Discussion") { onExport(false) }.controlSize(.small)
                Button("Draft in Chat") { onExport(true) }.controlSize(.small).disabled(!chatAvailable)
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
                LabeledContent("Observed model (this session)", value: attribution.modelSummary)
                LabeledContent("Observed route", value: attribution.routeSummary)
                LabeledContent("Session traffic", value: "\(attribution.requestCount) req · \((attribution.promptTokens + attribution.completionTokens).formatted()) tok · \(usd)")
                if attribution.teeVerifiedCount > 0 || attribution.secretsBlockedCount > 0 {
                    LabeledContent("Protections", value: "\(attribution.teeVerifiedCount) TEE/OHTTP · \(attribution.secretsBlockedCount) secrets blocked")
                }
            } else {
                LabeledContent("Actual solver model", value: "Unknown")
                Text(verbatim: "No matching Cloak Incognito traffic observed for \(agentName) in this session. Route your coding agent through 127.0.0.1:\(settings.doorPort) for live attribution.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let app = singleApp, let route {
                LabeledContent("Matching app", value: app.policy.isPaused ? "Paused" : "Registered · \(route.providerName)")
                LabeledContent("Model override", value: app.policy.modelOverride ?? (settings.doorModel.isEmpty ? "None" : settings.doorModel))
            } else {
                Text("No unique matching app. Review the connection and model in Connected Apps.").font(.caption).foregroundStyle(.secondary)
            }
            LabeledContent("Gateway", value: gatewayOpen ? "Open" : "Unavailable")
            if let cap = dailyCap {
                LabeledContent("Shared daily cap", value: "\(cap.formattedUSD) · no per-run allowance granted")
            } else {
                Text("Set a daily spend cap in Connected Apps.").font(.caption).foregroundStyle(.secondary)
            }
            if door.spendSnapshot.corruption != nil { Text("Spend history needs attention in Connected Apps.").foregroundStyle(.orange) }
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
                    symbol: "point.3.connected.trianglepath.dotted", title: "Regents Research Hub", status: campaign.syncKeyfleet ? "Keyfleet on" : "Local only",
                    tone: campaign.syncKeyfleet ? .working : .off,
                    detail: "Coordinate Keyfleet dead-ends, Techtree experiment graphs, Patchbay known fixes, and SIWA grants.",
                    actionTitle: "Open Regents", toggleTitle: "Sync Keyfleet",
                    isOn: planBinding(\.syncKeyfleet), onOpen: { AppDelegate.current?.showMain(sphere: .regents) }
                )
            }
            TMFlowLayout(spacing: 10) {
                TextField("Campaign cap (USD)", text: planBinding(\.budgetCapUSD)).textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).frame(width: 150)
                Picker("Funding rail", selection: planBinding(\.fundingRail)) {
                    ForEach(YukonCampaignPlan.FundingRail.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }.fixedSize()
            }
            if let track {
                TMFlowLayout(spacing: 8) {
                    Button("Copy guarded agent command") {
                        let cmd = store.buildGuardedAgentCommand(config: settings.yukonRunnerConfig, track: track, doorPort: settings.doorPort)
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(cmd, forType: .string)
                        store.notice = "Copied guarded Cloak Incognito command. Review before running in your terminal; Cloak never invokes the Yukon CLI."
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
            HStack(spacing: 6) {
                Image(systemName: symbol).foregroundStyle(Color.accentColor).accessibilityHidden(true)
                Text(verbatim: title).font(.subheadline.weight(.semibold)).lineLimit(1)
                Spacer(minLength: 4)
                StatusPill(status, tone).fixedSize()
            }
            Text(verbatim: detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                if let toggleTitle, let isOn { Toggle(toggleTitle, isOn: isOn).toggleStyle(.checkbox).font(.caption) }
                Spacer(minLength: 4)
                Button(actionTitle, action: onOpen).controlSize(.small)
            }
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
                Image(systemName: "arrow.right").font(.caption2).foregroundStyle(.secondary).accessibilityHidden(true)
                stepChip("Evaluated", value: receipt.evaluatedRev.map { String($0.prefix(8)) }, ok: receipt.evaluatedRev != nil)
                Image(systemName: "arrow.right").font(.caption2).foregroundStyle(.secondary).accessibilityHidden(true)
                stepChip(receipt.decision, value: receipt.promotedRev.map { String($0.prefix(8)) } ?? receipt.promotionStatus, ok: receipt.isAccepted == true)
            }
            if let claimed = receipt.claimedScoreText {
                Text(verbatim: "Claimed \(claimed) vs Official \(receipt.score ?? "Unavailable")").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }
            Button("Copy scrubbed submission note", action: onCopyNote).controlSize(.small)
        }.padding(.vertical, 2)
    }

    private func stepChip(_ label: String, value: String?, ok: Bool) -> some View {
        Text(verbatim: value.map { "\(label) · \($0)" } ?? label)
            .font(.caption2.monospaced()).padding(.horizontal, 7).padding(.vertical, 3)
            .background((ok ? Color.accentColor : Color.primary).opacity(0.1), in: Capsule())
    }
}

@MainActor
func copyOrDraftYukonExport(
    store: YukonStore, kind: YukonExportKind, track: YukonTrack,
    experiment: YukonExperiment? = nil, receipt: YukonReceipt? = nil,
    attribution: YukonObservedAttribution, privateTerms: [String],
    openDraft: ((String) -> Void)? = nil
) async {
    guard let out = await store.buildScrubbedExport(
        kind: kind, track: track, experiment: experiment, receipt: receipt,
        attribution: attribution, privateTerms: privateTerms
    ) else { return }
    if let openDraft {
        openDraft(out.text)
    } else {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(out.text, forType: .string)
        let name = kind.rawValue.lowercased()
        store.notice = out.scrubbedCount > 0
            ? "Copied scrubbed \(name) (\(out.scrubbedCount) sensitive item\(out.scrubbedCount == 1 ? "" : "s") masked)."
            : "Copied Privacy Shield–checked \(name)."
    }
}
