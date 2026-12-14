import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

struct ArkhaiView: View {
    let settings: AppSettings
    let chatAvailable: Bool
    var isVisible = true
    var supervisor: Supervisor? = nil
    var door: Door? = nil
    var darkbloomRunning = false
    var antseedRunning = false
    var onExternalURL: ((URL) -> Void)? = nil
    var onNavigateSphere: ((CloakSphere) -> Void)? = nil
    var onOpenWorkTab: ((LocalWorkTab) -> Void)? = nil
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    var breakUIOverride: BreakUIArkhaiOverride? = nil
    #endif
    let openChat: (String, @escaping () -> Void) -> Void

    fileprivate static func scope(_ settings: AppSettings) -> String {
        "cloak.arkhai.v1.\(settings.securityProfile.rawValue).\(settings.activeProjectProfileID?.uuidString ?? "global")"
    }

    var body: some View {
        let key = Self.scope(settings)
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        let viewID = "\(key)-\(BreakUIStore.shared.mode.rawValue)"
        #else
        let viewID = key
        #endif
        ArkhaiPlanner(parent: self, key: key)
            .id(viewID)
    }
}

@MainActor
private struct ArkhaiPlanner: View {
    private struct Notice: Equatable {
        let id: Int
        let tone: Tone
        let text: String
    }
    private static let pasteError = "Paste rejected. Use at most 4,096 bytes. The previous draft remains unchanged."

    let parent: ArkhaiView
    let key: String

    @AppStorage private var saved: Data?
    @State private var store: ArkhaiStore
    @State private var browsedTab = ArkhaiDraft.Tab.market
    @State private var showSettings = false
    @State private var confirmingClear = false
    @State private var notice: Notice?
    @State private var noticeSeq = 0
    @State private var pasteRejected = false
    @State private var clockEpoch = 0
    @State private var briefCopiedAt: Date?
    @State private var rawSmartPaste = ""
    @State private var routerVramGb = 141
    @State private var routerPrivateWeights = true
    @State private var routerDedicatedVm = true
    @State private var probeTextByDeal: [String: String] = [:]
    @State private var bountyPayoutUSD = "500.00"
    @State private var bountyComputeUSD = "120.00"

    init(parent: ArkhaiView, key: String) {
        self.parent = parent
        self.key = key
        _saved = AppStorage(key)
        _store = State(initialValue: ArkhaiStore(settings: parent.settings, supervisor: parent.supervisor))
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = parent.breakUIOverride ?? BreakUIStore.shared.arkhaiOverride {
            _pasteRejected = State(initialValue: ov.pasteRejected)
            if case .loaded(let loaded) = ov.storage {
                _browsedTab = State(initialValue: loaded.tab)
            }
        }
        #endif
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private var resolvedOverride: BreakUIArkhaiOverride? {
        parent.breakUIOverride ?? BreakUIStore.shared.arkhaiOverride
    }
    private var activeSnapshot: ArkhaiSnapshotDTO? { resolvedOverride?.snapshot ?? store.snapshot }
    private var activeRoute: ComputeRouteRecommendationDTO? { resolvedOverride?.route ?? store.routeRecommendation }
    private var activeEphemeralSpec: EphemeralNodeSpecDTO? { resolvedOverride?.ephemeralNodeSpec }
    private var activeFundingPlan: ShieldedFundingPlanDTO? { resolvedOverride?.shieldedFundingPlan }
    private var activeBountyMargin: BountyMarginReportDTO? { resolvedOverride?.bountyMargin }
    #else
    private var activeSnapshot: ArkhaiSnapshotDTO? { store.snapshot }
    private var activeRoute: ComputeRouteRecommendationDTO? { store.routeRecommendation }
    private var activeEphemeralSpec: EphemeralNodeSpecDTO? { nil }
    private var activeFundingPlan: ShieldedFundingPlanDTO? { nil }
    private var activeBountyMargin: BountyMarginReportDTO? { nil }
    #endif

    private var storage: ArkhaiDraft.StorageState {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = resolvedOverride { return ov.storage }
        #endif
        return ArkhaiDraft.decodeValidated(saved)
    }

    private var draft: ArkhaiDraft? {
        switch storage {
        case .empty:
            var value = ArkhaiDraft()
            value.tab = browsedTab
            return value
        case .loaded(var value):
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if resolvedOverride != nil { value.tab = browsedTab }
            #endif
            return value
        case .corrupt:
            return nil
        }
    }

    private func postNotice(_ text: String, tone: Tone = .attention) {
        noticeSeq &+= 1
        notice = Notice(id: noticeSeq, tone: tone, text: text)
    }

    private func setShowSettings(_ visible: Bool) {
        notice = nil
        pasteRejected = false
        confirmingClear = false
        showSettings = visible
    }

    private var fields: Binding<ArkhaiDraft> {
        Binding(get: { draft ?? ArkhaiDraft() }, set: { value in
            guard let prior = draft else { return }
            switch prior.applyingEdit(value) {
            case .rejectedPaste:
                pasteRejected = true
                AccessibilityNotification.Announcement(Self.pasteError).post()
            case .rejectedField:
                postNotice("Entry rejected. Use up to 16 UTF-8 bytes per number.")
            case .unchanged:
                pasteRejected = false
            case .saved(let next, let reviewCleared):
                pasteRejected = false
                #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                if resolvedOverride != nil {
                    browsedTab = next.tab
                    return
                }
                #endif
                if !next.hasUserContent && saved == nil {
                    browsedTab = next.tab
                    notice = nil
                    return
                }
                if let encoded = try? JSONEncoder().encode(next) {
                    saved = encoded
                    browsedTab = next.tab
                    if reviewCleared { postNotice("Terms changed. Choose a quote again to review it.") } else { notice = nil }
                } else {
                    postNotice("Cloak couldn’t save this edit. The previous draft is unchanged.", tone: .blocked)
                }
            }
        })
    }

