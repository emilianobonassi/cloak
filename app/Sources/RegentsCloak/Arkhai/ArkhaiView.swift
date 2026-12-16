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

private extension ArkhaiDraft.Tab {
    var displayTitle: String {
        switch self {
        case .market: "Market"
        case .deals: "Deals"
        case .sell: "Sell"
        case .agents: "Agents"
        }
    }
}

@MainActor
private struct ArkhaiPlanner: View {
    private struct Notice: Equatable {
        let id: Int
        let tone: Tone
        let text: String
    }
    private static let pasteError = "Paste is too large (limit 4,096 bytes). Your previous draft is unchanged."
    private static let sampleSlackOffers = "rack-west: 1x H200 for 4h at $3.15/hr plus $1.50 fee, dedicated non-preemptible, valid 3h\ncluster-eu: 1x H200 4h $2.95/hr $4.00 fees auto-renew warning, expires in 2h"

    let parent: ArkhaiView
    let key: String

    @AppStorage private var saved: Data?
    @State private var store: ArkhaiStore
    @State private var browsedTab = ArkhaiDraft.Tab.market
    @State private var showSettings = false
    @State private var confirmingClear = false
    @State private var confirmingClearDeals = false
    @State private var showRegistry = false
    @State private var showRawQuotes = false
    @State private var listingsQuery = ""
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
    @State private var registryUrlInput = ArkhaiStore.defaultRegistryUrl
    @State private var registryReadKey = ""
    @State private var customRpcInput = ""
    @State private var lastSyncedRegistryUrl = ArkhaiStore.defaultRegistryUrl
    @State private var lastSyncedCustomRpcUrl = ""
    @State private var lastReconciledDeadlineCount = 0
    @State private var routerAppliedNotice: String?
    @State private var walletAddrCopiedAt: Date?
    @State private var pendingScrollTarget: String?
    @State private var scrollNonce = 0
    @State private var showWalletTermsSheet = false

    init(parent: ArkhaiView, key: String) {
        self.parent = parent
        self.key = key
        _saved = AppStorage(key)
        _store = State(initialValue: ArkhaiStore(settings: parent.settings, supervisor: parent.supervisor))
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = parent.breakUIOverride ?? BreakUIStore.shared.arkhaiOverride {
            _pasteRejected = State(initialValue: ov.pasteRejected)
            _showRawQuotes = State(initialValue: ov.pasteRejected)
            _showRegistry = State(initialValue: ov.liveOrderbook != nil)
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
    private var activeWalletLabel: String? { resolvedOverride != nil ? resolvedOverride?.walletLabel : store.activeWalletLabel }
    private var activeWalletAddress: String? { resolvedOverride != nil ? resolvedOverride?.walletAddress : store.activeWalletAddress }
    private var activeWalletStatus: ArkhaiWalletStatusDTO? { resolvedOverride != nil ? resolvedOverride?.walletStatus : store.walletStatus }
    private var activeLiveOrderbook: LiveOrderbookSnapshotDTO? { resolvedOverride != nil ? resolvedOverride?.liveOrderbook : store.liveOrderbook }
    private var activeEphemeralSpec: EphemeralNodeSpecDTO? { resolvedOverride?.ephemeralNodeSpec }
    private var activeFundingPlan: ShieldedFundingPlanDTO? { resolvedOverride?.shieldedFundingPlan }
    private var activeBountyMargin: BountyMarginReportDTO? { resolvedOverride?.bountyMargin }
    #else
    private var activeSnapshot: ArkhaiSnapshotDTO? { store.snapshot }
    private var activeRoute: ComputeRouteRecommendationDTO? { store.routeRecommendation }
    private var activeWalletLabel: String? { store.activeWalletLabel }
    private var activeWalletAddress: String? { store.activeWalletAddress }
    private var activeWalletStatus: ArkhaiWalletStatusDTO? { store.walletStatus }
    private var activeLiveOrderbook: LiveOrderbookSnapshotDTO? { store.liveOrderbook }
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
        confirmingClearDeals = false
        showSettings = visible
    }

    private var fields: Binding<ArkhaiDraft> {
        Binding(get: { draft ?? ArkhaiDraft() }, set: { value in
            guard let prior = draft else { return }
            switch prior.applyingEdit(value) {
            case .rejectedPaste:
                pasteRejected = true
                showRawQuotes = true
                AccessibilityNotification.Announcement(Self.pasteError).post()
            case .rejectedField:
                postNotice("Enter a shorter number.")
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
                    if reviewCleared { postNotice("Terms changed. Select an offer again to review it.") } else { notice = nil }
                } else {
                    postNotice("Couldn’t save this edit. Your previous draft is unchanged.", tone: .blocked)
                }
            }
        })
    }

