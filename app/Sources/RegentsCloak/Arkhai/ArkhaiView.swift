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
    @State private var listingsLimit = 20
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
    @State private var registryUrlInput = ""
    @State private var registryReadKey = ""
    @State private var customRpcInput = ""
    @State private var lastSyncedRegistryUrl = ""
    @State private var lastSyncedCustomRpcUrl = ""
    @State private var lastReconciledDeadlineCount = 0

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
        let activeDealDeadlines = (activeSnapshot?.deals ?? [])
            .filter { ["escrowLocked", "arbiterCheck"].contains($0.stage) && (!$0.isLive || $0.broadcastStatus == "confirmed" || $0.escrowUid != nil) }
            .compactMap(\.reclaimDeadlineUtc)
        let scheduleDates: [Date] = parent.isVisible
            ? Array(Set([Date.now] + value.upcomingExpiries(after: .now) + ArkhaiDraft.upcomingDealDeadlines(from: activeDealDeadlines, after: .now))).sorted()
            : []
        VStack(alignment: .leading, spacing: 0) {
            header(value)
            Divider()
            TimelineView(.explicit(scheduleDates)) { context in
                let _ = clockEpoch
                let now = max(context.date, Date.now)
                let rows = value.compare(at: now)
                let expiredActiveDeals = activeDealDeadlines.filter {
                    ArkhaiDraft.upcomingDealDeadlines(from: [$0], after: now).isEmpty
                }.count
                Form {
                    if let notice { InlineNoticeBanner(notice.text, tone: notice.tone, onDismiss: { self.notice = nil }) }
                    if let err = store.errorMessage { InlineNoticeBanner(err, tone: .blocked, symbol: "xmark.octagon.fill", onDismiss: { store.errorMessage = nil }) }
                    else if let msg = store.statusMessage, !msg.isEmpty { InlineNoticeBanner(msg, tone: .ready, symbol: "checkmark.shield.fill", onDismiss: { store.statusMessage = nil }) }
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
                .onChange(of: expiredActiveDeals) { _, count in
                    guard count > 0, count != lastReconciledDeadlineCount else { return }
                    lastReconciledDeadlineCount = count
                    Task { await store.refresh() }
                }
            }
        }
        .sheet(item: $store.signingDeal) { deal in
            ArkhaiEscrowSheet(
                deal: deal, isBusy: store.isSubmittingEscrow, errorMessage: store.errorMessage,
                onApproveStepA: { Task { await store.approveStepA(deal: deal) } },
                onAuthenticateStepB: {
                    Task {
                        await store.authenticateAndApproveStepB(deal: deal)
                        if store.signingDeal == nil && store.errorMessage == nil {
                            fields.tab.wrappedValue = .deals
                        }
                    }
                },
                onClose: { store.signingDeal = nil }
            )
            .applyBreakUILayoutDirection()
        }
        .task(id: [parent.settings.effectiveSecurityProfile.rawValue, "\(parent.settings.offlineSessionEnforced)", parent.supervisor?.torSocket ?? ""]) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if resolvedOverride != nil { return }
            #endif
            store.handleEnvironmentChange(profile: parent.settings.effectiveSecurityProfile, offline: parent.settings.offlineSessionEnforced)
            await store.refresh()
            let savedReg = store.snapshot?.config?.registryUrl ?? ""
            if registryUrlInput == lastSyncedRegistryUrl {
                registryUrlInput = savedReg
                lastSyncedRegistryUrl = savedReg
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
                            StatusPill(isLive ? "Live · \(netTitle)" : "Simulation", isLive ? .working : .off, symbol: isLive ? "network" : "shield")
                            if let snap, snap.activeDealCount > 0 { StatusPill("\(ArkhaiDraft.grouped(snap.activeDealCount)) active", .working, symbol: "server.rack") }
                            if let snap, snap.reclaimableDealCount > 0 { StatusPill("\(ArkhaiDraft.grouped(snap.reclaimableDealCount)) reclaimable", .attention, symbol: "arrow.uturn.backward.circle") }
                            if let snap, snap.pendingProposalCount > 0 { StatusPill(ArkhaiDraft.plural(snap.pendingProposalCount, singular: "proposal"), .attention, symbol: "sparkles") }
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
            Section("Custom RPC (Optional)") {
                TextField("HTTPS RPC URL", text: $customRpcInput, prompt: placeholder("https://sepolia.base.org"))
                Button("Save RPC") {
                    Task {
                        await store.updateConfig(customRpcUrl: customRpcInput)
                        if store.errorMessage == nil { lastSyncedCustomRpcUrl = customRpcInput.trimmingCharacters(in: .whitespacesAndNewlines) }
                    }
                }
                    .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
            }
            Section("Resources") {
                TMFlowLayout(spacing: 8) {
                    if let url = URL(string: "https://regents.sh/cloak/guides/arkhai-scm"), let openURL = parent.onExternalURL {
                        Button { openURL(url) } label: {
                            Label("Arkhai SCM Guide", systemImage: "book")
                        }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                    if let url = URL(string: "https://arkhai.io"), let openURL = parent.onExternalURL {
                        Button { openURL(url) } label: {
                            Label("arkhai.io", systemImage: "arrow.up.right")
                        }.buttonStyle(.cloakPush).controlSize(.small)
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
            Picker("Mode", selection: Binding(
                get: { liveMode },
                set: { next in
                    Task {
                        await store.updateConfig(liveMode: next)
                        if next && parent.settings.effectiveSecurityProfile == .privateCloud && !parent.settings.offlineSessionEnforced && store.activeWalletAddress != nil {
                            await store.refreshWalletStatus()
                        }
                    }
                }
            )) {
                Text(verbatim: "Simulation (No Funds)").tag(false)
                Text(verbatim: "Live On-Chain").tag(true)
            }
            Picker("Network", selection: Binding(
                get: { activeNet },
                set: { next in
                    Task {
                        await store.updateConfig(network: next)
                        if store.liveModeEnabled && parent.settings.effectiveSecurityProfile == .privateCloud && !parent.settings.offlineSessionEnforced && store.activeWalletAddress != nil {
                            await store.refreshWalletStatus()
                        }
                    }
                }
            )) {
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
                        StatusPill("\(label) · \(addr.prefix(6))…\(addr.suffix(4))", .ready, symbol: "wallet.bifold")
                    } else {
                        arkhaiVerbatimNote("No EVM wallet set up yet.", font: .callout)
                    }
                    if let ws = activeWalletStatus {
                        StatusPill(ws.usdcBalanceDisplay, .ready, symbol: "dollarsign.circle", truncatable: false)
                        StatusPill(ws.ethBalanceDisplay, ws.hasMinimumGas ? .off : .attention, symbol: "fuelpump", truncatable: false)
                    }
                }
            } trailing: {
                if activeWalletAddress != nil {
                    Button { Task { await store.refreshWalletStatus() } } label: {
                        Label("Refresh", systemImage: "arrow.clockwise")
                    }.buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                } else if let onNavigateSphere = parent.onNavigateSphere {
                    Button("Open Private Funds") { onNavigateSphere(.privateFunds) }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }

        Section("Mac vs. Arkhai") {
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
                    if next.ceiling.isEmpty { next.ceiling = "25.00" }
                    fields.wrappedValue = next
                    postNotice("Applied \(ArkhaiDraft.grouped(count)) × \(gpu.rawValue) to your request.", tone: .ready)
                }
            )
        }

        Section("Compare Offers") {
            Picker("GPU", selection: fields.gpu) {
                ForEach(ArkhaiDraft.GPU.allCases, id: \.self) { Text(verbatim: $0.rawValue).tag($0) }
            }
            TextField("GPU count", text: fields.count, prompt: placeholder("1")).monospacedDigit()
            TextField("Hours", text: fields.hours, prompt: placeholder("4")).monospacedDigit()
            TextField("Budget limit (USD)", text: fields.ceiling, prompt: placeholder("25.00")).monospacedDigit()
            ArkhaiSmartExtractSection(
                rawPaste: $rawSmartPaste, extraction: store.lastExtraction, isBusy: store.isBusy,
                onApplyDuration: { hrs in
                    var next = value
                    next.hours = "\(hrs)"
                    fields.wrappedValue = next
                },
                onExtractAndScrub: { Task { await extractAndApplyQuotes(raw: rawSmartPaste, value: value) } },
                onLoadAndCompareSample: {
                    rawSmartPaste = Self.sampleSlackOffers
                    var next = value
                    next.gpu = .H200
                    next.count = "1"
                    next.hours = "4"
                    if next.ceiling.isEmpty { next.ceiling = "25.00" }
                    fields.wrappedValue = next
                    Task { await extractAndApplyQuotes(raw: Self.sampleSlackOffers, value: next) }
                }
            )
            DisclosureGroup("Connect Live Registry", isExpanded: $showRegistry) {
                VStack(alignment: .leading, spacing: 8) {
                    TextField("Registry HTTPS URL", text: $registryUrlInput, prompt: placeholder("https://registry.example.org"))
                    SecureField("Read API key (optional, never saved)", text: $registryReadKey)
                    Button("Fetch Listings") {
                        Task {
                            if !registryUrlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                await store.updateConfig(registryUrl: registryUrlInput)
                                if store.errorMessage == nil { lastSyncedRegistryUrl = registryUrlInput.trimmingCharacters(in: .whitespacesAndNewlines) }
                            }
                            await store.fetchLiveListings(registryUrl: registryUrlInput, readApiKey: registryReadKey, hours: value.hoursValue ?? 4, forceRefresh: true)
                        }
                    }.buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy || registryUrlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if let book = activeLiveOrderbook {
                        if let desc = book.descriptor {
                            let regName = ArkhaiDraft.cleanDisplay(desc.name) ?? ArkhaiDraft.cleanDisplay(desc.registryUrl) ?? "SCM Registry"
                            arkhaiVerbatimNote("\u{2068}\(regName)\u{2069} · \(ArkhaiDraft.plural(book.listings.count, singular: "open listing"))", font: .caption)
                        }
                        if book.listings.isEmpty {
                            arkhaiVerbatimNote("No open GPU listings found on this registry.", font: .callout)
                        } else {
                            let visibleListings = Array(book.listings.prefix(listingsLimit))
                            ForEach(visibleListings) { item in
                                let itemRef = ArkhaiDraft.cleanDisplay(item.reference) ?? "Provider"
                                VStack(alignment: .leading, spacing: 5) {
                                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                                        TMFlowLayout(spacing: 6) {
                                            Text(verbatim: "\u{2068}\(itemRef)\u{2069} · \(ArkhaiDraft.grouped(Int(item.gpuCount))) × \(item.gpu)")
                                                .font(.callout.weight(.semibold)).monospacedDigit().lineLimit(3)
                                                .fixedSize(horizontal: false, vertical: true)
                                            if item.alkahestSupported { StatusPill("Alkahest Escrow", .ready, symbol: "checkmark.shield") }
                                        }
                                    } trailing: {
                                        Text(verbatim: "\(ArkhaiDraft.usd(Int(clamping: item.hourlyVmCents)))/hr")
                                            .font(.callout.weight(.semibold)).monospacedDigit().fixedSize()
                                    }
                                    TMFlowLayout(spacing: 8) {
                                        Button("Start Escrow") {
                                            Task {
                                                let live = store.liveModeEnabled && ArkhaiStore.liveEscrowSupported(for: store.selectedNetwork)
                                                await store.stageDeal(
                                                    reference: item.reference, gpu: item.gpu, count: Int(item.gpuCount),
                                                    hours: min(value.hoursValue ?? 4, Int(item.maxHours)),
                                                    hourlyVmCents: Int(clamping: item.hourlyVmCents), feesCents: Int(clamping: item.feesCents),
                                                    liveBroadcast: live
                                                )
                                            }
                                        }.buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                                        Button("Compare") {
                                            var next = value
                                            let existing = next.quotes.split(whereSeparator: \.isNewline).map(String.init).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
                                            next.quotes = (existing.prefix(2) + [item.canonicalQuoteLine]).joined(separator: "\n")
                                            fields.wrappedValue = next
                                            postNotice("Added \(itemRef) to comparison.", tone: .ready)
                                        }.buttonStyle(.cloakPush).controlSize(.small)
                                    }
                                }.padding(.vertical, 3)
                            }
                            arkhaiPagedRow(shown: visibleListings.count, total: book.listings.count, limit: $listingsLimit, singular: "listing")
                        }
                    }
                }.padding(.top, 4)
            }.font(.callout)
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
            if let issue = value.requestIssue {
                arkhaiVerbatimNote(issue, font: .caption)
            } else {
                Button("Prepare Review Brief") { fields.tab.wrappedValue = .agents }.buttonStyle(.cloakPush).controlSize(.small)
            }
        }

        if !rows.isEmpty {
            Section("Offer Comparison") {
                arkhaiVerbatimNote("Sorted by all-in total. Delivered hardware is verified after escrow locks.", font: .caption)
                ForEach(rows) { row in
                    ArkhaiOfferComparisonCard(
                        row: row, budgetLimitCents: value.limit, isSelected: value.review == row.id, now: now,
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
        }
    }

    private func extractAndApplyQuotes(raw: String, value: ArkhaiDraft) async {
        guard let ex = await store.extractAndScrub(rawInput: raw, gpu: value.gpu, count: value.countValue ?? 1, hours: value.hoursValue ?? 4) else { return }
        if !ex.canonicalQuotesText.isEmpty {
            let lineCount = ex.canonicalQuotesText.split(whereSeparator: \.isNewline).count
            var next = value
            next.quotes = ex.canonicalQuotesText
            fields.wrappedValue = next
            postNotice("Compared \(ArkhaiDraft.plural(lineCount, singular: "offer")) locally.", tone: .ready)
        } else if !ex.injectionFlagged && !ex.disclosureBlocked {
            postNotice("No GPU offers found. Include an hourly USD price such as $3.15/hr.", tone: .attention)
        }
    }

    @ViewBuilder
    private func deals(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote]) -> some View {
        let state = value.reviewState(in: rows)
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
                StatusPill("Arkhai · Estimate", .off, symbol: "server.rack")
                StatusPill(parent.darkbloomRunning ? "Darkbloom · Serving" : "Darkbloom · Idle", parent.darkbloomRunning ? .ready : .off, symbol: "bolt.fill")
                StatusPill(parent.antseedRunning ? "Antseed · Active" : "Antseed · Idle", parent.antseedRunning ? .ready : .off, symbol: "network")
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