    var body: some View {
        @Bindable var store = store
        let value = draft ?? ArkhaiDraft()
        let scheduleDates = parent.isVisible ? [Date.now] + value.upcomingExpiries(after: .now) : []
        VStack(alignment: .leading, spacing: 0) {
            header(value)
            Divider()
            TimelineView(.explicit(scheduleDates)) { context in
                let _ = clockEpoch
                let now = max(context.date, Date.now)
                let rows = value.compare(at: now)
                Form {
                    if let notice { InlineNoticeBanner(notice.text, tone: notice.tone, onDismiss: { self.notice = nil }) }
                    if let err = store.errorMessage { InlineNoticeBanner(err, tone: .blocked, symbol: "xmark.octagon.fill", onDismiss: { store.errorMessage = nil }) }
                    else if let msg = store.statusMessage { InlineNoticeBanner(msg, tone: .ready, symbol: "checkmark.shield.fill", onDismiss: { store.statusMessage = nil }) }
                    if showSettings { settingsSection }
                    else if storage == .corrupt { corruptSection }
                    else {
                        switch value.tab {
                        case .market: market(value, rows, now: now)
                        case .deals: deals(value, rows)
                        case .sell: sell(value)
                        case .agents: agents(value, rows)
                        }
                    }
                }
                .formStyle(.grouped)
                .scrollContentBackground(.hidden)
                .contentMargins(.top, 8, for: .scrollContent)
                .id(showSettings ? "settings" : value.tab.rawValue)
            }
        }
        .sheet(item: $store.signingDeal) { deal in
            ArkhaiEscrowSheet(
                deal: deal, isBusy: store.isBusy, errorMessage: store.errorMessage,
                onApproveStepA: { Task { await store.approveStepA(deal: deal) } },
                onAuthenticateStepB: { Task { await store.authenticateAndApproveStepB(deal: deal) } },
                onClose: { store.signingDeal = nil }
            )
            .applyBreakUILayoutDirection()
        }
        .task(id: [parent.settings.effectiveSecurityProfile.rawValue, "\(parent.settings.offlineSessionEnforced)", parent.supervisor?.torSocket ?? ""]) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if resolvedOverride != nil { return }
            #endif
            await store.refresh()
        }
        .onChange(of: notice?.id) { _, _ in
            if let message = notice?.text { AccessibilityNotification.Announcement(message).post() }
        }
        .task(id: briefCopiedAt) {
            guard briefCopiedAt != nil, (try? await Task.sleep(for: .seconds(1.5))) != nil else { return }
            briefCopiedAt = nil
        }
    }

    private func header(_ value: ArkhaiDraft) -> some View {
        let snap = activeSnapshot
        let posture = snap?.posture.summary
            ?? "\(parent.settings.effectiveSecurityProfile.title)\(parent.settings.offlineSessionEnforced ? " · Offline" : "")"
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 4) {
                TMFlowLayout(spacing: 6) {
                    Text(verbatim: "Arkhai SCM").font(.headline).fixedSize()
                    StatusPill("Local simulation", .off, symbol: "lock.shield")
                    StatusPill("5 MCP tools", .ready, symbol: "cpu")
                    if let snap, snap.activeDealCount > 0 { StatusPill("\(ArkhaiDraft.grouped(snap.activeDealCount)) active", .working, symbol: "server.rack") }
                    if let snap, snap.reclaimableDealCount > 0 { StatusPill("\(ArkhaiDraft.grouped(snap.reclaimableDealCount)) reclaimable", .attention, symbol: "arrow.uturn.backward.circle") }
                    if let snap, snap.pendingProposalCount > 0 { StatusPill(ArkhaiDraft.plural(snap.pendingProposalCount, singular: "agent proposal"), .attention, symbol: "sparkles") }
                }
            } trailing: {
                Button {
                    setShowSettings(!showSettings)
                } label: {
                    Label(showSettings ? "Done" : "Settings", systemImage: showSettings ? "checkmark" : "gearshape")
                }
                .buttonStyle(.cloakPush)
                .fixedSize()
            }
            arkhaiVerbatimNote("\(posture) · Alkahest contract unpinned (zero on-chain spend)", font: .callout)
            if !showSettings && draft != nil {
                AdaptiveSegmentedPicker(title: "Arkhai SCM section", selection: fields.tab) {
                    ForEach(ArkhaiDraft.Tab.allCases, id: \.self) { tab in
                        Text(verbatim: tab.rawValue).tag(tab)
                    }
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.bar)
    }

    private var corruptSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                InlineNoticeBanner(
                    "Cloak couldn’t read this draft. Clear it in Settings to start again.",
                    tone: .blocked
                )
                Button("Open Settings") { setShowSettings(true) }
                    .buttonStyle(.cloakPush)
            }
        }
    }

    private var settingsSection: some View {
        let isEmpty = storage == .empty
        let hasDeals = !(activeSnapshot?.deals.isEmpty ?? true) || !(activeSnapshot?.proposals.isEmpty ?? true)
        return Section("Draft & simulation storage") {
            arkhaiVerbatimNote(ArkhaiDraft.cleanDisplay(parent.settings.activeProjectProfile?.name) ?? "No project", font: .body.weight(.medium), color: .primary)
            arkhaiVerbatimNote("Cloak saves requests, quotes, reviews, and the 0o600 Alkahest simulation journal on this Mac. Enter public terms only.", font: .callout)
            arkhaiVerbatimNote("No live Alkahest contract is pinned yet; live writes fail closed. Coding agents access Arkhai through PermissionCenter.", font: .callout)
            if let url = URL(string: "https://arkhai.io"), let openURL = parent.onExternalURL {
                Button { openURL(url) } label: {
                    HStack(spacing: 4) {
                        Text(verbatim: "Open arkhai.io")
                        Image(systemName: "arrow.up.right").font(.caption2.weight(.semibold))
                    }
                }.buttonStyle(.cloakPush)
            }
            if isEmpty { arkhaiVerbatimNote("No draft saved in this mode.", font: .callout) }
            TMFlowLayout(spacing: 8) {
                Button("Clear local draft…", role: .destructive) { confirmingClear = true }
                    .disabled(isEmpty)
                    .confirmationDialog("Clear this project’s Arkhai draft in this mode?", isPresented: $confirmingClear) {
                        Button("Clear local draft", role: .destructive) {
                            saved = nil
                            browsedTab = .market
                            pasteRejected = false
                            showSettings = false
                            postNotice("Local draft cleared.", tone: .ready)
                        }
                    } message: {
                        Text("Removes the request, quotes, review and seller estimate. Copies in Chat and on the clipboard stay separate.")
                    }
                Button("Clear simulation journal", role: .destructive) { Task { await store.clearJournal() } }
                    .disabled(!hasDeals || store.isBusy)
            }
        }
    }

    private func placeholder(_ example: String) -> Text { Text(verbatim: "e.g. \(example)") }

    @ViewBuilder
    private func market(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote], now: Date) -> some View {
        Section("Compute Intent Router") {
            LocalVsBurstRouterCard(
                recommendation: activeRoute, requiredVramGb: $routerVramGb,
                preferPrivateWeights: $routerPrivateWeights, needsDedicatedVm: $routerDedicatedVm,
                onEvaluate: {
                    Task { await store.routeIntent(vramGb: routerVramGb, hours: value.hoursValue ?? 4, budgetCents: value.limit ?? 0, privateWeights: routerPrivateWeights, dedicatedVm: routerDedicatedVm) }
                },
                onApplyRecommended: { gpu, count in
                    var next = value
                    next.gpu = gpu
                    next.count = "\(count)"
                    if next.hours.isEmpty { next.hours = "4" }
                    fields.wrappedValue = next
                }
            )
        }
        Section("Fixed-term VM") {
            arkhaiVerbatimNote("One VM · No renewal · Total includes fees", font: .callout)
            ArkhaiSmartExtractSection(
                rawPaste: $rawSmartPaste, extraction: store.lastExtraction, isBusy: store.isBusy,
                onApplyPreset: { gpu, hrs in
                    var next = value
                    if let gpu { next.gpu = gpu }
                    if let hrs { next.hours = "\(hrs)" }
                    fields.wrappedValue = next
                },
                onExtractAndScrub: {
                    Task {
                        guard let ex = await store.extractAndScrub(rawInput: rawSmartPaste, gpu: value.gpu, count: value.countValue ?? 1, hours: value.hoursValue ?? 4) else { return }
                        if !ex.canonicalQuotesText.isEmpty {
                            let lineCount = ex.canonicalQuotesText.split(whereSeparator: \.isNewline).count
                            var next = value
                            next.quotes = ex.canonicalQuotesText
                            fields.wrappedValue = next
                            postNotice("Extracted \(ArkhaiDraft.plural(lineCount, singular: "quote")) locally.", tone: .ready)
                        } else if !ex.injectionFlagged && !ex.disclosureBlocked {
                            postNotice("No valid GPU quotes found in pasted text. Include an hourly USD price (e.g. $3.15/hr).", tone: .attention)
                        }
                    }
                }
            )
            Picker("GPU", selection: fields.gpu) {
                ForEach(ArkhaiDraft.GPU.allCases, id: \.self) { Text(verbatim: $0.rawValue).tag($0) }
            }
            TextField("GPU count", text: fields.count, prompt: placeholder("1")).monospacedDigit()
            TextField("Hours", text: fields.hours, prompt: placeholder("2")).monospacedDigit()
            TextField("Total limit (USD)", text: fields.ceiling, prompt: placeholder("8.00")).monospacedDigit()
            if let issue = value.requestIssue { arkhaiVerbatimNote(issue, font: .callout) }
            else { Button("Prepare review brief") { fields.tab.wrappedValue = .agents }.buttonStyle(.cloakPush) }
        }
        Section("Public quotes") {
            let bytes = value.quotes.utf8.count
            arkhaiVerbatimNote("Paste up to three normalized quotes, one per line. Use ? for unknown terms.", font: .callout)
            Text(verbatim: ArkhaiDraft.format).font(.callout.monospaced()).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
            TextEditor(text: fields.quotes)
                .arkhaiCodeEditorBox(font: .body.monospaced(), minHeight: 88, maxHeight: 168, label: "Public VM quotes")
            Text(verbatim: "\(ArkhaiDraft.grouped(bytes)) / \(ArkhaiDraft.grouped(ArkhaiDraft.maxBytes)) B")
                .font(.caption).foregroundStyle(bytes >= 3686 ? .orange : .secondary).monospacedDigit()
            if pasteRejected { InlineNoticeBanner(Self.pasteError, tone: .blocked, onDismiss: { pasteRejected = false }) }
        }
        if !rows.isEmpty {
            Section("Comparison") {
                arkhaiVerbatimNote("Sorted by total including fees. Availability, delivery, preemption and settlement are unverified.", font: .callout)
                ForEach(rows) { row in
                    ArkhaiOfferComparisonCard(
                        row: row, budgetLimitCents: value.limit, isSelected: value.review == row.id, now: now,
                        onReview: {
                            guard key == ArkhaiView.scope(parent.settings), draft == value,
                                  let updated = value.selectReview(row.id, at: .now) else {
                                clockEpoch &+= 1
                                postNotice("Quote changed or expired. Check the current terms.")
                                return
                            }
                            fields.wrappedValue = updated
                        },
                        onStageDeal: (row.reason == nil && row.rateCents != nil) ? { Task { await store.stageDeal(quote: row, draft: value) } } : nil
                    )
                }
            }
        }
    }

    @ViewBuilder
    private func deals(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote]) -> some View {
        let state = value.reviewState(in: rows)
        Section("Local quote review") {
            switch state {
            case .active(let sel):
                let refHeading = ArkhaiDraft.cleanDisplay(sel.reference).map { "Row \(sel.id) · \u{2068}\($0)\u{2069}" } ?? "Row \(sel.id)"
                Text(verbatim: refHeading).fontWeight(.medium).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                if let total = sel.total {
                    Text(verbatim: "\(ArkhaiDraft.usd(total)) total").font(.headline).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                    arkhaiVerbatimNote(sel.detail, font: .callout)
                }
            case .excluded(let sel): arkhaiVerbatimNote("Row \(sel.id) excluded · \(sel.reason ?? "")", font: .callout)
            case .orphaned(let id): arkhaiVerbatimNote("Saved review (Row \(id)) no longer matches any pasted quote.", font: .callout)
            case .none: arkhaiVerbatimNote("Choose a matching quote in Market to review or stage an Alkahest deal.", font: .callout)
            }
            TMFlowLayout(spacing: 8) {
                if case .active(let sel) = state, sel.rateCents != nil {
                    Button("Stage Alkahest Deal") { Task { await store.stageDeal(quote: sel, draft: value) } }.buttonStyle(.cloakProminent)
                }
                if case .active = state, value.limit != nil { Button("Prepare review brief") { fields.tab.wrappedValue = .agents }.buttonStyle(.cloakPush) }
                if state != .none {
                    Button("Clear review") {
                        fields.review.wrappedValue = nil
                        postNotice("Review cleared.", tone: .off)
                    }.buttonStyle(.cloakPush)
                }
                Button("Open Market") { fields.tab.wrappedValue = .market }.buttonStyle(.cloakPush)
            }
        }
        ArkhaiAlkahestDealsSection(
            store: store,
            deals: activeSnapshot?.deals ?? [],
            ephemeralSpecOverride: activeEphemeralSpec,
            fundingPlanOverride: activeFundingPlan,
            probeTextByDeal: $probeTextByDeal,
            onCopyText: {
                Clipboard.copy($0)
                postNotice($1, tone: .ready)
            },
            onNotice: { postNotice($0, tone: $1) }
        )
    }

    @ViewBuilder
    private func sell(_ value: ArkhaiDraft) -> some View {
        Section("Seller estimate") {
            TextField("VM hourly floor (USD)", text: fields.floor, prompt: placeholder("4.25")).monospacedDigit()
            TextField("Hours", text: fields.sellHours, prompt: placeholder("24")).monospacedDigit()
            if let gross = value.gross {
                Text(verbatim: "\(gross) gross before fees").font(.headline).monospacedDigit().fixedSize(horizontal: false, vertical: true)
            } else {
                arkhaiVerbatimNote("Enter a positive hourly price with up to two decimals and 1–9,999 whole hours.", font: .callout)
            }
            arkhaiVerbatimNote("No storefront connected. This estimate reserves no capacity and publishes no listing.", font: .callout)
        }
        Section("Unified Sovereign Compute Supply") {
            arkhaiVerbatimNote("Coordinate idle Mac capacity across Cloak's three earning rails without exposing private keys.")
            TMFlowLayout(spacing: 8) {
                StatusPill("Arkhai SCM · Estimate", .off, symbol: "server.rack")
                StatusPill(parent.darkbloomRunning ? "Darkbloom · Serving" : "Darkbloom · Idle", parent.darkbloomRunning ? .ready : .off, symbol: "bolt.fill")
                StatusPill(parent.antseedRunning ? "Antseed · Active" : "Antseed · Idle", parent.antseedRunning ? .ready : .off, symbol: "network")
            }
            if let openTab = parent.onOpenWorkTab {
                TMFlowLayout(spacing: 8) {
                    Button("Open Darkbloom Earn") { openTab(.darkbloom) }.buttonStyle(.cloakPush).controlSize(.small)
                    Button("Open Antseed Seller") { openTab(.antseed) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
    }

    @ViewBuilder
    private func agents(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote]) -> some View {
        ArkhaiAgentsFabricSection(
            store: store,
            doorPort: parent.settings.doorPort,
            proposals: activeSnapshot?.proposals ?? [],
            bountyMarginOverride: activeBountyMargin,
            bountyPayoutUSD: $bountyPayoutUSD,
            bountyComputeUSD: $bountyComputeUSD,
            onNotice: { postNotice($0, tone: $1) },
            onNavigateSphere: parent.onNavigateSphere,
            onOpenWorkTab: parent.onOpenWorkTab,
            door: parent.door
        )
        Section("Isolated Local Chat review brief") {
            switch value.reviewState(in: rows) {
            case .active(let sel): arkhaiVerbatimNote("Row \(sel.id) under review · No agreement or payment", font: .callout)
            case .excluded(let sel): arkhaiVerbatimNote("Row \(sel.id) excluded from this brief. \(sel.reason ?? "")", font: .callout)
            case .orphaned(let id): arkhaiVerbatimNote("Saved review (Row \(id)) is missing and excluded from this brief.", font: .callout)
            case .none where !rows.isEmpty && rows.allSatisfy({ $0.reason != nil }):
                arkhaiVerbatimNote("All pasted quotes were excluded; only request terms enter this brief.", font: .callout)
            case .none: EmptyView()
            }
            if let brief = value.brief(rows) {
                Text(verbatim: brief).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                arkhaiVerbatimNote("Only matching terms enter the brief. Seller references stay here. Opens a fresh isolated Local Chat draft.", font: .callout)
                TMFlowLayout(spacing: 8) {
                    Button("Draft in Local Chat") {
                        if let current = checkedBrief(brief) {
                            parent.openChat(current) { postNotice("Local Chat couldn’t open. Copy the brief instead.", tone: .blocked) }
                        }
                    }.buttonStyle(.cloakProminent)
                    Button {
                        guard let current = checkedBrief(brief) else { return }
                        Clipboard.copy(current)
                        briefCopiedAt = .now
                        AccessibilityNotification.Announcement("Copied").post()
                    } label: {
                        Label(briefCopiedAt == nil ? "Copy brief" : "Copied", systemImage: briefCopiedAt == nil ? "doc.on.doc" : "checkmark")
                    }.buttonStyle(.cloakPush)
                    if !parent.chatAvailable { Button("Open Chat") { AppDelegate.current?.showChat() }.buttonStyle(.cloakPush) }
                }
            } else {
                arkhaiVerbatimNote("Complete the request in Market before preparing a brief.", font: .callout)
            }
            Button("Open Market") { fields.tab.wrappedValue = .market }.buttonStyle(.cloakPush)
        }
    }

    private func checkedBrief(_ brief: String) -> String? {
        guard key == ArkhaiView.scope(parent.settings), let current = draft,
              let verified = current.verifiedBrief(displayed: brief, at: .now) else {
            clockEpoch &+= 1
            postNotice("Terms changed or expired. Review the updated brief.")
            return nil
        }
        return verified
    }
}