    var body: some View {
        @Bindable var store = store
        let value = draft ?? ArkhaiDraft()
        let allDeals = activeSnapshot?.deals ?? []
        let serverReconciledDeadlines = allDeals
            .filter { deal in
                let activeEscrow = ["escrowLocked", "arbiterCheck"].contains(deal.stage)
                let liveReady = !deal.isLive || deal.broadcastStatus == "confirmed" || deal.escrowUid != nil
                return activeEscrow && liveReady
            }
            .compactMap(\.reclaimDeadlineUtc)
        let clientFlipDealDeadlines = allDeals
            .filter { $0.stage == "demand" || ($0.isLive && $0.stage == "disputed") }
            .compactMap(\.reclaimDeadlineUtc)
        let activeProposalDeadlines = (activeSnapshot?.proposals ?? [])
            .filter { $0.status == "pendingOwnerApproval" }
            .compactMap(\.reclaimDeadlineUtc)
        let watchedDeadlines = serverReconciledDeadlines + clientFlipDealDeadlines + activeProposalDeadlines
        let scheduleDates: [Date] = parent.isVisible
            ? Array(
                Set(
                    [Date.now]
                        + value.upcomingExpiries(after: .now)
                        + ArkhaiDraft.upcomingDealDeadlines(from: watchedDeadlines, after: .now)
                )
            ).sorted()
            : []
        let hasInFlightLive = allDeals.contains {
            ArkhaiDraft.isInFlightBroadcast($0.broadcastStatus, isLive: $0.isLive)
        }
        let reconcileTaskId = [
            "\(parent.isVisible)",
            parent.settings.effectiveSecurityProfile.rawValue,
            "\(parent.settings.offlineSessionEnforced)",
            "\(hasInFlightLive)",
        ].joined(separator: "|")
        VStack(alignment: .leading, spacing: 0) {
            header(value)
            Divider()
            TimelineView(.explicit(scheduleDates)) { context in
                let _ = clockEpoch
                let now = max(context.date, Date.now)
                let rows = value.compare(at: now)
                let expiredActiveDeals = serverReconciledDeadlines.filter {
                    ArkhaiDraft.upcomingDealDeadlines(from: [$0], after: now).isEmpty
                }.count
                ScrollViewReader { scrollProxy in
                    Form {
                        if let notice { InlineNoticeBanner(notice.text, tone: notice.tone, onDismiss: { self.notice = nil }) }
                        if let err = store.errorMessage { InlineNoticeBanner(err, tone: .blocked, symbol: "xmark.octagon.fill", onDismiss: { store.errorMessage = nil }) }
                        else if let msg = store.statusMessage, !msg.isEmpty { InlineNoticeBanner(msg, tone: .ready, symbol: "checkmark.shield.fill", onDismiss: { store.statusMessage = nil }) }
                        if showSettings { settingsSection }
                        else if storage == .corrupt { corruptSection }
                        else {
                            if let nextAct = nextActionGuide(value, rows: rows, now: now) {
                                Section {
                                    AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, minSpacer: 6) {
                                        VStack(alignment: .leading, spacing: 2) {
                                            arkhaiVerbatimNote(
                                                nextAct.headline,
                                                font: .callout.weight(.semibold),
                                                color: nextAct.isAttention ? .orange : .primary
                                            )
                                            arkhaiVerbatimNote(nextAct.detail, font: .caption)
                                        }
                                    } trailing: {
                                        if nextAct.isAttention {
                                            Button(nextAct.primaryLabel) { runNextAction(nextAct.kind, value: value) }
                                                .buttonStyle(.cloakProminent).controlSize(.small)
                                        } else {
                                            Button(nextAct.primaryLabel) { runNextAction(nextAct.kind, value: value) }
                                                .buttonStyle(.cloakPush).controlSize(.small)
                                        }
                                    }
                                }
                            }
                            switch value.tab {
                            case .market: market(value, rows, now: now)
                            case .deals: deals(value, rows, now: now)
                            case .sell: sell(value)
                            case .agents: agents(value, rows, now: now)
                            }
                        }
                    }
                    .formStyle(.grouped)
                    .scrollContentBackground(.hidden)
                    .contentMargins(.top, 8, for: .scrollContent)
                    .id(showSettings ? "settings" : value.tab.rawValue)
                    .onChange(of: scrollNonce) { _, _ in
                        guard let target = pendingScrollTarget else { return }
                        Task {
                            try? await Task.sleep(for: .milliseconds(80))
                            withAnimation(.easeInOut(duration: 0.25)) {
                                scrollProxy.scrollTo(target, anchor: .top)
                            }
                        }
                    }
                    .onChange(of: expiredActiveDeals) { _, count in
                        guard count > 0, count != lastReconciledDeadlineCount else { return }
                        lastReconciledDeadlineCount = count
                        Task { await store.refresh() }
                    }
                }
            }
        }
        .sheet(item: $store.signingDeal) { deal in
            let actionKind = store.signingActionKind
            let readiness = liveLockReadiness(for: deal, actionKind: actionKind)
            let sheetKey = [
                deal.dealId, actionKind, deal.broadcastStatus ?? "", activeWalletAddress ?? "",
                parent.settings.effectiveSecurityProfile.rawValue, "\(parent.settings.offlineSessionEnforced)",
            ].joined(separator: "|")
            ArkhaiEscrowSheet(
                deal: deal,
                actionKind: actionKind,
                clearSignPreview: store.clearSignPreview,
                isLoadingClearSign: store.isLoadingClearSign,
                clearSignError: store.clearSignError,
                isBusy: store.isSubmittingEscrow,
                errorMessage: store.errorMessage,
                liveBlockReason: readiness?.reason,
                liveBlockActionLabel: readiness?.label,
                onLiveBlockAction: readiness?.action,
                onSwitchToSimulation: (deal.isLive && actionKind != "reclaim") ? {
                    store.closeSigningSheet()
                    Task {
                        await store.updateConfig(liveMode: false)
                        await store.restageDeal(deal, liveBroadcast: false)
                    }
                } : nil,
                onRetryClearSign: {
                    store.errorMessage = nil
                    Task { await store.loadClearSignPreview(deal: deal, actionKind: actionKind) }
                },
                onApproveStepA: { Task { await store.approveStepA(deal: deal) } },
                onAuthenticateStepB: {
                    Task {
                        if actionKind == "reclaim" {
                            await store.authenticateAndReclaimLiveEscrow(deal: deal)
                        } else {
                            await store.authenticateAndApproveStepB(deal: deal)
                        }
                        if store.signingDeal == nil && store.errorMessage == nil {
                            fields.tab.wrappedValue = .deals
                        }
                    }
                },
                onClose: { store.closeSigningSheet() }
            )
            .task(id: sheetKey) {
                #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                if resolvedOverride != nil {
                    store.isLoadingClearSign = false
                    return
                }
                #endif
                await store.loadClearSignPreview(deal: deal, actionKind: actionKind)
            }
            .applyBreakUILayoutDirection()
        }
        .task(id: reconcileTaskId) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if resolvedOverride != nil { return }
            #endif
            guard parent.isVisible,
                  hasInFlightLive,
                  parent.settings.effectiveSecurityProfile == .privateCloud,
                  !parent.settings.offlineSessionEnforced else { return }
            await store.reconcileAllPending(silent: true)
        }
        .sheet(isPresented: $showWalletTermsSheet) {
            WalletTermsGateView(settings: parent.settings, readOnly: parent.settings.walletTermsAccepted) {
                showWalletTermsSheet = false
            }
            .frame(minWidth: 320, idealWidth: 640, maxWidth: 680, minHeight: 420, idealHeight: 580)
        }
        .onChange(of: parent.settings.walletTermsAccepted) { _, accepted in
            if accepted {
                showWalletTermsSheet = false
                if store.walletFeedback?.offerWalletTerms == true {
                    store.walletFeedback = ArkhaiInlineFeedback(
                        text: "Wallet Terms accepted. Select Create Arkhai Wallet to set up your dedicated key.",
                        tone: .ready
                    )
                }
            }
        }
        .task(id: [parent.settings.effectiveSecurityProfile.rawValue, "\(parent.settings.offlineSessionEnforced)", parent.supervisor?.torSocket ?? ""]) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if resolvedOverride != nil { return }
            #endif
            store.handleEnvironmentChange(profile: parent.settings.effectiveSecurityProfile, offline: parent.settings.offlineSessionEnforced)
            await store.refresh()
            let savedReg = store.snapshot?.config?.registryUrl ?? ""
            let effectiveReg = savedReg.isEmpty ? ArkhaiStore.defaultRegistryUrl : savedReg
            if registryUrlInput == lastSyncedRegistryUrl || registryUrlInput.isEmpty {
                registryUrlInput = effectiveReg
                lastSyncedRegistryUrl = effectiveReg
                if !savedReg.isEmpty { showRegistry = true }
            }
            let savedRpc = store.snapshot?.config?.customRpcUrl ?? ""
            if customRpcInput == lastSyncedCustomRpcUrl {
                customRpcInput = savedRpc
                lastSyncedCustomRpcUrl = savedRpc
            }
            let val = draft ?? ArkhaiDraft()
            await store.routeIntent(
                vramGb: routerVramGb, hours: val.hoursValue ?? 4, budgetCents: val.limit ?? 0,
                privateWeights: routerPrivateWeights, dedicatedVm: routerDedicatedVm
            )
        }
        .task(id: walletAddrCopiedAt) {
            guard walletAddrCopiedAt != nil, (try? await Task.sleep(for: .seconds(1.5))) != nil else { return }
            walletAddrCopiedAt = nil
        }
        .task(id: routerAppliedNotice) {
            guard routerAppliedNotice != nil, (try? await Task.sleep(for: .seconds(2.5))) != nil else { return }
            routerAppliedNotice = nil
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
        let isLive = snap?.config?.liveMode == true && ArkhaiStore.liveEscrowSupported(for: snap?.config?.network ?? "ethereumMainnet")
        let netTitle = ArkhaiStore.networkTitle(snap?.config?.network)
        let subtitle = isLive
            ? "Live on \(netTitle) over direct HTTPS. Every escrow locks with Touch ID."
            : "Compare GPU offers, verify delivered hardware, and lock Alkahest escrow with Touch ID."
        return VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, minSpacer: 4) {
                HStack(alignment: .top, spacing: 10) {
                    BrandLogoView(asset: .arkhai, size: 18)
                        .foregroundStyle(isLive ? Color.accentColor : Color.primary)
                        .frame(width: 30, height: 30)
                        .background((isLive ? Color.accentColor : Color.secondary).opacity(0.12), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .fixedSize()
                    VStack(alignment: .leading, spacing: 2) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: "Arkhai SCM").font(.headline).fixedSize()
                            CalmStatusLabel(isLive ? "Live · \(netTitle)" : "Simulation", isLive ? .working : .off, symbol: isLive ? "network" : "shield")
                            if let snap, snap.activeDealCount > 0 { CalmStatusLabel("\(ArkhaiDraft.grouped(snap.activeDealCount)) active", .working, symbol: "server.rack") }
                            if let snap, snap.reclaimableDealCount > 0 { CalmStatusLabel("\(ArkhaiDraft.grouped(snap.reclaimableDealCount)) reclaimable", .attention, symbol: "arrow.uturn.backward.circle") }
                            if let snap, snap.pendingProposalCount > 0 { CalmStatusLabel(ArkhaiDraft.plural(snap.pendingProposalCount, singular: "proposal"), .attention, symbol: "sparkles") }
                        }
                        arkhaiVerbatimNote(subtitle, font: .callout)
                    }
                }
            } trailing: {
                Button { setShowSettings(!showSettings) } label: {
                    Label(showSettings ? "Done" : "Settings", systemImage: showSettings ? "checkmark" : "gearshape")
                }
                .buttonStyle(.cloakPush).fixedSize()
            }
            if !showSettings && draft != nil {
                AdaptiveSegmentedPicker(title: "Arkhai SCM section", selection: fields.tab) {
                    ForEach(ArkhaiDraft.Tab.allCases, id: \.self) { tab in
                        Text(verbatim: tab.displayTitle).tag(tab)
                    }
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.bar)
    }

    private var corruptSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                InlineNoticeBanner("Cloak couldn’t read this draft. Clear it in Settings to start fresh.", tone: .blocked)
                Button("Open Settings") { setShowSettings(true) }.buttonStyle(.cloakPush)
            }
        }
    }

    private var settingsSection: some View {
        let isEmpty = storage == .empty
        let hasDeals = !(activeSnapshot?.deals.isEmpty ?? true) || !(activeSnapshot?.proposals.isEmpty ?? true)
        return Group {
            Section("Project & Privacy") {
                LabeledContent("Project") {
                    Text(verbatim: ArkhaiDraft.cleanDisplay(parent.settings.activeProjectProfile?.name) ?? "Default")
                        .fontWeight(.medium)
                }
                arkhaiVerbatimNote("Drafts, offers, and deal history stay private on this Mac. Enter public offer terms only.", font: .callout)
                arkhaiVerbatimNote("Live Alkahest escrow supports Ethereum Mainnet and Base Sepolia over regular internet in Private Cloud. Base Mainnet is USDC balance read-only until Alkahest deploys there. Tor routing for Anon only is coming next.", font: .callout)
            }
            Section("Arkhai Wallet & Custom RPC") {
                if let addr = activeWalletAddress {
                    LabeledContent("Arkhai Wallet") {
                        HStack(spacing: 6) {
                            Text(verbatim: addr)
                                .font(.caption.monospaced())
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .textSelection(.enabled)
                                .help(addr)
                            CopyButton("Copy Arkhai Wallet address", side: 20, text: addr)
                        }
                    }
                    ExportPrivateKeyButton(title: "Arkhai Wallet", address: addr, loadKey: { try ArkhaiWalletKeychain.key() })
                } else {
                    Button { Task { await store.createArkhaiWallet() } } label: {
                        ArkhaiBusyLabel(title: "Create Arkhai Wallet", busyTitle: "Creating…", symbol: "wallet.bifold", isBusy: store.isCreatingWallet)
                    }.buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isCreatingWallet)
                    if let wfb = store.walletFeedback {
                        ArkhaiFeedbackLine(
                            feedback: wfb,
                            onOpenPrivacySettings: { AppDelegate.current?.showSettings(on: .general) },
                            onReviewWalletTerms: { showWalletTermsSheet = true }
                        )
                    }
                }
                ArkhaiBorderedField(
                    title: "Custom HTTPS RPC URL (optional)",
                    placeholder: "https://sepolia.base.org",
                    text: $customRpcInput,
                    monospaced: true
                )
                Button {
                    Task {
                        await store.updateConfig(customRpcUrl: customRpcInput)
                        if store.errorMessage == nil {
                            lastSyncedCustomRpcUrl = customRpcInput.trimmingCharacters(in: .whitespacesAndNewlines)
                        }
                    }
                } label: {
                    ArkhaiBusyLabel(title: "Save RPC", busyTitle: "Saving…", isBusy: store.isSavingConfig)
                }
                .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isSavingConfig)
                if let cfgFb = store.configFeedback { ArkhaiFeedbackLine(feedback: cfgFb) }
            }
            Section("Resources") {
                TMFlowLayout(spacing: 8) {
                    if let url = URL(string: "https://regents.sh/cloak/guides/arkhai-scm"), let openURL = parent.onExternalURL {
                        Button { openURL(url) } label: {
                            Label("Arkhai SCM Guide", systemImage: "book")
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                    }
                    if let url = URL(string: "https://arkhai.io"), let openURL = parent.onExternalURL {
                        Button { openURL(url) } label: {
                            Label("arkhai.io", systemImage: "arrow.up.right")
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                    }
                }
            }
            Section("Reset") {
                if isEmpty && !hasDeals { arkhaiVerbatimNote("Nothing saved in this project yet.", font: .callout) }
                TMFlowLayout(spacing: 8) {
                    Button("Clear Local Draft…", role: .destructive) { confirmingClear = true }
                        .disabled(isEmpty)
                        .confirmationDialog("Clear this project’s local draft?", isPresented: $confirmingClear) {
                            Button("Clear Local Draft", role: .destructive) {
                                saved = nil
                                browsedTab = .market
                                pasteRejected = false
                                showSettings = false
                                postNotice("Local draft cleared.", tone: .ready)
                            }
                        } message: {
                            Text("Removes your current request, quotes, and seller estimate. Saved Chat drafts stay separate.")
                        }
                    Button("Clear Deals & History…", role: .destructive) { confirmingClearDeals = true }
                        .disabled(!hasDeals || store.isBusy)
                        .confirmationDialog("Clear staged deals and agent proposals?", isPresented: $confirmingClearDeals) {
                            Button("Clear Deals & History", role: .destructive) {
                                Task { await store.clearJournal() }
                            }
                        } message: {
                            Text("Removes local deal records and pending agent proposals from this Mac. Any live on-chain escrows remain on-chain.")
                        }
                }
            }
        }
    }

    private func placeholder(_ example: String) -> Text { Text(verbatim: example) }

    @ViewBuilder
    private func market(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote], now: Date) -> some View {
        let activeNet = store.selectedNetwork
        let liveMode = store.liveModeEnabled
        let liveBlocked = liveMode && (parent.settings.effectiveSecurityProfile != .privateCloud || parent.settings.offlineSessionEnforced)

        Section("Network & Wallet") {
            Picker("Mode", selection: Binding(get: { liveMode }, set: { next in updateLiveConfig(liveMode: next) })) {
                Text(verbatim: "Simulation (No Funds)").tag(false)
                Text(verbatim: "Live On-Chain").tag(true)
            }
            Picker("Network", selection: Binding(get: { activeNet }, set: { next in updateLiveConfig(network: next) })) {
                Text(verbatim: "Ethereum Mainnet").tag("ethereumMainnet")
                Text(verbatim: "Base Sepolia (Testnet)").tag("baseSepolia")
                Text(verbatim: "Base Mainnet (Read-Only)").tag("baseMainnet")
            }
            if liveMode && !ArkhaiStore.liveEscrowSupported(for: activeNet) {
                InlineNoticeBanner("Alkahest escrow is not deployed on Base Mainnet yet. Choose Ethereum Mainnet or Base Sepolia to lock live USDC.", tone: .attention, symbol: "exclamationmark.triangle")
            } else if liveBlocked {
                VStack(alignment: .leading, spacing: 6) {
                    InlineNoticeBanner("Live escrow uses regular internet in Private Cloud. Switch off Local only, Anon only, or Offline Session to connect (Tor routing is coming next).", tone: .attention, symbol: "network.slash")
                    Button("Open Privacy Settings") { AppDelegate.current?.showSettings(on: .general) }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 4) {
                TMFlowLayout(spacing: 6) {
                    if let label = activeWalletLabel, let addr = activeWalletAddress {
                        CalmStatusLabel("\(label) · \(addr.prefix(6))…\(addr.suffix(4))", .ready, symbol: "wallet.bifold")
                        Button {
                            Clipboard.copy(addr)
                            walletAddrCopiedAt = .now
                        } label: {
                            Label(walletAddrCopiedAt == nil ? "Copy" : "Copied", systemImage: walletAddrCopiedAt == nil ? "doc.on.doc" : "checkmark")
                        }.buttonStyle(.cloakPush).controlSize(.small)
                    } else {
                        arkhaiVerbatimNote("No dedicated Arkhai Wallet set up yet.", font: .callout)
                    }
                    if let ws = activeWalletStatus {
                        CalmStatusLabel(ws.usdcBalanceDisplay, .ready, symbol: "dollarsign.circle")
                        CalmStatusLabel(ws.ethBalanceDisplay, ws.hasMinimumGas ? .off : .attention, symbol: "fuelpump")
                    }
                }
            } trailing: {
                if activeWalletAddress != nil {
                    Button { Task { await store.refreshWalletStatus() } } label: {
                        ArkhaiBusyLabel(title: "Refresh", busyTitle: "Checking…", symbol: "arrow.clockwise", isBusy: store.isRefreshingWallet)
                    }.buttonStyle(.cloakPush).controlSize(.small).disabled(store.isRefreshingWallet)
                } else {
                    Button { Task { await store.createArkhaiWallet() } } label: {
                        ArkhaiBusyLabel(title: "Create Arkhai Wallet", busyTitle: "Creating…", symbol: "wallet.bifold", isBusy: store.isCreatingWallet)
                    }.buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isCreatingWallet)
                }
            }
            if let wfb = store.walletFeedback {
                ArkhaiFeedbackLine(
                    feedback: wfb,
                    onOpenPrivacySettings: { AppDelegate.current?.showSettings(on: .general) },
                    onReviewWalletTerms: { showWalletTermsSheet = true }
                )
            }
        }

        Section("Arkhai SCM Inventory") {
            DisclosureGroup("Connect Live Registry", isExpanded: $showRegistry) {
                VStack(alignment: .leading, spacing: 10) {
                    ArkhaiBorderedField(
                        title: "Registry HTTPS URL",
                        placeholder: ArkhaiStore.defaultRegistryUrl,
                        text: $registryUrlInput,
                        monospaced: true
                    )
                    ArkhaiBorderedField(
                        title: "Read API key (optional, never saved)",
                        placeholder: "Paste bearer token if registry requires auth",
                        text: $registryReadKey,
                        isSecure: true,
                        monospaced: true
                    )
                    TMFlowLayout(spacing: 8) {
                        Button {
                            let cleaned = registryUrlInput.trimmingCharacters(in: .whitespacesAndNewlines)
                            let targetUrl = cleaned.isEmpty ? ArkhaiStore.defaultRegistryUrl : cleaned
                            if cleaned.isEmpty { registryUrlInput = targetUrl }
                            Task {
                                await store.updateConfig(registryUrl: targetUrl)
                                if store.errorMessage == nil { lastSyncedRegistryUrl = targetUrl }
                                await store.fetchLiveListings(
                                    registryUrl: targetUrl,
                                    readApiKey: registryReadKey,
                                    hours: value.hoursValue ?? 4,
                                    forceRefresh: true
                                )
                            }
                        } label: {
                            ArkhaiBusyLabel(
                                title: "Fetch Listings",
                                busyTitle: "Fetching…",
                                symbol: "arrow.down.circle",
                                isBusy: store.isFetchingListings
                            )
                        }.buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isFetchingListings)
                        if registryUrlInput.trimmingCharacters(in: .whitespacesAndNewlines) != ArkhaiStore.defaultRegistryUrl {
                            Button("Use Default Registry") {
                                registryUrlInput = ArkhaiStore.defaultRegistryUrl
                                store.registryFeedback = ArkhaiInlineFeedback(
                                    text: "Restored default registry (\(ArkhaiStore.defaultRegistryUrl)).",
                                    tone: .off
                                )
                            }.buttonStyle(.cloakPush).controlSize(.small)
                        }
                    }
                    if let rfb = store.registryFeedback {
                        ArkhaiFeedbackLine(
                            feedback: rfb,
                            onOpenPrivacySettings: { AppDelegate.current?.showSettings(on: .general) },
                            onTryExamples: { loadAndCompareSample(value) }
                        )
                    }
                    if let book = activeLiveOrderbook {
                        if let desc = book.descriptor {
                            let regName = ArkhaiDraft.cleanDisplay(desc.name) ?? ArkhaiDraft.cleanDisplay(desc.registryUrl) ?? "SCM Registry"
                            arkhaiVerbatimNote("\u{2068}\(regName)\u{2069} · \(ArkhaiDraft.plural(book.listings.count, singular: "open listing"))", font: .caption)
                        }
                        if book.listings.isEmpty {
                            arkhaiVerbatimNote("No open GPU listings found on this registry.", font: .callout)
                        } else {
                            let filteredListings = book.listings.filter { item in
                                ArkhaiDraft.matchesSearch(listingsQuery, fields: [item.reference, item.gpu])
                            }
                            YukonInlineFilterBar(
                                prompt: "Filter listings by provider or GPU",
                                query: $listingsQuery,
                                shownCount: filteredListings.count,
                                totalCount: book.listings.count
                            )
                            if filteredListings.isEmpty {
                                arkhaiVerbatimNote("No listings match your filter.", font: .callout)
                            } else {
                                YukonBoundedList(count: filteredListings.count, threshold: 5, height: 320, spacing: 8) {
                                    ForEach(filteredListings) { item in
                                        let itemRef = ArkhaiDraft.cleanDisplay(item.reference) ?? "Provider"
                                        VStack(alignment: .leading, spacing: 5) {
                                            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                                                TMFlowLayout(spacing: 6) {
                                                    let listingTitle = "\u{2068}\(itemRef)\u{2069} · "
                                                        + "\(ArkhaiDraft.grouped(Int(item.gpuCount))) × \(item.gpu)"
                                                    Text(verbatim: listingTitle)
                                                        .font(.callout.weight(.semibold))
                                                        .monospacedDigit()
                                                        .lineLimit(3)
                                                        .fixedSize(horizontal: false, vertical: true)
                                                    if item.alkahestSupported {
                                                        CalmStatusLabel("Alkahest Escrow", .ready, symbol: "checkmark.shield")
                                                    }
                                                }
                                            } trailing: {
                                                Text(verbatim: "\(ArkhaiDraft.usd(Int(clamping: item.hourlyVmCents)))/hr")
                                                    .font(.callout.weight(.semibold)).monospacedDigit().fixedSize()
                                            }
                                            TMFlowLayout(spacing: 8) {
                                                Button {
                                                    Task {
                                                        let live = store.liveModeEnabled
                                                            && ArkhaiStore.liveEscrowSupported(for: store.selectedNetwork)
                                                        await store.stageDeal(
                                                            reference: item.reference, gpu: item.gpu,
                                                            count: Int(item.gpuCount),
                                                            hours: min(value.hoursValue ?? 4, Int(item.maxHours)),
                                                            hourlyVmCents: Int(clamping: item.hourlyVmCents),
                                                            feesCents: Int(clamping: item.feesCents),
                                                            liveBroadcast: live
                                                        )
                                                    }
                                                } label: {
                                                    ArkhaiBusyLabel(
                                                        title: "Start Escrow",
                                                        busyTitle: "Preparing…",
                                                        isBusy: store.stagingReference == item.reference
                                                    )
                                                }
                                                .buttonStyle(.cloakProminent)
                                                .controlSize(.small)
                                                .disabled(store.stagingReference != nil)
                                                Button("Compare") {
                                                    var next = value
                                                    let hrs = min(value.hoursValue ?? 4, Int(item.maxHours))
                                                    let estCents = Int(clamping: item.hourlyVmCents) * max(1, hrs)
                                                        + Int(clamping: item.feesCents)
                                                    let noQuotes = next.quotes
                                                        .trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                                    if let g = ArkhaiDraft.GPU(rawValue: item.gpu), noQuotes {
                                                        next.gpu = g
                                                        next.count = "\(item.gpuCount)"
                                                        next.hours = "\(hrs)"
                                                    }
                                                    if next.hours.isEmpty { next.hours = "\(hrs)" }
                                                    if next.ceiling.isEmpty || (next.limit ?? 0) < estCents {
                                                        next.ceiling = String(format: "%.2f", Double(max(estCents, 2500)) / 100.0)
                                                    }
                                                    next.quotes = ArkhaiDraft.mergeListingQuote(
                                                        existing: next.quotes,
                                                        newLine: item.canonicalQuoteLine
                                                    )
                                                    fields.wrappedValue = next
                                                    store.compareFeedback = ArkhaiInlineFeedback(
                                                        text: "Added \(itemRef) to Offer Comparison below.",
                                                        tone: .ready
                                                    )
                                                    scrollTo("arkhai-offer-comparison")
                                                }.buttonStyle(.cloakPush).controlSize(.small)
                                            }
                                            if !item.warnings.isEmpty {
                                                let warningText = item.warnings.prefix(2).joined(separator: " · ")
                                                arkhaiVerbatimNote(warningText, font: .caption2, color: .orange)
                                            }
                                        }.padding(.vertical, 3)
                                    }
                                }
                            }
                        }
                    }
                }.padding(.top, 6)
            }.font(.callout)
            Picker("GPU", selection: fields.gpu) {
                ForEach(ArkhaiDraft.GPU.allCases, id: \.self) { Text(verbatim: $0.rawValue).tag($0) }
            }
            TextField("GPU count", text: fields.count, prompt: placeholder("1")).monospacedDigit()
            TextField("Hours", text: fields.hours, prompt: placeholder("4")).monospacedDigit()
            TextField("Budget limit (USD)", text: fields.ceiling, prompt: placeholder("25.00")).monospacedDigit()
            ArkhaiSmartExtractSection(
                rawPaste: $rawSmartPaste, extraction: store.lastExtraction, feedback: store.compareFeedback, isBusy: store.isComparingOffers,
                onApplyDuration: { hrs in
                    var next = value
                    next.hours = "\(hrs)"
                    fields.wrappedValue = next
                },
                onExtractAndScrub: {
                    let trimmed = rawSmartPaste.trimmingCharacters(in: .whitespacesAndNewlines)
                    if trimmed.isEmpty {
                        if !rows.isEmpty {
                            let eligible = rows.filter { $0.reason == nil }
                            let lowest = eligible.compactMap(\.total).min().map { " · Lowest: \(ArkhaiDraft.usd($0))" } ?? ""
                            store.compareFeedback = ArkhaiInlineFeedback(
                                text: "Showing \(ArkhaiDraft.plural(rows.count, singular: "normalized offer")) below\(lowest).",
                                tone: .ready
                            )
                            scrollTo("arkhai-offer-comparison")
                        } else {
                            loadAndCompareSample(value)
                        }
                        return
                    }
                    Task { await extractAndApplyQuotes(raw: rawSmartPaste, value: value) }
                },
                onLoadAndCompareSample: { loadAndCompareSample(value) }
            )
            DisclosureGroup(rows.isEmpty ? "Edit Normalized Quotes" : "Edit Normalized Quotes (\(rows.count))", isExpanded: $showRawQuotes) {
                VStack(alignment: .leading, spacing: 6) {
                    let bytes = value.quotes.utf8.count
                    arkhaiVerbatimNote("Up to three quotes, one per line. Use ? for unknown terms.")
                    Text(verbatim: ArkhaiDraft.format).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
                    TextEditor(text: fields.quotes)
                        .arkhaiCodeEditorBox(font: .body.monospaced(), minHeight: 84, maxHeight: 160, label: "Normalized VM quotes")
                    if bytes > 2_048 {
                        Text(verbatim: "\(ArkhaiDraft.grouped(bytes)) / \(ArkhaiDraft.grouped(ArkhaiDraft.maxBytes)) B")
                            .font(.caption).foregroundStyle(bytes >= 3686 ? .orange : .secondary).monospacedDigit()
                    }
                    if pasteRejected { InlineNoticeBanner(Self.pasteError, tone: .blocked, onDismiss: { pasteRejected = false }) }
                }.padding(.top, 4)
            }.font(.callout)
            TMFlowLayout(spacing: 8) {
                Button("Prepare Review Brief") {
                    if value.requestIssue != nil {
                        var next = value
                        if next.countValue == nil { next.count = "1" }
                        if next.hoursValue == nil { next.hours = "4" }
                        if next.limit == nil { next.ceiling = "25.00" }
                        fields.wrappedValue = next
                    }
                    fields.tab.wrappedValue = .agents
                }.buttonStyle(.cloakPush).controlSize(.small)
                if let issue = value.requestIssue {
                    arkhaiVerbatimNote(issue, font: .caption)
                }
            }
        }
        .id("arkhai-scm-inventory")

        if !rows.isEmpty {
            Section("Offer Comparison") {
                arkhaiVerbatimNote("Sorted by all-in total. Delivered hardware is verified after escrow locks.", font: .caption)
                ForEach(rows) { row in
                    let refKey = row.reference.isEmpty ? "quote-\(row.id)" : row.reference
                    ArkhaiOfferComparisonCard(
                        row: row, budgetLimitCents: value.limit, isSelected: value.review == row.id,
                        isStaging: store.stagingReference == refKey, now: now,
                        onReview: {
                            guard key == ArkhaiView.scope(parent.settings), draft == value,
                                  let updated = value.selectReview(row.id, at: .now) else {
                                clockEpoch &+= 1
                                postNotice("Offer changed or expired. Review the updated terms.")
                                return
                            }
                            fields.wrappedValue = updated
                        },
                        onStageDeal: (row.reason == nil && row.rateCents != nil) ? { Task { await store.stageDeal(quote: row, draft: value) } } : nil
                    )
                }
            }
            .id("arkhai-offer-comparison")
        }

        Section("Local LLM Comparison") {
            LocalVsBurstRouterCard(
                recommendation: activeRoute, requiredVramGb: $routerVramGb,
                preferPrivateWeights: $routerPrivateWeights, needsDedicatedVm: $routerDedicatedVm,
                isEvaluating: store.isRouting, appliedNotice: routerAppliedNotice,
                onEvaluate: {
                    Task { await store.routeIntent(vramGb: routerVramGb, hours: value.hoursValue ?? 4, budgetCents: value.limit ?? 0, privateWeights: routerPrivateWeights, dedicatedVm: routerDedicatedVm) }
                },
                onApplyRecommended: { gpu, count in
                    var next = value
                    next.gpu = gpu
                    next.count = "\(count)"
                    if next.hours.isEmpty { next.hours = "4" }
                    if next.ceiling.isEmpty { next.ceiling = "25.00" }
                    fields.wrappedValue = next
                    routerAppliedNotice = "Applied \(ArkhaiDraft.grouped(count)) × \(gpu.rawValue)"
                    scrollTo("arkhai-scm-inventory")
                }
            )
        }
    }

    private func updateLiveConfig(network: String? = nil, liveMode: Bool? = nil) {
        Task {
            await store.updateConfig(network: network, liveMode: liveMode)
            let isLive = liveMode ?? store.liveModeEnabled
            if isLive, parent.settings.effectiveSecurityProfile == .privateCloud,
               !parent.settings.offlineSessionEnforced, store.activeWalletAddress != nil {
                await store.refreshWalletStatus()
            }
        }
    }

    private func scrollTo(_ target: String) {
        pendingScrollTarget = target
        scrollNonce &+= 1
    }

    private func loadAndCompareSample(_ value: ArkhaiDraft) {
        rawSmartPaste = Self.sampleSlackOffers
        var next = value
        next.gpu = .H200
        next.count = "1"
        next.hours = "4"
        if next.ceiling.isEmpty { next.ceiling = "25.00" }
        fields.wrappedValue = next
        Task { await extractAndApplyQuotes(raw: Self.sampleSlackOffers, value: next) }
    }

    private func extractAndApplyQuotes(raw: String, value: ArkhaiDraft) async {
        var prepared = value
        if prepared.countValue == nil { prepared.count = "1" }
        if prepared.hoursValue == nil { prepared.hours = "4" }
        if prepared.limit == nil { prepared.ceiling = "25.00" }
        guard let ex = await store.extractAndScrub(rawInput: raw, gpu: prepared.gpu, count: prepared.countValue ?? 1, hours: prepared.hoursValue ?? 4) else { return }
        if !ex.canonicalQuotesText.isEmpty {
            let lineCount = ex.canonicalQuotesText.split(whereSeparator: \.isNewline).count
            var next = prepared
            next.quotes = ex.canonicalQuotesText
            fields.wrappedValue = next
            let matched = next.compare(at: Date()).filter { $0.reason == nil }
            let lowest = matched.compactMap(\.total).min().map { " · Lowest: \(ArkhaiDraft.usd($0)) total" } ?? ""
            let offerCount = ArkhaiDraft.plural(lineCount, singular: "offer")
            store.compareFeedback = ArkhaiInlineFeedback(
                text: "Compared \(offerCount) locally\(lowest) — see Offer Comparison below.",
                tone: .ready
            )
            scrollTo("arkhai-offer-comparison")
        } else if !ex.injectionFlagged && !ex.disclosureBlocked {
            store.compareFeedback = ArkhaiInlineFeedback(
                text: "No GPU offers found in that text. Include an hourly USD price like $3.15/hr, or load Example Offers.",
                tone: .attention,
                offerExampleFallback: true
            )
        }
    }

    @ViewBuilder
    private func deals(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote], now: Date) -> some View {
        let state = value.reviewState(in: rows)
        ArkhaiAlkahestDealsSection(
            store: store, deals: activeSnapshot?.deals ?? [], now: now,
            ephemeralSpecOverride: activeEphemeralSpec, fundingPlanOverride: activeFundingPlan,
            probeTextByDeal: $probeTextByDeal,
            onCopyText: { text, msg in
                Clipboard.copy(text)
                postNotice(msg, tone: .ready)
            },
            onNotice: { postNotice($0, tone: $1) }
        )
        Section("Selected Offer Review") {
            switch state {
            case .active(let sel):
                let refHeading = ArkhaiDraft.cleanDisplay(sel.reference).map { "\u{2068}\($0)\u{2069}" } ?? "Offer \(sel.id)"
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                    Text(verbatim: refHeading).fontWeight(.medium).textSelection(.enabled)
                } trailing: {
                    if let total = sel.total {
                        Text(verbatim: "\(ArkhaiDraft.usd(total)) total").font(.headline).monospacedDigit()
                    }
                }
                if sel.total != nil { arkhaiVerbatimNote(sel.detail, font: .callout) }
            case .excluded(let sel): arkhaiVerbatimNote("Offer \(sel.id) excluded · \(sel.reason ?? "")", font: .callout)
            case .orphaned(let id): arkhaiVerbatimNote("Saved offer \(id) no longer matches your quotes.", font: .callout)
            case .none: arkhaiVerbatimNote("Select an eligible offer in Market to review or start an escrow.", font: .callout)
            }
            TMFlowLayout(spacing: 8) {
                if case .active(let sel) = state, sel.rateCents != nil {
                    Button("Start Escrow") { Task { await store.stageDeal(quote: sel, draft: value) } }.buttonStyle(.cloakProminent).controlSize(.small)
                }
                if case .active = state, value.limit != nil { Button("Prepare Review Brief") { fields.tab.wrappedValue = .agents }.buttonStyle(.cloakPush).controlSize(.small) }
                if state != .none {
                    Button("Clear Review") {
                        fields.review.wrappedValue = nil
                        postNotice("Review cleared.", tone: .off)
                    }.buttonStyle(.cloakPush).controlSize(.small)
                }
                Button("Open Market") { fields.tab.wrappedValue = .market }.buttonStyle(.cloakPush).controlSize(.small)
            }
        }
    }

    @ViewBuilder
    private func sell(_ value: ArkhaiDraft) -> some View {
        Section("Estimate Earnings") {
            TextField("Hourly rate (USD)", text: fields.floor, prompt: placeholder("4.25")).monospacedDigit()
            TextField("Hours", text: fields.sellHours, prompt: placeholder("24")).monospacedDigit()
            if let gross = value.gross {
                Text(verbatim: "\(gross) gross before fees").font(.title3.weight(.semibold)).monospacedDigit().fixedSize(horizontal: false, vertical: true)
            } else {
                arkhaiVerbatimNote("Enter an hourly price and 1–9,999 hours to estimate gross revenue.", font: .callout)
            }
            arkhaiVerbatimNote("Estimate only — does not reserve capacity or publish a listing.", font: .caption)
        }
        Section("Other Compute Rails") {
            arkhaiVerbatimNote("Earn with idle Mac capacity across Cloak’s other rails without exposing private keys.", font: .callout)
            TMFlowLayout(spacing: 8) {
                CalmStatusLabel("Arkhai · Estimate", .off, symbol: "server.rack")
                CalmStatusLabel(parent.darkbloomRunning ? "Darkbloom · Serving" : "Darkbloom · Idle", parent.darkbloomRunning ? .ready : .off, symbol: "bolt.fill")
                CalmStatusLabel(parent.antseedRunning ? "Antseed · Active" : "Antseed · Idle", parent.antseedRunning ? .ready : .off, symbol: "network")
            }
            if let openTab = parent.onOpenWorkTab {
                TMFlowLayout(spacing: 8) {
                    Button("Open Darkbloom") { openTab(.darkbloom) }.buttonStyle(.cloakPush).controlSize(.small)
                    Button("Open Antseed") { openTab(.antseed) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
    }

    @ViewBuilder
    private func agents(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote], now: Date) -> some View {
        ArkhaiAgentsFabricSection(
            store: store,
            doorPort: parent.settings.doorPort,
            now: now,
            proposals: activeSnapshot?.proposals ?? [],
            actionGraph: activeSnapshot?.actionGraph,
            bountyMarginOverride: activeBountyMargin,
            bountyPayoutUSD: $bountyPayoutUSD,
            bountyComputeUSD: $bountyComputeUSD,
            onNotice: { postNotice($0, tone: $1) },
            onNavigateSphere: parent.onNavigateSphere,
            onOpenWorkTab: parent.onOpenWorkTab,
            door: parent.door
        )
        Section("Local Chat Review Brief") {
            switch value.reviewState(in: rows) {
            case .active(let sel): arkhaiVerbatimNote("Offer \(sel.id) selected · Review only, no agreement or payment", font: .callout)
            case .excluded(let sel): arkhaiVerbatimNote("Offer \(sel.id) excluded. \(sel.reason ?? "")", font: .callout)
            case .orphaned(let id): arkhaiVerbatimNote("Saved offer \(id) is missing and excluded.", font: .callout)
            case .none where !rows.isEmpty && rows.allSatisfy({ $0.reason != nil }):
                arkhaiVerbatimNote("All pasted offers were excluded; only request terms enter this brief.", font: .callout)
            case .none: EmptyView()
            }
            if let brief = value.brief(rows) {
                Text(verbatim: brief).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                arkhaiVerbatimNote("Only matching terms enter the brief. Provider names stay local and open in a fresh Local Chat draft.", font: .caption)
                TMFlowLayout(spacing: 8) {
                    Button("Draft in Local Chat") {
                        if let current = checkedBrief(brief) {
                            parent.openChat(current) { postNotice("Local Chat couldn’t open. Copy the brief instead.", tone: .blocked) }
                        }
                    }.buttonStyle(.cloakProminent).controlSize(.small)
                    Button {
                        guard let current = checkedBrief(brief) else { return }
                        Clipboard.copy(current)
                        briefCopiedAt = .now
                        AccessibilityNotification.Announcement("Copied").post()
                    } label: {
                        Label(briefCopiedAt == nil ? "Copy Brief" : "Copied", systemImage: briefCopiedAt == nil ? "doc.on.doc" : "checkmark")
                    }.buttonStyle(.cloakPush).controlSize(.small)
                    if !parent.chatAvailable { Button("Open Chat") { AppDelegate.current?.showChat() }.buttonStyle(.cloakPush).controlSize(.small) }
                }
            } else {
                arkhaiVerbatimNote("Fill in your GPU request in Market to generate a review brief.", font: .callout)
            }
        }
    }

    private func nextActionGuide(_ value: ArkhaiDraft, rows: [ArkhaiDraft.Quote], now: Date) -> ArkhaiNextAction? {
        let deals = activeSnapshot?.deals ?? []
        let states = deals.map { deal in
            ArkhaiDealActionState.evaluate(
                stage: deal.stage,
                isLive: deal.isLive,
                broadcastStatus: deal.broadcastStatus,
                escrowUid: deal.escrowUid,
                reclaimDeadlineUtc: deal.reclaimDeadlineUtc,
                now: now
            )
        }
        let liveProps = (activeSnapshot?.proposals ?? []).filter { prop in
            prop.status == "pendingOwnerApproval"
                && !ArkhaiDraft.isDeadlineExpired(prop.reclaimDeadlineUtc, at: now)
        }.count
        let postureOk = parent.settings.effectiveSecurityProfile == .privateCloud
            && !parent.settings.offlineSessionEnforced
        let liveMode = activeSnapshot?.config?.liveMode ?? store.liveModeEnabled
        let net = activeSnapshot?.config?.network ?? store.selectedNetwork
        let matchingWallet = activeWalletStatus?.network == net ? activeWalletStatus : nil
        return ArkhaiDraft.nextAction(
            liveMode: liveMode,
            network: net,
            postureAllowed: postureOk,
            walletTermsAccepted: parent.settings.walletTermsAccepted,
            hasWallet: activeWalletAddress != nil,
            walletChecked: matchingWallet != nil,
            hasMinGas: matchingWallet?.hasMinimumGas ?? false,
            usdcMicro: matchingWallet?.usdcBalanceMicro ?? 0,
            dealStates: states,
            pendingLiveProposals: liveProps,
            hasQuotes: rows.contains(where: { $0.reason == nil })
        )
    }

    private func runNextAction(_ kind: ArkhaiNextAction.Kind, value: ArkhaiDraft) {
        switch kind {
        case .reviewWalletTerms: showWalletTermsSheet = true
        case .createWallet: Task { await store.createArkhaiWallet() }
        case .openPrivacySettings: AppDelegate.current?.showSettings(on: .general)
        case .switchToMainnet: Task { await store.updateConfig(network: "ethereumMainnet") }
        case .checkBalances: Task { await store.refreshWalletStatus() }
        case .fundWallet:
            if let addr = activeWalletAddress {
                Clipboard.copy(addr)
                walletAddrCopiedAt = .now
                let netTitle = ArkhaiStore.networkTitle(store.selectedNetwork)
                postNotice("Arkhai Wallet address copied — fund with USDC + ETH on \(netTitle).", tone: .ready)
            }
        case .checkPendingTx, .reclaimDeal, .verifyHardware, .lockDeal: fields.tab.wrappedValue = .deals
        case .reviewProposals: fields.tab.wrappedValue = .agents
        case .compareOffers:
            fields.tab.wrappedValue = .market
            if value.quotes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { loadAndCompareSample(value) }
            else { scrollTo("arkhai-offer-comparison") }
        case .none: break
        }
    }

    private func liveLockReadiness(
        for deal: AlkahestDealDTO,
        actionKind: String = "lock"
    ) -> (reason: String, label: String, action: () -> Void)? {
        guard deal.isLive else { return nil }
        let isReclaim = actionKind == "reclaim"
        if !parent.settings.walletTermsAccepted {
            return (
                "Accept Wallet Terms before signing live on-chain escrow.",
                "Review Wallet Terms…",
                {
                    store.closeSigningSheet()
                    showWalletTermsSheet = true
                }
            )
        }
        if parent.settings.effectiveSecurityProfile != .privateCloud || parent.settings.offlineSessionEnforced {
            return (
                "Live escrow uses direct HTTPS in Private Cloud with Offline Session off.",
                "Open Privacy Settings",
                { AppDelegate.current?.showSettings(on: .general) }
            )
        }
        let dealNet = deal.network ?? store.selectedNetwork
        let netTitle = ArkhaiStore.networkTitle(dealNet)
        if !ArkhaiStore.liveEscrowSupported(for: dealNet) {
            return (
                "Alkahest escrow is not live on \(netTitle) yet.",
                "Switch to Ethereum Mainnet",
                { Task { await store.updateConfig(network: "ethereumMainnet") } }
            )
        }
        if activeWalletAddress == nil {
            return (
                "Create your dedicated Arkhai Wallet before signing live escrow.",
                "Create Arkhai Wallet",
                { Task { await store.createArkhaiWallet() } }
            )
        }
        guard let ws = activeWalletStatus, ws.network == dealNet else {
            return (
                "Check Arkhai Wallet balances on \(netTitle) before signing.",
                "Check \(netTitle) Balances",
                {
                    Task {
                        if store.selectedNetwork != dealNet {
                            await store.updateConfig(network: dealNet)
                        }
                        await store.refreshWalletStatus()
                    }
                }
            )
        }
        let (needMicro, overflow) = deal.totalCents.multipliedReportingOverflow(by: 10_000)
        let needUsdc = !isReclaim && (overflow || ws.usdcBalanceMicro < needMicro)
        if !ws.hasMinimumGas || needUsdc {
            let needText = ArkhaiDraft.usdc(Int(clamping: deal.totalCents))
            let msg = !ws.hasMinimumGas
                ? "Insufficient ETH gas on \(netTitle) (have \(ws.ethBalanceDisplay))."
                : "Need \(needText) on \(netTitle) (have \(ws.usdcBalanceDisplay))."
            return (
                msg,
                "Copy Address to Fund",
                {
                    guard let addr = activeWalletAddress else { return }
                    Clipboard.copy(addr)
                    postNotice("Arkhai Wallet address copied.", tone: .ready)
                }
            )
        }
        return nil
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
