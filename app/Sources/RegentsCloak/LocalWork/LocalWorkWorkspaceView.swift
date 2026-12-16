import AppKit
import CloakAntseed
import CloakChat
import CloakControl
#if DARKBLOOM
import CloakDarkbloom
#endif
import CloakDoor
import CloakFFI
import CloakSupervisor
import SwiftUI
/// Top-level Work sphere: collapsible enabled-integrations sidebar + Catalog Gallery overview.
struct LocalWorkWorkspaceView: View {
    let settings: AppSettings, supervisor: Supervisor, door: Door; @Bindable var selection: MainWindowSelection
    @State private var visa = VisaWorkspace()
    @State private var imd = IMDStore()
    @State private var poidh: PoidhStore
    @State private var yukon = YukonStore()
    @State private var antseedNavByProject: [UUID?: AntseedView.Navigation] = [:]
    @State private var taskmarket: TaskmarketStore
    @State private var sidebarOpen = true
    @State private var confirmExternalURL: URL?
    @ScaledMetric(relativeTo: .body) private var sidebarWidth: CGFloat = 196
    let antseed: @MainActor () -> AntseedMode
    let openNotebook: @MainActor (String) -> Void
    #if DARKBLOOM
    let darkbloom: @MainActor () -> DarkbloomMode
    init(
        settings: AppSettings,
        supervisor: Supervisor,
        door: Door,
        selection: MainWindowSelection,
        antseed: @escaping @MainActor () -> AntseedMode,
        darkbloom: @escaping @MainActor () -> DarkbloomMode,
        openNotebook: @escaping @MainActor (String) -> Void = { _ in }
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.door = door
        self.selection = selection
        self.antseed = antseed
        self.darkbloom = darkbloom
        self.openNotebook = openNotebook
        _poidh = State(initialValue: PoidhStore(saves: selection.poidhSaves))
        _taskmarket = State(initialValue: TaskmarketStore(settings: settings, supervisor: supervisor))
    }
    #else
    init(
        settings: AppSettings,
        supervisor: Supervisor,
        door: Door,
        selection: MainWindowSelection,
        antseed: @escaping @MainActor () -> AntseedMode,
        openNotebook: @escaping @MainActor (String) -> Void = { _ in }
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.door = door
        self.selection = selection
        self.antseed = antseed
        self.openNotebook = openNotebook
        _poidh = State(initialValue: PoidhStore(saves: selection.poidhSaves))
        _taskmarket = State(initialValue: TaskmarketStore(settings: settings, supervisor: supervisor))
    }
    #endif

    private var activeAntseed: AntseedMode? { AppDelegate.current?.madeAntseedMode }
    private var antseedRunning: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = BreakUIStore.shared.workShellOverride { return ov.antseedRunning }
        #endif
        guard let seed = activeAntseed else { return false }
        return seed.servingActive || seed.colony.active
    }
    private var activeMalibu: MalibuStore? { AppDelegate.current?.madeMalibuStore }
    private var malibuRunning: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = BreakUIStore.shared.workShellOverride { return ov.malibuRunning }
        #endif
        return activeMalibu?.hostDaemonRunning == true
    }
    #if DARKBLOOM
    private var activeDarkbloom: DarkbloomMode? { AppDelegate.current?.madeDarkbloomMode }
    private var darkbloomRunning: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = BreakUIStore.shared.workShellOverride { return ov.darkbloomRunning }
        #endif
        guard let db = activeDarkbloom else { return false }
        return db.state == .serving || db.state == .loading || db.state == .connecting
    }
    #else
    private var darkbloomRunning: Bool { false }
    #endif

    var body: some View {
        let isVisible = selection.sphere == .localWork
        let stopAntseed: (() -> Void)? = antseedRunning ? {
            if let seed = activeAntseed { Task { await seed.stopServing() } }
        } : nil
        #if DARKBLOOM
        let stopDarkbloom: (() -> Void)? = darkbloomRunning ? { activeDarkbloom?.stop() } : nil
        #else
        let stopDarkbloom: (() -> Void)? = nil
        #endif

        GeometryReader { geo in
            let canShowSidebar = geo.size.width >= 900, showSidebar = sidebarOpen && canShowSidebar
            HStack(spacing: 0) {
                if showSidebar {
                    LocalWorkSidebar(
                        settings: settings,
                        selection: $selection.localWorkTab,
                        darkbloomRunning: darkbloomRunning,
                        antseedRunning: antseedRunning,
                        malibuRunning: malibuRunning
                    )
                    .frame(width: min(sidebarWidth, 280))
                    .background(.bar)
                    Divider()
                }
                VStack(spacing: 0) {
                    LocalWorkHeaderBar(
                        selection: $selection.localWorkTab,
                        sidebarOpen: $sidebarOpen,
                        canToggleSidebar: canShowSidebar,
                        showCompactPicker: !showSidebar,
                        stopDarkbloom: stopDarkbloom,
                        stopAntseed: stopAntseed
                    )
                    workContent(isVisible: isVisible)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .onChange(of: selection.localWorkTab) { _, next in
            #if DARKBLOOM
            if selection.sphere == .localWork {
                if next == .darkbloom { darkbloom().open() } else { activeDarkbloom?.close() }
            }
            #endif
        }
        .onChange(of: selection.sphere == .localWork) { _, visible in
            if visible { activeAntseed?.reapIfNeeded() }
        }
        .onChange(of: settings.projectProfiles.map(\.id)) { _, ids in
            let keep = Set(ids)
            antseedNavByProject = antseedNavByProject.filter { $0.key == nil || keep.contains($0.key!) }
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
    }

    @ViewBuilder
    private func workContent(isVisible: Bool) -> some View {
        switch selection.localWorkTab {
        case .overview:
            WorkCatalogGalleryView(
                settings: settings,
                darkbloomRunning: darkbloomRunning,
                antseedRunning: antseedRunning,
                malibuRunning: malibuRunning,
                onOpen: { selection.localWorkTab = $0 },
                onExternalURL: { confirmExternalURL = $0 }
            )
        case .malibu:
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            let resolvedMalibu = BreakUIStore.shared.malibuStore ?? AppDelegate.current?.malibuStore
            #else
            let resolvedMalibu = AppDelegate.current?.malibuStore
            #endif
            if let store = resolvedMalibu {
                MalibuWorkspaceView(
                    settings: settings,
                    store: store,
                    isVisible: isVisible,
                    onExternalURL: { confirmExternalURL = $0 },
                    onOpenCloudSettings: {
                        AppDelegate.current?.settingsSelection.cloudProvider = .malibu
                        AppDelegate.current?.showMain(
                            sphere: .cloudAndCredits,
                            returnTo: .init(sphere: .localWork, localWorkTabRaw: LocalWorkTab.malibu.rawValue, label: "Malibu")
                        )
                    }
                )
            }
        case .antseed:
            if isVisible {
                let navBinding = Binding(
                    get: { antseedNavByProject[settings.activeProjectProfileID] ?? AntseedView.Navigation() },
                    set: { antseedNavByProject[settings.activeProjectProfileID] = $0 }
                )
                #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                let shownSeed = BreakUIStore.shared.antseedMode ?? antseed()
                AntseedView(mode: shownSeed, settings: settings, navigation: navBinding)
                #else
                AntseedView(mode: antseed(), settings: settings, navigation: navBinding)
                #endif
            }
        case .darkbloom:
            #if DARKBLOOM
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            DarkbloomView(mode: BreakUIStore.shared.darkbloomMode ?? darkbloom(), settings: settings, embedded: true, isVisible: isVisible)
            #else
            DarkbloomView(mode: darkbloom(), settings: settings, embedded: true, isVisible: isVisible)
            #endif
            #else
            ContentUnavailableView("Darkbloom Unavailable", systemImage: "bolt.slash", description: Text("This build does not include the Darkbloom Earn runtime."))
            #endif
        case .taskmarket:
            TaskmarketView(
                settings: settings,
                supervisor: supervisor,
                store: taskmarket,
                onExternalURL: { confirmExternalURL = $0 },
                openVisa: { task in
                    visa.show(task, project: settings.activeProjectProfileID)
                    selection.localWorkTab = .visa
                }
            )
        case .visa:
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive {
                VisaBreakPreview(settings: settings, mode: BreakUIStore.shared.mode)
                    .id(BreakUIStore.shared.mode)
                    .id(settings.activeProjectProfileID)
            } else {
                visaTab(isVisible: isVisible)
            }
            #else
            visaTab(isVisible: isVisible)
            #endif
        case .poidh:
            let liveSettings = settings
            let liveSupervisor = supervisor
            let liveSelection = selection
            let readLivePoidhContext: @MainActor () -> PoidhLiveAuthContext = {
                let liveVisible = liveSelection.sphere == .localWork && liveSelection.localWorkTab == .poidh
                let liveRoute = IMDConnection.route(
                    visible: liveVisible,
                    offline: liveSettings.offlineSessionEnforced,
                    allowed: liveSettings.effectiveSecurityProfile.allowsCloudIntegrations,
                    requireTor: liveSettings.tokenTor,
                    socket: liveSupervisor.torSocket,
                    service: "POIDH"
                )
                let liveProject = liveSettings.activeProjectProfile
                let liveTerms = ProjectProfileResolver
                    .mergedPrivateTermsRaw(active: liveProject, globalTermsRaw: liveSettings.doorPrivateTerms)
                    .split { $0 == "," || $0 == "\n" || $0 == "\r" || $0 == ";" }
                    .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .filter { $0.count >= 2 }
                let livePolicy = PoidhPolicyContext(
                    dataDir: Launch.layout.support.path,
                    securityProfile: liveSettings.effectiveSecurityProfile,
                    offlineSessionEnforced: liveSettings.offlineSessionEnforced,
                    preferTor: liveSettings.tokenTor,
                    torSocksProxy: liveSupervisor.torSocket,
                    privateTerms: liveTerms,
                    approvedFolders: ProjectProfileResolver.effectiveApprovedFolders(active: liveProject, globalFolders: liveSettings.localApprovedFolders),
                    useMemory: liveSettings.localUseMemory,
                    syncHermesMemory: liveSettings.localSyncHermesMemory,
                    projectName: liveProject?.name,
                    projectNotes: liveProject?.localNotes
                )
                return PoidhLiveAuthContext(connection: liveRoute, policy: livePolicy)
            }
            let initialPoidhContext = readLivePoidhContext()
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            let resolvedPoidh = BreakUIStore.shared.poidhStore ?? poidh
            #else
            let resolvedPoidh = poidh
            #endif
            PoidhWorkspaceView(
                store: resolvedPoidh,
                projectID: settings.activeProjectProfileID,
                connection: initialPoidhContext.connection,
                policy: initialPoidhContext.policy,
                readLiveContext: readLivePoidhContext,
                chatAvailable: chatAvailable,
                onExternalURL: { confirmExternalURL = $0 },
                onOpenPrivateFunds: {
                    AppDelegate.current?.showShieldedWallet(rail: .privacyPools)
                }
            ) { id, brief, attachmentURL in
                let label = "POIDH \(id.label)"
                if let brief, selection.sphere == .localWork {
                    let attachments = attachmentURL.map { [$0] } ?? []
                    AppDelegate.current?.openLocalChatWithDraft(brief, attachments: attachments)
                    selection.returnLink = .init(sphere: .localWork, localWorkTabRaw: LocalWorkTab.poidh.rawValue, label: label)
                } else {
                    selection.openChat(returnTo: .init(sphere: .localWork, localWorkTabRaw: LocalWorkTab.poidh.rawValue, label: label))
                }
            }
        case .imd:
            let route = IMDConnection.route(visible: isVisible, offline: settings.offlineSessionEnforced,
                allowed: settings.effectiveSecurityProfile.allowsCloudIntegrations, requireTor: settings.tokenTor, socket: supervisor.torSocket)
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            let resolvedIMD = BreakUIStore.shared.imdStore ?? imd
            #else
            let resolvedIMD = imd
            #endif
            IMDWorkspaceView(
                store: resolvedIMD,
                settings: settings,
                supervisor: supervisor,
                connection: route,
                chatAvailable: chatAvailable,
                onExternalURL: { confirmExternalURL = $0 }
            ) { draft in
                openDraft(draft, from: LocalWorkTab.imd.rawValue, tab: .imd)
            }
        case .arkhai:
            ArkhaiView(
                settings: settings,
                chatAvailable: chatAvailable,
                isVisible: isVisible,
                supervisor: supervisor,
                door: door,
                darkbloomRunning: darkbloomRunning,
                antseedRunning: antseedRunning,
                onExternalURL: { confirmExternalURL = $0 },
                onNavigateSphere: { selection.navigate(to: $0, returnTo: .init(sphere: .localWork, localWorkTabRaw: LocalWorkTab.arkhai.rawValue, label: LocalWorkTab.arkhai.rawValue)) },
                onOpenWorkTab: { selection.localWorkTab = $0 }
            ) { brief, onFailure in
                openDraft(brief, from: LocalWorkTab.arkhai.rawValue, tab: .arkhai, onFailure: onFailure)
            }
        case .bio:
            BioWorkspaceView(
                settings: settings,
                supervisor: supervisor,
                openNotebook: openNotebook,
                openDraft: chatAvailable ? { brief in openDraft(brief, from: LocalWorkTab.bio.rawValue, tab: .bio) } : nil,
                onExternalURL: { confirmExternalURL = $0 }
            )
        case .yukon:
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            let resolvedYukon = BreakUIStore.shared.yukonStore ?? yukon
            #else
            let resolvedYukon = yukon
            #endif
            YukonView(
                store: resolvedYukon,
                settings: settings,
                supervisor: supervisor,
                door: door,
                visible: isVisible,
                chatAvailable: chatAvailable,
                openDraft: { brief in openDraft(brief, from: LocalWorkTab.yukon.rawValue, tab: .yukon) },
                onExternalURL: { confirmExternalURL = $0 }
            )
        case .pearl:
            PearlWorkspaceView(settings: settings, supervisor: supervisor)
        }
    }

    private func visaTab(isVisible: Bool) -> some View {
        VisaTab(
            settings: settings,
            workspace: visa,
            isVisible: isVisible,
            compose: chatAvailable ? { text in
                openDraft(text, from: LocalWorkTab.visa.rawValue, tab: .visa)
            } : nil,
            previews: (taskmarket.browseResult?.tasks ?? []) + taskmarket.highlightedTasks,
            openTaskmarket: { selection.localWorkTab = .taskmarket },
            onExternalURL: { confirmExternalURL = $0 }
        )
    }

    private var chatAvailable: Bool { AppDelegate.current?.conversations.isOpen == true }

    private func openDraft(_ text: String, from label: String, tab: LocalWorkTab? = nil, onFailure: (() -> Void)? = nil) {
        AppDelegate.current?.openLocalChatWithDraft(text, onFailure: onFailure)
        selection.returnLink = .init(sphere: .localWork, localWorkTabRaw: (tab ?? selection.localWorkTab).rawValue, label: label)
    }
}

private struct LocalWorkSidebar: View {
    let settings: AppSettings
    @Binding var selection: LocalWorkTab
    let darkbloomRunning: Bool
    let antseedRunning: Bool
    let malibuRunning: Bool
    @State private var showAllApps = true
    @State private var proposals = UnifiedAgentProposalsStore.shared
    @ScaledMetric(relativeTo: .callout) private var iconWidth: CGFloat = 16

    private func isLive(_ tab: LocalWorkTab) -> Bool {
        (tab == .darkbloom && darkbloomRunning)
            || (tab == .antseed && antseedRunning)
            || (tab == .malibu && malibuRunning)
    }

    private func pendingCount(_ tab: LocalWorkTab) -> Int {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = BreakUIStore.shared.workShellOverride { return ov.pendingCounts[tab] ?? 0 }
        #endif
        return tab.proposalDomainID.map { proposals.count(forDomain: $0) } ?? 0
    }

    var body: some View {
        let highlighted = LocalWorkTab.integrations.filter {
            settings.isSphereAppPinned($0.pinKey) || isLive($0) || pendingCount($0) > 0
        }
        ScrollView {
            VStack(alignment: .leading, spacing: 3) {
                sidebarButton(.overview, isLive: false, pending: 0)
                if !highlighted.isEmpty {
                    Text("Pinned & Active")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(.leading, 10)
                        .padding(.top, 10)
                    ForEach(highlighted) { tab in
                        sidebarButton(tab, isLive: isLive(tab), pending: pendingCount(tab), pinnedSection: true)
                    }
                }
                DisclosureGroup(isExpanded: $showAllApps) {
                    VStack(alignment: .leading, spacing: 3) {
                        ForEach(LocalWorkCategory.allCases) { category in
                            let group = LocalWorkTab.integrations.filter { $0.category == category }
                            if !group.isEmpty {
                                Text(category.rawValue)
                                    .font(.caption2.weight(.medium))
                                    .foregroundStyle(.tertiary)
                                    .padding(.leading, 10)
                                    .padding(.top, 8)
                                ForEach(group) { tab in
                                    sidebarButton(tab, isLive: isLive(tab), pending: pendingCount(tab))
                                }
                            }
                        }
                    }
                } label: {
                    Text("All Work (\(LocalWorkTab.integrations.count))")
                        .font(.caption.weight(.medium)).monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                .padding(.top, 10)
                .padding(.horizontal, 4)
            }
            .padding(10)
        }
    }

    private func sidebarButton(_ tab: LocalWorkTab, isLive: Bool, pending: Int, pinnedSection: Bool = false) -> some View {
        let (symbol, axID) = tab.button
        let resolvedAxID = pinnedSection ? "cloak.localWork.pinned.\(tab.id)" : axID
        let active = selection == tab
        return Button { selection = tab } label: {
            HStack(spacing: 8) {
                if let asset = tab.logoAsset {
                    BrandLogoView(asset: asset, size: 15).frame(width: iconWidth)
                } else {
                    Image(systemName: symbol).frame(width: iconWidth)
                }
                Text(verbatim: tab.rawValue)
                    .lineLimit(1)
                    .help(tab.rawValue)
                Spacer(minLength: 4)
                if pending > 0 {
                    let pendingTip = TaskmarketHelpers.plural(pending, "pending proposal")
                    Text(pending > 99 ? "99+" : "\(pending)")
                        .font(.caption.weight(.semibold).monospacedDigit())
                        .foregroundStyle(.orange)
                        .help(pendingTip)
                        .accessibilityLabel(pendingTip)
                } else if isLive {
                    Circle()
                        .fill(Color.green)
                        .frame(width: 6, height: 6)
                        .accessibilityLabel("Running")
                }
            }
            .font(.callout.weight(active ? .semibold : .regular))
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            .foregroundStyle(active ? Color.accentColor : .primary)
            .background(active ? Color.accentColor.opacity(0.13) : .clear, in: RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.tactile(cornerRadius: 7))
        .accessibilityIdentifier(resolvedAxID)
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}

private struct LocalWorkHeaderBar: View {
    @Binding var selection: LocalWorkTab
    @Binding var sidebarOpen: Bool
    let canToggleSidebar: Bool
    let showCompactPicker: Bool
    let stopDarkbloom: (() -> Void)?
    let stopAntseed: (() -> Void)?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .trailing) {
                HStack(spacing: 8) {
                    if canToggleSidebar {
                        Button {
                            withAnimation(reduceMotion ? nil : Motion.quick) { sidebarOpen.toggle() }
                        } label: {
                            Image(systemName: "sidebar.left").font(.callout).padding(5)
                        }
                        .buttonStyle(.tactile(cornerRadius: 6))
                        .help(sidebarOpen ? "Hide Work sidebar" : "Show Work sidebar")
                        .accessibilityLabel(sidebarOpen ? "Hide Work sidebar" : "Show Work sidebar")
                    }
                    if showCompactPicker {
                        Picker("Work", selection: $selection) {
                            ForEach(LocalWorkTab.allCases) { tab in Text(tab.rawValue).tag(tab) }
                        }
                        .pickerStyle(.menu).labelsHidden().accessibilityIdentifier("cloak.localWork.provider")
                    } else if selection != .overview {
                        Button {
                            withAnimation(reduceMotion ? nil : Motion.quick) { selection = .overview }
                        } label: {
                            Label("Overview", systemImage: "chevron.backward").font(.callout.weight(.medium)).padding(.horizontal, 8).padding(.vertical, 4)
                        }
                        .buttonStyle(.tactile(cornerRadius: 6)).fixedSize().help("Return to Work Overview (⌘[)")
                        if let asset = selection.logoAsset { BrandLogoView(asset: asset, size: 18) }
                        Text(selection.rawValue).font(.headline).lineLimit(1).help(selection.rawValue)
                    } else {
                        Text("Work Overview").font(.headline).lineLimit(1).help("Work Overview")
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    if let stopDarkbloom {
                        Button(role: .destructive, action: stopDarkbloom) { Label("Stop Darkbloom", systemImage: "stop.circle.fill") }
                            .controlSize(.small).fixedSize().tip("Immediately stop Darkbloom compute serving.")
                    }
                    if let stopAntseed {
                        Button(role: .destructive, action: stopAntseed) { Label("Stop Antseed", systemImage: "stop.circle.fill") }
                            .controlSize(.small).fixedSize().tip("Stop Colony and seller sharing started by Cloak.")
                    }
                    RegentsAgentsButton(); NetworkTrafficSigil()
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity).background(.bar)
            Divider()
        }
    }
}

private struct WorkCatalogGalleryView: View {
    let settings: AppSettings
    let darkbloomRunning: Bool
    let antseedRunning: Bool
    let malibuRunning: Bool
    let onOpen: (LocalWorkTab) -> Void
    let onExternalURL: (URL) -> Void
    @State private var selectedCategory: LocalWorkCategory?
    @State private var onlyAgentDrivable = false
    @State private var query = ""
    @State private var proposals = UnifiedAgentProposalsStore.shared

    private var filteredIntegrations: [LocalWorkTab] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let matches = LocalWorkTab.integrations.filter { tab in
            if let selectedCategory, tab.category != selectedCategory { return false }
            if onlyAgentDrivable && tab.mcpToolCount == 0 { return false }
            guard !q.isEmpty else { return true }
            return tab.rawValue.lowercased().contains(q)
                || tab.subtitle.lowercased().contains(q)
                || tab.category.rawValue.lowercased().contains(q)
                || tab.searchKeywords.contains { $0.contains(q) }
        }
        return matches.sorted { a, b in
            let ap = settings.isSphereAppPinned(a.pinKey)
            let bp = settings.isSphereAppPinned(b.pinKey)
            return ap && !bp
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Work & Earn Integrations")
                        .font(.title2.bold())
                    Text("Serve idle compute, claim verifiable agent bounties, or monitor decentralized inference markets.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }

                AdaptiveSplitRow(leadingMinWidth: 260, trailingWrap: .trailing) {
                    TMFlowLayout(spacing: 10) {
                        AdaptiveSegmentedPicker(title: "Category", selection: $selectedCategory) {
                            Text("All").tag(LocalWorkCategory?.none)
                            ForEach(LocalWorkCategory.allCases) { category in
                                Text(category.rawValue).tag(LocalWorkCategory?.some(category))
                            }
                        }
                        .controlSize(.small)
                        Toggle("Agent-drivable", isOn: $onlyAgentDrivable)
                            .toggleStyle(.checkbox)
                            .controlSize(.small)
                            .fixedSize()
                    }
                } trailing: {
                    SphereGallerySearchBar(placeholder: "Filter Work", text: $query)
                }

                if filteredIntegrations.isEmpty {
                    RexEmptyStateCard(
                        symbol: "magnifyingglass",
                        title: "No Matching Integrations",
                        message: "No Work integrations matched your active filters. Clear the filter to browse all Work modules.",
                        actionTitle: "Clear filters"
                    ) {
                        selectedCategory = nil
                        onlyAgentDrivable = false
                        query = ""
                    }
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 230, maximum: 420), spacing: 12)], spacing: 12) {
                        ForEach(filteredIntegrations) { tab in
                            let live = (tab == .darkbloom && darkbloomRunning)
                                || (tab == .antseed && antseedRunning)
                                || (tab == .malibu && malibuRunning)
                            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                            let pending = BreakUIStore.shared.workShellOverride.map { $0.pendingCounts[tab] ?? 0 }
                                ?? (tab.proposalDomainID.map { proposals.count(forDomain: $0) } ?? 0)
                            #else
                            let pending = tab.proposalDomainID.map { proposals.count(forDomain: $0) } ?? 0
                            #endif
                            WorkIntegrationCard(
                                tab: tab,
                                isLive: live,
                                pendingCount: pending,
                                postureBadge: tab.postureSupport.badge(for: settings.effectiveSecurityProfile, offline: settings.offlineSessionEnforced),
                                isPinned: settings.isSphereAppPinned(tab.pinKey),
                                onTogglePin: { settings.toggleSphereAppPin(tab.pinKey) },
                                onOpen: { onOpen(tab) },
                                onExternalURL: onExternalURL
                            )
                        }
                    }
                }
            }
            .padding(20)
            .frame(maxWidth: 960, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }
}

private struct WorkIntegrationCard: View {
    let tab: LocalWorkTab
    let isLive: Bool
    let pendingCount: Int
    let postureBadge: (title: String, tone: Tone)?
    let isPinned: Bool
    let onTogglePin: () -> Void
    let onOpen: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false
    @ScaledMetric(relativeTo: .callout) private var iconBoxSize: CGFloat = 30

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 10) {
                Group {
                    if let asset = tab.logoAsset {
                        BrandLogoView(asset: asset, size: 22)
                    } else {
                        Image(systemName: tab.button.symbol)
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(isLive ? Color.green : Color.accentColor)
                    }
                }
                .frame(width: iconBoxSize, height: iconBoxSize)
                .background((isLive ? Color.green : Color.primary).opacity(isLive ? 0.14 : 0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: tab.rawValue).font(.headline).lineLimit(1).help(tab.rawValue)
                    Text(verbatim: tab.category.rawValue).font(.caption2).foregroundStyle(.secondary).lineLimit(1).help(tab.category.rawValue)
                }.frame(minWidth: 0, alignment: .leading)
                Spacer(minLength: 4)
                PinToggleButton(pinned: isPinned, title: tab.rawValue, action: onTogglePin)
                if let url = tab.websiteURL {
                    Button { onExternalURL(url) } label: {
                        Image(systemName: "arrow.up.forward").font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(5)
                    }
                    .buttonStyle(.plain)
                    .help("Open \(url.host ?? url.absoluteString) in your default browser")
                    .accessibilityLabel("Open \(tab.rawValue) website")
                }
            }
            Text(verbatim: tab.subtitle)
                .font(.callout).foregroundStyle(.secondary).lineLimit(3)
                .fixedSize(horizontal: false, vertical: true).help(tab.subtitle)
            Spacer(minLength: 0)
            AdaptiveSplitRow(spacing: 6, verticalSpacing: 6, trailingWrap: .trailing) {
                let hasLeadStatus = pendingCount > 0 || isLive || postureBadge != nil
                TMFlowLayout(spacing: 6) {
                    if pendingCount > 0 { CalmStatusLabel("\(TaskmarketHelpers.formatCompactCount(UInt64(pendingCount))) pending", .attention).help(TaskmarketHelpers.plural(pendingCount, "pending proposal")) }
                    else if isLive { CalmStatusLabel("Running", .ready) }
                    else if let postureBadge { CalmStatusLabel(postureBadge.title, postureBadge.tone) }
                    if tab.mcpToolCount > 0 { CalmStatusLabel("\(tab.mcpToolCount) MCP", .off, symbol: "cpu", sep: hasLeadStatus) }
                }
            } trailing: {
                Button("Open", action: onOpen).buttonStyle(.cloakPush).controlSize(.small).fixedSize().opacity(isHovered ? 1 : 0.82)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(Color.primary.opacity(isHovered ? 0.065 : 0.035))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(isHovered ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.08), lineWidth: 1)
        )
        .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .onTapGesture(perform: onOpen)
        .onHover { isHovered = $0 }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("cloak.localWork.card.\(tab.id)")
    }
}
// MARK: - Native Taskmarket Workspace (4 Task-Oriented Sub-Tabs + Readiness Strip)
struct TaskmarketView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    @Bindable var store: TaskmarketStore
    var onExternalURL: (URL) -> Void = { _ in }
    var openVisa: ((TMRichTaskSummary?) -> Void)?
    @State private var showAdvanced = false; @State private var showFullApprovalDesc = false; @State private var overlapConfirmedOpID: String?
    @State private var inspectorExternalURL: URL?
    @State private var pageLimits: [String: Int] = [:]
    @ScaledMetric(relativeTo: .body) private var fieldScale: CGFloat = 100
    private func limitBinding(_ key: String, default def: Int = 50) -> Binding<Int> {
        Binding(get: { pageLimits[key] ?? def }, set: { pageLimits[key] = $0 })
    }
    private func limitValue(_ key: String, default def: Int = 50) -> Int {
        pageLimits[key] ?? def
    }
    private func responsiveRow<Lead: View, Trail: View>(@ViewBuilder leading: () -> Lead, @ViewBuilder trailing: () -> Trail) -> some View {
        let l = leading(), t = trailing()
        return AdaptiveSplitRow(alignment: .top, spacing: 8, verticalSpacing: 6, trailingWrap: .leading) { l } trailing: { t }
    }
    private func fieldWithButton<Field: View, Btn: View>(@ViewBuilder field: () -> Field, @ViewBuilder button: () -> Btn) -> some View {
        let f = field(), b = button()
        return AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 160, trailingWrap: .trailing) { f } trailing: { b }
    }
    private func previewJoined(_ items: [String], maxShown: Int = 6, sep: String = "; ") -> String {
        let head = items.prefix(maxShown).joined(separator: sep)
        return items.count > maxShown ? "\(head) (+\(TaskmarketHelpers.formatCount(items.count - maxShown)) more)" : head
    }
    private func verbatimLabel(_ text: String, systemImage: String) -> some View {
        Label { Text(verbatim: text) } icon: { Image(systemName: systemImage) }
    }
    private func bannerRow<Action: View>(
        _ text: String, symbol: String, tint: Color, @ViewBuilder action: () -> Action
    ) -> some View {
        responsiveRow {
            verbatimLabel(text, systemImage: symbol)
                .font(.caption).foregroundStyle(tint)
                .fixedSize(horizontal: false, vertical: true)
        } trailing: {
            action()
        }
    }
    var body: some View {
        VStack(spacing: 0) {
            readinessHeaderBar
            Divider()
            Form {
                if store.hasCorruptSpendLedger { corruptSpendSection }
                if let legalUpd = store.legalUpdateNotice {
                    Section { bannerRow(legalUpd, symbol: "bell.badge.fill", tint: .orange) { Button("Review Terms…") { store.openLegalConsent() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize() } }
                }
                if let missingHarness = store.missingDefaultHarnessID {
                    Section { bannerRow("Saved default harness “\(missingHarness)” wasn’t detected on this Mac; work will fall back to Cloak Isolated Chat.", symbol: "exclamationmark.triangle.fill", tint: .orange) { Button("Reset to Cloak Chat") { Task { await store.patchConfig(defaultAgentHarness: .some(nil)) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() } }
                }
                if !store.interruptedOps.isEmpty { recoveryBannerSection }
                if !store.pendingApprovals.isEmpty { pendingApprovalsStrip }
                if let notice = store.notice {
                    Section { verbatimLabel(notice, systemImage: "info.circle").font(.caption).fixedSize(horizontal: false, vertical: true) }
                }
                if let errorText = store.errorText {
                    Section {
                        bannerRow(errorText, symbol: "exclamationmark.triangle.fill", tint: .red) {
                            if store.isLegalAcceptanceError { Button("Review Legal Terms…") { store.openLegalConsent() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize() }
                        }
                    }
                }
                switch store.selectedSubTab {
                case .earn:
                    if let openVisa {
                        Section {
                            Button("Visa tasks and drafts") { openVisa(nil) }
                        }
                    }
                    earnTabSections
                case .request: requestTabSections
                case .agents: agentsAndActivityTabSections
                case .settings: walletAndSettingsTabSections
                }
            }
            .formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent).textSelection(.enabled)
        }
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        .onChange(of: BreakUIStore.shared.mode, initial: true) { _, _ in
            store.applyBreakUIOverlay(BreakUIStore.shared.taskmarketOverlay)
        }
        #endif
        .task(id: [settings.effectiveSecurityProfile.rawValue, supervisor.torSocket ?? ""]) {
            store.invalidateEarnReads()
            await store.syncProfileAndLoad()
        }
        .onDisappear { store.invalidateEarnReads() }
        .onChange(of: store.selectedSubTab) { _, _ in store.cancelBrief() }
        .onChange(of: store.activeSheet?.id) { _, _ in store.cancelBrief() }
        .onReceive(NotificationCenter.default.publisher(for: .cloakTaskmarketProposalQueued)) { _ in Task { await store.syncProfileAndLoad(background: true) } }
        .sheet(item: $store.activeSheet) { sheet in
            Group {
                switch sheet {
                case .approval(let op): approvalSheet(op); case .inspector(let state): taskInspectorSheet(state); case .reviewSubmissions: reviewSubmissionsSheet
                case .legalConsent: legalConsentSheet; case .tour: TaskmarketTourSheet(store: store, onExternalURL: onExternalURL); case .sendToPrivate: SendToPrivateWalletSheet(initialSourceKind: .taskmarket); case .recoveryCode(let info): recoveryCodeSheet(info); case .withdraw: withdrawSheet
                }
            }.applyBreakUILayoutDirection()
        }
    }
    // MARK: - Always-Visible Compact Readiness Header & Sub-Tab Picker
    private var readinessHeaderBar: some View {
        let gateOpen = store.snap?.networkGate.allowed == true, enabled = store.snap?.config.enabled == true, paused = store.snap?.config.paused == true
        let activeNet = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
        let pills = TMFlowLayout(spacing: 6) {
            Text("Taskmarket").font(.headline)
            CalmStatusLabel(activeNet.badgeLabel, activeNet.isTestnet ? .attention : .off, sep: true)
            CalmStatusLabel(gateOpen ? (paused ? "Paused" : (enabled ? "Ready" : "Disabled")) : "Gate Closed", gateOpen && enabled && !paused ? .ready : .attention, sep: true)
            if store.legalAccepted { CalmStatusLabel("Legal Accepted", .off, sep: true) }
            else if store.legalNeedsAction { CalmStatusLabel("Legal Needed", .attention, sep: true) }
            else if store.legalIsDraftNotRequired { CalmStatusLabel("Legal: Draft", .off, sep: true) }
            if let bal = store.walletBalance { CalmStatusLabel("\(TaskmarketHelpers.formatMicro(bal.stableMicroUsd)) \(bal.stableSymbol)", bal.stableMicroUsd > 0 ? .off : .attention, symbol: "dollarsign.circle", sep: true) }
            if (store.snap?.playbookCount ?? 0) > 0 {
                let net = (store.snap?.modelLeaderboard ?? []).reduce(Int64(0)) { TaskmarketHelpers.saturatingAdd($0, $1.totalNetProfitMicroUsd) }
                CalmStatusLabel("Net \(TaskmarketHelpers.formatSignedMicroPlus(net))", net >= 0 ? .ready : .attention, symbol: "chart.line.uptrend.xyaxis", sep: true)
            }
        }
        let controls = TMFlowLayout(spacing: 8) {
            if store.isBusy { ProgressView().controlSize(.small) }
            if let bal = store.walletBalance, bal.stableMicroUsd >= 500_000, store.vaultWalletSealed {
                Button { store.activeSheet = .sendToPrivate } label: { Label { Text("Deposit into Private Funds").lineLimit(1) } icon: { Image(systemName: "lock.shield") } }
                    .buttonStyle(.cloakPush).controlSize(.small)
                    .tip("Move Taskmarket USDC into Private Funds (2-step public transfer + pool shield over Tor).")
            }
            if !store.vaultWalletSealed { Button("Set Up Wallet…") { store.openTour() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.createWallet") }
            else if !enabled { Button("Enable Taskmarket") { Task { await store.patchConfig(enabled: true) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize() }
            else if store.legalNeedsAction && gateOpen { Button("Accept Legal…") { store.openLegalConsent() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.legalButton") }
            else { Button(paused ? "Resume Earning" : "Pause Earning") { Task { await store.patchConfig(paused: !paused) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() }
            Button { Task { await store.syncProfileAndLoad(refresh: true) } } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityLabel("Refresh Taskmarket").tip("Refresh Taskmarket").accessibilityIdentifier("cloak.taskmarket.refresh")
        }
        return VStack(alignment: .leading, spacing: 10) {
            responsiveRow { pills } trailing: { controls }
            AdaptiveSegmentedPicker(title: "Section", selection: $store.selectedSubTab) {
                ForEach(TaskmarketSubTab.allCases) { Text(tabLabel($0)).monospacedDigit().tag($0) }
            }.accessibilityIdentifier("cloak.taskmarket.subTabs")
            if settings.effectiveSecurityProfile != .privateCloud {
                bannerRow("Blocked under \(settings.effectiveSecurityProfile.title) even over Tor: Taskmarket requires All modes.", symbol: "hand.raised.fill", tint: .orange) {
                    Button("Open Connections…") { AppDelegate.current?.showSettings(on: .general) }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                }
            } else if let reason = store.snap?.networkGate.reason {
                bannerRow(reason, symbol: "exclamationmark.triangle.fill", tint: .orange) {
                    if store.snap?.config.requireTor == true && supervisor.torSocket == nil { TorControlButton(supervisor: supervisor, settings: settings) }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 10).background(.bar.opacity(0.65))
    }
    private func tabLabel(_ tab: TaskmarketSubTab) -> String {
        let badge = store.pendingApprovals.count + store.interruptedOps.count
        if tab == .agents && badge > 0 { return "Agents (\(TaskmarketHelpers.formatCompactCount(UInt64(badge))))" }
        return tab.rawValue
    }
    // MARK: - Priority Alert & Recovery Banners
    private var corruptSpendSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                verbatimLabel("Spend ledger paused automatically: \(store.snap?.lastSpendPersistenceError ?? store.snap?.spendSnapshot?.corruption?.reason ?? "Corrupt ledger quarantined")", systemImage: "xmark.octagon.fill").font(.callout).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                Button("Acknowledge & Reset Ledger") { Task { await store.resetCorruptSpendLedger() } }.buttonStyle(.cloakProminent).tint(.red).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.resetSpendLedger")
            }
        }
    }
    private var recoveryBannerSection: some View {
        let all = store.interruptedOps, lim = limitValue("interrupted", default: 3)
        return Section {
            VStack(alignment: .leading, spacing: 8) {
                Label("\(TaskmarketHelpers.formatCount(all.count)) \(all.count == 1 ? "interrupted operation needs" : "interrupted operations need") reconciliation", systemImage: "exclamationmark.triangle.fill")
                    .font(.callout.weight(.semibold)).monospacedDigit().foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                ForEach(all.prefix(lim)) { op in
                    let summary = TaskmarketHelpers.nonEmpty(op.approvalSummary) ?? op.opId
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: summary).font(.callout.weight(.medium)).lineLimit(2).fixedSize(horizontal: false, vertical: true).help(summary)
                            CalmStatusLabel(op.phase, .attention, sep: true)
                            if let cert = TaskmarketHelpers.nonEmpty(op.financialCertainty) { CalmStatusLabel("Certainty: \(cert)", cert == "confirmed" ? .ready : .attention, sep: true) }
                            if let ec = TaskmarketHelpers.nonEmpty(op.errorClass) { CalmStatusLabel(ec, .blocked, sep: true) }
                        }
                        Text(op.userMessage ?? "The payment may have completed. Cloak is checking this action before trying again.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        TMFlowLayout(spacing: 6) {
                            CalmStatusLabel("Payment: \(op.paymentOutcome)", trackTone(op.paymentOutcome))
                            CalmStatusLabel("Action: \(op.taskActionOutcome)", trackTone(op.taskActionOutcome), sep: true)
                            CalmStatusLabel("Indexing: \(op.indexingOutcome)", trackTone(op.indexingOutcome), sep: true)
                            if TaskmarketHelpers.isCancelable(op.phase) { Button("Cancel") { Task { await store.cancelOp(op.opId) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() }
                            Button("Resume / Reconcile") { Task { await store.retryOp(op.opId) } }.buttonStyle(.cloakProminent).tint(.orange).controlSize(.small).fixedSize()
                        }
                    }
                    .padding(8).background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                }
                PagedListFooter(total: all.count, visible: limitBinding("interrupted", default: 3), step: 15, noun: "operations", style: .push)
            }
            .padding(6).background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 10)).overlay(RoundedRectangle(cornerRadius: 10).stroke(Color.orange.opacity(0.55), lineWidth: 1)).accessibilityElement(children: .contain).accessibilityIdentifier("cloak.taskmarket.recoveryBanner")
        }
    }
    private var pendingApprovalsStrip: some View {
        let pending = store.pendingApprovals, lim = limitValue("pending", default: 3)
        return Section {
            VStack(alignment: .leading, spacing: 6) {
                Label("\(TaskmarketHelpers.plural(pending.count, "pending approval")) awaiting Touch ID / owner confirmation", systemImage: "hand.raised.circle.fill").font(.callout.weight(.semibold)).monospacedDigit().foregroundStyle(.blue).fixedSize(horizontal: false, vertical: true)
                ForEach(pending.prefix(lim)) { op in
                    let summary = TaskmarketHelpers.nonEmpty(op.approvalSummary) ?? op.opId
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: summary).font(.callout.weight(.medium)).lineLimit(2).fixedSize(horizontal: false, vertical: true).help(summary)
                            if let by = TaskmarketHelpers.nonEmpty(op.proposedBy) { CalmStatusLabel("Agent: \(by)", .working, symbol: "cpu", sep: true) }
                        }
                        Text(op.exactEffect).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        TMFlowLayout(spacing: 6) {
                            Button("Review & Approve…") { store.activeSheet = .approval(op) }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            Button("Cancel") { Task { await store.cancelOp(op.opId) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        }
                    }
                    .padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8))
                }
                PagedListFooter(total: pending.count, visible: limitBinding("pending", default: 3), step: 10, noun: "approvals", style: .push)
            }
            .padding(6).background(Color.blue.opacity(0.07), in: RoundedRectangle(cornerRadius: 10)).accessibilityElement(children: .contain).accessibilityIdentifier("cloak.taskmarket.pendingApprovalsBanner")
        }
    }
    // MARK: - Sub-Tab 1: Earn (Browse -> Isolate -> Stage -> Submit)
    @ViewBuilder
    private var earnTabSections: some View {
        let activeAlerts = (store.snap?.scoutAlerts ?? []).filter { !$0.dismissed }
        if !activeAlerts.isEmpty {
            Section("Cloud Scout Matches — Locally Verified") {
                ForEach(activeAlerts.prefix(limitValue("alerts", default: 6))) { alert in
                    let aTitle = TaskmarketHelpers.nonEmpty(alert.title) ?? alert.taskId
                    let aMeta = [TaskmarketHelpers.nonEmpty(alert.taskId), TaskmarketHelpers.nonEmpty(alert.category), TaskmarketHelpers.nonEmpty(alert.scoutReason)].compactMap { $0 }.joined(separator: " · ")
                    let wLabel = "Work in \(store.preferredHarnessTool?.name ?? "Isolated Chat")"
                    VStack(alignment: .leading, spacing: 5) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: aTitle).font(.callout.weight(.semibold)).lineLimit(2).fixedSize(horizontal: false, vertical: true).help(aTitle)
                            CalmStatusLabel("Verified \(TaskmarketHelpers.formatMicro(alert.netRewardMicroUsd))", .ready, symbol: "checkmark.seal", sep: true)
                            CalmStatusLabel(alert.eligible ? "Eligible" : "Ineligible", alert.eligible ? .ready : .blocked, sep: true)
                            CalmStatusLabel("Safety: \(alert.safetyRiskLevel.uppercased())", alert.safetyRiskLevel == "low" ? .off : (alert.safetyRiskLevel == "high" ? .blocked : .attention), sep: true)
                            CalmStatusLabel("Scout: \(alert.scoutLabel)", .off, symbol: "antenna.radiowaves.left.and.right", sep: true)
                        }
                        if !aMeta.isEmpty { Text(verbatim: aMeta).font(.caption).foregroundStyle(.secondary).lineLimit(3).fixedSize(horizontal: false, vertical: true).help(aMeta) }
                        TMFlowLayout(spacing: 6) {
                            Button("Inspect Brief") { Task { await store.inspectTask(alert.taskId) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            Button { Task { await store.workInPreferredHarness(taskID: alert.taskId, rawJSON: nil) } } label: { Text(verbatim: wLabel).lineLimit(1) }.buttonStyle(.cloakPush).controlSize(.small).help(wLabel)
                            Button("Dismiss") { Task { await store.dismissScoutAlert(alert.alertId) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        }
                    }.padding(.vertical, 3)
                }
                PagedListFooter(total: activeAlerts.count, visible: limitBinding("alerts", default: 6), step: 15, noun: "alerts", style: .push)
            }
        }
        if !store.activeCommitments.isEmpty {
            Section("My Active Commitments") {
                ForEach(store.activeCommitments.prefix(limitValue("commitments", default: 5))) { op in
                    if let tid = op.taskId {
                        let budget = store.snap?.taskBudgets?[tid], latestArt = store.snap?.artifacts.first(where: { $0.taskId == tid })
                        responsiveRow {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(verbatim: TaskmarketHelpers.nonEmpty(op.approvalSummary) ?? op.opId).font(.callout.weight(.medium)).lineLimit(2).fixedSize(horizontal: false, vertical: true).help(op.approvalSummary)
                                Text(verbatim: "Task \(tid) · \(op.phase)").font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help("Task \(tid) · \(op.phase)")
                                TMFlowLayout(spacing: 6) {
                                    if let h = TaskmarketHelpers.nonEmpty(budget?.harnessId) ?? TaskmarketHelpers.nonEmpty(op.proposedBy) { CalmStatusLabel(h, .off, symbol: "cpu") }
                                    if let b = budget, (b.maxCloudSpendMicroUsd > 0 || b.spentCloudMicroUsd > 0) {
                                        let hot = b.maxCloudSpendMicroUsd > 0 && Double(b.spentCloudMicroUsd) >= Double(b.maxCloudSpendMicroUsd) * 0.8
                                        CalmStatusLabel("Cloud \(TaskmarketHelpers.formatMicro(b.spentCloudMicroUsd)) / \(b.maxCloudSpendMicroUsd > 0 ? TaskmarketHelpers.formatMicro(b.maxCloudSpendMicroUsd) : "uncapped")", hot ? .attention : .off)
                                    }
                                    if let art = latestArt {
                                        if art.checkReport.results.isEmpty { Text("No public checks").font(.caption).foregroundStyle(.secondary) }
                                        else {
                                            let okN = art.checkReport.results.filter { $0.status == "passed" }.count
                                            CalmStatusLabel("Checks \(TaskmarketHelpers.formatCount(okN))/\(TaskmarketHelpers.formatCount(art.checkReport.results.count))", art.checkReport.passed ? .ready : .blocked)
                                        }
                                        if art.metadataScrubbed?.scrubbed == true {
                                            Text("· Metadata Scrubbed").font(.caption).foregroundStyle(.secondary)
                                        }
                                    }
                                }
                            }
                        } trailing: {
                            Button("Stage Deliverable…") { Task { await store.stageForCommittedTask(tid) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        }
                    }
                }
                PagedListFooter(total: store.activeCommitments.count, visible: limitBinding("commitments", default: 5), step: 15, noun: "commitments", style: .push)
            }
        }
        highlightedSection
        Section("Live Tasks") {
            let mode = Picker("Mode", selection: $store.browseModeFilter) { Text("All").tag(""); Text("Claim").tag("claim") }.pickerStyle(.segmented).labelsHidden().fixedSize()
            let field = TextField("Search tasks", text: $store.browseSearchQuery, prompt: Text("Search or paste a task link")).labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 120, idealWidth: 180, maxWidth: .infinity).onSubmit { search() }
            let submit = Button("Search", action: search).buttonStyle(.cloakProminent).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.browseButton")
            let queue = Button("Action Queue") { pageLimits["actionQueue"] = 50; Task { await store.loadActionQueue() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(!store.vaultWalletSealed).tip(store.vaultWalletSealed ? "Load pending worker/requester actions." : "Set up a Taskmarket wallet first.")
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) { mode; field; submit; queue }
                VStack(alignment: .leading, spacing: 8) { TMFlowLayout(spacing: 8) { mode; queue }; fieldWithButton { field } button: { submit } }
            }
            .disabled(store.snap?.networkGate.allowed != true)
            .onChange(of: store.browseModeFilter) { _, _ in pageLimits["browse"] = 50; Task { await store.browsePublicTasks() } }
            if !store.actionQueue.isEmpty { actionQueueBox }
            if store.loadingDetail { ProgressView("Opening brief…").controlSize(.small) }
            if let error = store.detailError { InlineNoticeBanner(error, tone: .blocked) }
            let tasks = store.browseResult?.tasks ?? []
            if store.loadingBrowse { ProgressView("Loading tasks…").controlSize(.small) }
            else if let error = store.browseError { InlineNoticeBanner(text: error, tone: .blocked) { Button("Retry") { Task { await store.browsePublicTasks() } } } }
            else if store.snap?.networkGate.allowed != true { Text("Live tasks are hidden while the Taskmarket network gate is closed.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            else if tasks.isEmpty { Text(browseEmptyText).font(.caption).foregroundStyle(.secondary) }
            else {
                ForEach(tasks.prefix(limitValue("browse"))) { richTaskCard($0.summary) }
                PagedListFooter(total: tasks.count, visible: limitBinding("browse"), style: .push)
            }
        }
        Section("Stage Deliverable & Pre-Send Leak Check") {
            let stageMissingID = TaskmarketHelpers.nonEmpty(store.stageTaskID) == nil
            TMFlowLayout(spacing: 12) {
                labeledInput("Task ID", text: $store.stageTaskID, placeholder: "0x… or TSK-…", width: 165)
                labeledPicker("Role", selection: $store.stageRole) { ForEach(TaskmarketArtifactRole.allCases) { Text($0.rawValue).tag($0) } }
                labeledPicker("Local check", selection: $store.stageCheckKind) { Text("Non-empty UTF-8").tag("nonEmptyText"); Text("Valid JSON").tag("jsonValid"); Text("Normalized CSV").tag("csvNormalized"); Text("Size <= 5 MB").tag("fileSizeBounds") }
                Button("Pick File & Check…") { Task { await store.pickAndStageArtifact() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(stageMissingID).tip(stageMissingID ? "Enter a Task ID first." : "Stage, check, and leak-scan a deliverable file.")
            }
            Toggle(isOn: $store.stageScrubMetadata) { Text("Strip file metadata (EXIF, PDF author, DOCX docProps) from staged copy before hashing").font(.caption).fixedSize(horizontal: false, vertical: true) }.toggleStyle(.checkbox)
            let allArts = store.snap?.artifacts ?? [], artLim = limitValue("artifacts")
            if allArts.isEmpty { Text("No deliverables staged yet. Pick a local output file to freeze its SHA-256 + keccak256 digest and run PrivacyShield leak checks before proposing submission.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            else {
                if allArts.count > artLim { Text("Showing \(TaskmarketHelpers.formatCount(min(artLim, allArts.count))) of \(TaskmarketHelpers.plural(allArts.count, "staged artifact"))").font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
                ForEach(allArts.prefix(artLim)) { art in
                    let fname = TaskmarketHelpers.nonEmpty(art.fileName) ?? art.artifactId
                    VStack(alignment: .leading, spacing: 4) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: fname).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(fname)
                            CalmStatusLabel(art.role, .off, sep: true)
                            CalmStatusLabel(art.checkReport.results.isEmpty ? "No public checks" : (art.checkReport.passed ? "Checks Passed" : (art.checkReport.hasUnsupported ? "Unsupported" : "Checks Failed")), art.checkReport.results.isEmpty ? .off : (art.checkReport.passed ? .ready : .blocked), sep: true)
                            leakBadge(art.leakScan, sep: true)
                            if let ms = art.metadataScrubbed, ms.scrubbed { CalmStatusLabel("Metadata Scrubbed (\(TaskmarketHelpers.formatCount(ms.removedFields.count)))", .off, sep: true) }
                            else if let w = art.metadataScrubbed?.warning, !w.isEmpty { CalmStatusLabel("Metadata Warning", .attention, sep: true) }
                            CalmStatusLabel(art.verificationLevel, .off, sep: true)
                            Button("Prepare Submit") { Task { await store.prepareOp(kind: "submitWork", taskID: art.taskId, worker: store.walletAddr, artifactID: art.artifactId, bodyJSON: "{}", escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD)) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(!art.checkReport.passed || art.leakScan.secretCount > 0)
                        }
                        Text(verbatim: "Task \(art.taskId) · \(TaskmarketHelpers.formatCount(art.sizeBytes)) B · sha256 \(TaskmarketHelpers.shortMiddle(art.frozenSha256))").font(.caption.monospaced()).monospacedDigit().foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help("\(art.taskId) · sha256 \(art.frozenSha256)")
                        if !art.leakScan.findings.isEmpty { Text(verbatim: "Leak Scan (\(TaskmarketHelpers.plural(art.leakScan.secretCount, "secret")), \(TaskmarketHelpers.formatCount(art.leakScan.piiCount)) PII): \(previewJoined(art.leakScan.findings))").font(.caption2.monospacedDigit()).foregroundStyle(art.leakScan.secretCount > 0 ? .red : .orange).fixedSize(horizontal: false, vertical: true) }
                        if let hits = art.leakScan.corpusOverlapHits, !hits.isEmpty { Text(verbatim: "Private-doc overlap: \(previewJoined(hits.map { "\($0.sourceLabel) (\(TaskmarketHelpers.plural($0.matchedWords, "word")))" }, sep: ", "))").font(.caption2.monospacedDigit()).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
                        if let disc = art.leakScan.advisoryDisclaimer, !disc.isEmpty { Text(disc).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                    }.padding(.vertical, 2)
                }
                PagedListFooter(total: allArts.count, visible: limitBinding("artifacts"), style: .push)
            }
        }
    }
    // MARK: - Sub-Tab 2: Request (Post Task & Review Submissions)
    @ViewBuilder
    private var requestTabSections: some View {
        let rewardMicro = TaskmarketHelpers.parseMicro(store.postRewardUSD), durSecs = TaskmarketHelpers.parseDurationSeconds(store.postDurationHours), net = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
        let descCount = store.postDescription.trimmingCharacters(in: .whitespacesAndNewlines).count
        let tagCount = store.postTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.count
        Section("Post a Task (Requester)") {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("Description & acceptance criteria").font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    Text("\(TaskmarketHelpers.formatCount(descCount)) / 32,000").font(.caption2.monospacedDigit()).foregroundStyle(descCount > 32_000 ? .red : (descCount > 28_000 ? .orange : .secondary))
                }
                TextEditor(text: $store.postDescription).font(.callout).frame(minHeight: 84).padding(4).background(Color(nsColor: .textBackgroundColor).opacity(0.6), in: RoundedRectangle(cornerRadius: 6)).overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(descCount > 32_000 ? Color.red.opacity(0.6) : Color.primary.opacity(0.14), lineWidth: 0.75))
            }
            TMFlowLayout(spacing: 12) {
                labeledInput("Reward (\(net.stableSymbol))", text: $store.postRewardUSD, placeholder: "1.00", width: 104); labeledInput("Fee Ceiling", text: $store.postFeeUSD, placeholder: "0.05", width: 88); labeledInput("Duration (hrs)", text: $store.postDurationHours, placeholder: "24", width: 92)
                labeledPicker("Mode", selection: $store.postMode) { Text("claim").tag("claim"); Text("bounty").tag("bounty") }
                labeledPicker("Terms", selection: $store.postTermsPreset) { ForEach(TaskmarketTermsPreset.allCases) { Text($0.rawValue).tag($0) } }
            }
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Tags (comma-separated)").font(.caption2).foregroundStyle(.secondary)
                    Spacer()
                    Text("\(tagCount)/12 tags").font(.caption2.monospacedDigit()).foregroundStyle(tagCount > 12 ? .red : .secondary)
                }
                TextField("Task tags", text: $store.postTags, prompt: Text("data-cleaning, json-extraction")).labelsHidden().textFieldStyle(.roundedBorder)
                DisclosureGroup("Clean-Room Abstraction Compiler (Local Vault Alias Map)") {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Replace private symbols/terms (`Original => Alias` or one term per line to auto-alias). The inverse map is sealed in your local vault and never uploaded.").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        TextEditor(text: $store.cleanRoomAliasText).font(.caption.monospaced()).frame(minHeight: 54).padding(4).background(Color(nsColor: .textBackgroundColor).opacity(0.6), in: RoundedRectangle(cornerRadius: 6)).overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.primary.opacity(0.14), lineWidth: 0.75))
                        TMFlowLayout(spacing: 8) {
                            Toggle(isOn: $store.cleanRoomStripComments) { Text("Strip code comments").fixedSize(horizontal: false, vertical: true) }.toggleStyle(.checkbox).controlSize(.small)
                            Button("Compile & Alias Brief") { Task { await store.compileCleanRoomBrief() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(descCount == 0 || store.isBusy)
                            if store.cleanRoomOriginalBackup != nil { Button("Restore Original") { store.restoreOriginalBriefFromCleanRoom() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() }
                        }
                        if let cr = store.cleanRoomResult {
                            TMFlowLayout(spacing: 6) {
                                CalmStatusLabel("Sealed: \(cr.cleanRoomId)", .ready, symbol: "lock.shield")
                                CalmStatusLabel("\(TaskmarketHelpers.plural(cr.aliasCount, "alias", "aliases")) · \(TaskmarketHelpers.formatCount(cr.replacementsApplied)) replaced", .off, sep: true)
                                CalmStatusLabel(cr.residualDisclosureScan.passed ? "Residual Scan Clean" : "Residual Findings (\(TaskmarketHelpers.formatCount(cr.residualDisclosureScan.findings.count)))", cr.residualDisclosureScan.passed ? .ready : .attention, sep: true)
                            }
                            Text(cr.honestBoundaryNote).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }.padding(.top, 4)
                }
                DisclosureGroup {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Deterministic zero-shell checks sealed locally in Cloak's vault. Workers never see these assertions — Cloak auto-grades quarantined submissions locally.").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        TMFlowLayout(spacing: 8) {
                            labeledPicker("Check Type", selection: $store.newHoldoutKind) {
                                Text("JSON Pointer Equals").tag("jsonPointerEquals"); Text("JSON Numeric Range").tag("jsonNumericRange"); Text("CSV Cell Equals (row:col)").tag("csvCellEquals")
                                Text("Regex Match").tag("regexMatch"); Text("Contains Text").tag("containsText"); Text("Exact SHA-256").tag("exactSha256")
                            }
                            labeledInput("Label", text: $store.newHoldoutLabel, placeholder: "Hidden RMSE check", width: 140)
                            if ["jsonPointerEquals", "jsonNumericRange", "csvCellEquals"].contains(store.newHoldoutKind) {
                                labeledInput(store.newHoldoutKind == "csvCellEquals" ? "Row:Col (1:score)" : "JSON Pointer", text: $store.newHoldoutTarget, placeholder: "/metrics/rmse", width: 130)
                            }
                            labeledInput(store.newHoldoutKind == "jsonNumericRange" ? "Min" : "Expected / Pattern", text: $store.newHoldoutExpected, placeholder: "0.0", width: 120)
                            if store.newHoldoutKind == "jsonNumericRange" { labeledInput("Max", text: $store.newHoldoutMax, placeholder: "0.05", width: 76) }
                            labeledInput("File Glob", text: $store.newHoldoutGlob, placeholder: "*.json", width: 84)
                            labeledInput("Pass %", text: $store.holdoutThresholdPct, placeholder: "100", width: 58)
                            Button("Add Private Check") { store.addHoldoutDraftItem() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        }
                        LazyVStack(alignment: .leading, spacing: 6) {
                            ForEach(store.holdoutItems.prefix(limitValue("holdouts", default: 10))) { item in
                                let detail = item.kind == "jsonNumericRange"
                                    ? { let r = "\(item.expected.isEmpty ? "−∞" : item.expected)…\(item.maxVal.isEmpty ? "+∞" : item.maxVal)"; return item.target.isEmpty ? r : "\(item.target) ∈ \(r)" }()
                                    : (item.target.isEmpty ? item.expected : "\(item.target) = \(item.expected)")
                                let summary = "\(item.label): \(detail)"
                                responsiveRow {
                                    HStack(spacing: 6) {
                                        Text(verbatim: item.kind).font(.caption2.monospaced()).foregroundStyle(.secondary)
                                        Text("·").font(.caption2).foregroundStyle(.tertiary).accessibilityHidden(true)
                                        Text(verbatim: summary).font(.caption2).lineLimit(1).truncationMode(.tail).help(summary)
                                    }
                                } trailing: {
                                    Button("Remove") { store.removeHoldoutDraftItem(item.id) }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                }
                            }
                            PagedListFooter(total: store.holdoutItems.count, visible: limitBinding("holdouts", default: 10), step: 15, noun: "checks", style: .push)
                        }
                    }.padding(.top, 4)
                } label: {
                    Text("Private Local Holdout Verifier (\(TaskmarketHelpers.formatCount(store.holdoutItems.count)) hidden · Never Uploaded)").monospacedDigit()
                }
                TMFlowLayout(spacing: 8) {
                    let fundPrivatelyTip = net == .base
                        ? "Fund a fresh zero-ETH Base requester address directly from Privacy Pools v2 over Tor so bounties stay unlinkable to your personal EOA."
                        : "Private requester funding uses Privacy Pools v2 on Base Mainnet (8453). Switch network to Base to fund privately."
                    let postReason: String? = store.isBusy ? "Working…" : (descCount == 0 ? "Enter a task description first." : (descCount > 32_000 ? "Description exceeds 32,000 characters." : (tagCount > 12 ? "Use at most 12 tags." : (rewardMicro == 0 ? "Enter a valid positive reward (e.g. 1.00)." : (durSecs == nil ? "Enter a valid positive duration in hours." : nil)))))
                    Button {
                        ShieldedWallet.shared.pendingPrivateFund = .init(network: .base, target: "taskmarket_requester")
                        AppDelegate.current?.showShieldedWallet(rail: .privacyPools)
                    } label: { Label("Fund Privately…", systemImage: "lock.shield") }
                        .controlSize(.small).fixedSize().disabled(net != .base).tip(fundPrivatelyTip)
                    Button("Post a Task…") { store.postChain = net; Task { await store.submitPostTaskDraft() } }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(postReason != nil).tip(postReason ?? "Draft and disclosure-check this task before signing.")
                        .accessibilityIdentifier("cloak.taskmarket.postTaskButton")
                }
            }
            Text("Creates a public unstaked task on \(net.displayLabel) using your Cloak Spend Guardrails & Two-Way Disclosure Firewall. Nothing signs until you approve.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        Section("Review Submissions & Settle / Unwind") {
            let reviewTid = TaskmarketHelpers.nonEmpty(store.reviewTaskID)
            VStack(alignment: .leading, spacing: 4) {
                Text("Task ID").font(.caption2).foregroundStyle(.secondary)
                fieldWithButton {
                    TextField("Review task ID", text: $store.reviewTaskID, prompt: Text("Paste Task ID to review submissions or unwind…")).labelsHidden().textFieldStyle(.roundedBorder)
                } button: {
                    Button("Review Submissions…") { pageLimits["submissions"] = 50; store.openReviewSubmissions(taskID: store.reviewTaskID, rewardMicro: nil) }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(reviewTid == nil).tip(reviewTid == nil ? "Paste a Task ID first." : "Inspect submissions and settle or request revisions.")
                        .accessibilityIdentifier("cloak.taskmarket.reviewSubmissionsButton")
                }
            }
            Text("Acceptance explicitly confirms \"Pay this worker for this task\" while recording the reviewed submission ID and manifest hash as evidence — never falsely promising atomic submission-ID binding.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            TMFlowLayout(spacing: 8) {
                let tid = TaskmarketHelpers.nonEmpty(store.reviewTaskID)
                Button("Settle Lapsed Review") { Task { await store.prepareOp(kind: "settleTask", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: 5_000) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(tid == nil)
                Button("Refund Expired") { Task { await store.prepareOp(kind: "refundExpired", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: 5_000) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(tid == nil)
                Button("Cancel Open Task") { Task { await store.prepareOp(kind: "cancelTask", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: 5_000) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(tid == nil)
            }
        }
    }
    // MARK: - Sub-Tab 3: Agents & Activity (MCP + CLI + Journal + Events + Playbook)
    @ViewBuilder
    private var agentsAndActivityTabSections: some View {
        Section("Connect Local & Cloud Agent Harnesses") {
            Text("19 cloak_tm_* MCP tools · cloak-auto-economy ($0 local-first) · Clean-Room & private holdouts · Propose-only · Touch ID approval gate")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            AdaptiveSplitRow(spacing: 6, verticalSpacing: 4, trailingWrap: .trailing) {
                Text("MCP Endpoint:").font(.caption.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
            } trailing: {
                HStack(spacing: 4) {
                    Text(verbatim: store.agentMcpEndpoint).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help(store.agentMcpEndpoint)
                    CopyButton(text: store.agentMcpEndpoint).fixedSize()
                }
            }
            TMFlowLayout(spacing: 8) {
                Button("Copy Live MCP JSON (Real Key)") { Task { await store.copyLiveMcpConfigWithRealKey() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.copyMcpConfig")
                Button("Copy `cloak-auto-economy` Model ID") { store.copyEconomyAutoModelID() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                Button("Copy CLI Quickstart") { store.copyToPasteboard(store.agentCliQuickstart, label: "Copied `cloak taskmarket` CLI quickstart commands.") }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.copyCliQuickstart")
                Button("Remote Cloud Agent Bridge…") { AppDelegate.current?.showSettings(on: .connectedApps) }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
            }
            if !store.mcpTools.isEmpty {
                Divider()
                ForEach(store.mcpTools) { tool in
                    let connected = store.wiredMcpToolIDs.contains(tool.id)
                    responsiveRow {
                        TMFlowLayout(spacing: 6) {
                            Text(tool.name).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.tail).help(tool.name)
                            if connected { CalmStatusLabel("MCP Connected", .ready, sep: true) }
                        }
                    } trailing: {
                        Button(store.wiringMcpToolID == tool.id ? "Connecting…" : (connected ? "Reconnect MCP" : "Connect Taskmarket MCP")) { Task { await store.connectAgentHarnessMCP(tool) } }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(store.wiringMcpToolID != nil)
                    }
                }
            }
            Text("Works with any local harness (Claude Code, Codex, OpenCode, Cursor, Goose, Zed, Cline, Continue, Pi, Prime Agent, Hermes, or `cloak mcp-bridge` for stdio tools) and any Cloud Agent via Remote MCP Bridge. Set model `cloak-auto-economy` (or header `X-Cloak-Route: economy`) to run routine coding/formatting turns on $0 Local AI and escalate only complex/vision/retry turns to Private Cloud within your Taskmarket Margin Guard cap. Agents also share a cross-harness anti-basin dead-end bus (`cloak_tm_search_playbooks`, `cloak_tm_record_dead_end`) and read-only Cloud Scouts can alert via `cloak_tm_notify_match` (re-verified locally).").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        journalSection
        eventsSection
        playbookSection
    }
    // MARK: - Sub-Tab 4: Wallet & Settings (+ Collapsible Advanced)
    @ViewBuilder
    private var walletAndSettingsTabSections: some View {
        let osManaged = store.snap?.walletStatus?.isOsManagedBacking ?? false, cid = store.activeChainID
        Section("Base Wallet") {
            if store.vaultWalletSealed, let addr = store.walletAddr {
                LabeledContent("Signer Status") {
                    CalmStatusLabel(osManaged ? "Vault-Sealed (\(store.snap?.walletStatus?.secretBacking ?? "Keychain"))" : "Local Key File (0600)", osManaged ? .ready : .attention, symbol: osManaged ? "lock.shield.fill" : "exclamationmark.shield")
                        .help(osManaged ? "Vault-sealed in \(store.snap?.walletStatus?.secretBacking ?? "Keychain")" : "Stored in local 0600 file — no OS keyring")
                }
                LabeledContent("Base Address") { HStack(spacing: 6) { Text(verbatim: addr).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).textSelection(.enabled).help(addr); CopyButton(text: addr).fixedSize() } }
                LabeledContent("Balance") {
                    TMFlowLayout(spacing: 8) {
                        if let bal = store.walletBalance {
                            CalmStatusLabel("\(TaskmarketHelpers.formatWei(bal.nativeWei)) \(bal.nativeSymbol)", .off, symbol: "fuelpump")
                            CalmStatusLabel("\(TaskmarketHelpers.formatMicro(bal.stableMicroUsd)) \(bal.stableSymbol)", bal.stableMicroUsd > 0 ? .ready : .attention, symbol: "dollarsign.circle", sep: true)
                        } else { Text("Not fetched").font(.caption).foregroundStyle(.secondary) }
                        Button("Refresh") { Task { await store.refreshWalletBalance() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.refreshBalance")
                    }
                }
                if let err = store.walletBalance?.rpcError { Text(err).font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
                TMFlowLayout(spacing: 8) {
                    Button { store.openSendToPrivate() } label: { Label { Text("Deposit into Private Funds").lineLimit(1) } icon: { Image(systemName: "lock.shield") } }.buttonStyle(.cloakProminent).controlSize(.small).accessibilityIdentifier("cloak.taskmarket.sendToPrivate")
                    Button("Fund Wallet") { AppDelegate.current?.showShieldedWallet() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.fundWallet")
                    Button("Withdraw…") { store.activeSheet = .withdraw }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(store.activePin == nil).tip(store.activePin == nil ? "Pin a withdrawal address below first." : "Withdraw to pinned address.").accessibilityIdentifier("cloak.taskmarket.withdrawButton")
                }
                DisclosureGroup("Switch or Import Existing Base Wallet…", isExpanded: $store.showSwitchWallet) { VStack(alignment: .leading, spacing: 8) { existingBaseWalletImportControls }.padding(.top, 6) }.font(.caption)
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Set up a Base wallet to claim, post, and settle Taskmarket tasks. Create a fresh dedicated wallet sealed in macOS Keychain, or connect an existing Base wallet.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    TMFlowLayout(spacing: 8) {
                        Button("Create New Base Wallet") { Task { await store.createDedicatedWallet() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        Button(store.showImportWallet ? "Hide Private Key Input" : "Import Existing Base Wallet…") { store.showImportWallet.toggle() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    }
                    if !store.existingCloakBaseWallets.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Or reuse an existing Cloak Base wallet on this Mac (links Taskmarket payouts & Cloud top-ups on-chain):").font(.caption2.weight(.medium)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            TMFlowLayout(spacing: 8) { ForEach(store.existingCloakBaseWallets) { w in Button("Use \(w.label) (\(ShieldedWalletAddress.short(w.address)))") { Task { await store.reuseExistingCloakBaseWallet(w) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().tip("Seals your existing \(w.label) (\(w.address)) into Taskmarket's vault so you don't have to fund a second Base address.") } }
                        }
                    }
                    if store.showImportWallet { importPrivateKeyRow }
                }.padding(.vertical, 2)
            }
        }
        Section("General & Network") {
            SubtitledSwitchRow(title: "Enable Taskmarket", subtitle: "Allows supervised browsing, task drafting, and Touch ID-gated paid actions.", isOn: Binding(get: { store.snap?.config.enabled ?? false }, set: { v in Task { await store.patchConfig(enabled: v) } })).accessibilityIdentifier("cloak.taskmarket.toggleEnabled")
            SubtitledSwitchRow(title: "Pause All New Commitments", subtitle: "Stops both worker claims and task postings while keeping active commitments intact.", isOn: Binding(get: { store.snap?.config.paused ?? false }, set: { v in Task { await store.patchConfig(paused: v) } })).accessibilityIdentifier("cloak.taskmarket.togglePaused")
            SubtitledSwitchRow(title: "Pause Worker Earning Only", subtitle: "Pauses new worker claims while still letting you and your agents post tasks as a requester.", isOn: Binding(get: { store.snap?.config.workerPaused ?? false }, set: { v in Task { await store.patchConfig(workerPaused: v) } }))
            SubtitledSwitchRow(title: "Allow Agent Task Requests (MCP)", subtitle: "Lets connected local or cloud agents draft & propose public Taskmarket tasks up to your approval gate.", isOn: Binding(get: { store.snap?.config.agentRequesterEnabled ?? true }, set: { v in Task { await store.patchConfig(agentRequesterEnabled: v) } }))
            LabeledContent("Default Agent Harness") {
                Picker("Default Agent Harness", selection: Binding(get: { store.snap?.config.defaultAgentHarness ?? "" }, set: { v in Task { await store.patchConfig(defaultAgentHarness: .some(v.isEmpty ? nil : v)) } })) {
                    Text("Cloak Isolated Chat (Built-in)").tag("")
                    ForEach(store.allDetectedTools) { tool in Text(tool.name).tag(tool.id) }
                    if let missing = store.missingDefaultHarnessID { Text(verbatim: "\(missing) (Not Detected)").tag(missing) }
                }.pickerStyle(.menu).labelsHidden()
            }
            LabeledContent("Worker Cloud Margin Cap") {
                Picker("Worker Cloud Margin Cap", selection: Binding(get: { Int(store.snap?.config.workerMarginCapBps ?? 5000) }, set: { v in Task { await store.patchConfig(workerMarginCapBps: UInt16(v)) } })) {
                    Text("25% of task reward").tag(2500); Text("50% (Default)").tag(5000); Text("75% of task reward").tag(7500); Text("Off (global cap only)").tag(0)
                }.pickerStyle(.menu).labelsHidden()
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Local Disclosure Review Rule ($0 · advisory only)").font(.caption2).foregroundStyle(.secondary)
                fieldWithButton {
                    TextField("Local disclosure review rule", text: $store.disclosureRuleText, prompt: Text("e.g. Flag anything revealing internal pricing weights or unpublished proofs")).labelsHidden().textFieldStyle(.roundedBorder)
                } button: {
                    Button("Save Rule") { Task { await store.patchConfig(disclosureReviewRule: .some(TaskmarketHelpers.nonEmpty(store.disclosureRuleText))) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
            }
            SubtitledSwitchRow(title: "Base Sepolia Testnet", subtitle: "Default is Base Mainnet (8453 · api.taskmarket.dev). Enable to switch to Base Sepolia (84532) for testing.", isOn: Binding(get: { store.isBaseSepoliaTesting }, set: { v in Task { await store.setBaseSepoliaTesting(v) } })).accessibilityIdentifier("cloak.taskmarket.toggleTestnet")
            LabeledContent("Legal Terms") {
                TMFlowLayout(spacing: 8) {
                    if store.legalAccepted { CalmStatusLabel("Accepted", .ready) }
                    else if store.legalIsDraftNotRequired { CalmStatusLabel("Draft · Not required yet", .off) }
                    else if store.legalNeedsAction { CalmStatusLabel("Acceptance required", .attention) }
                    else { Text("Combined in-app document").font(.caption).foregroundStyle(.secondary) }
                    if store.legalNeedsAction { Button("Review & Sign ToS…") { store.openLegalConsent() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(store.snap?.networkGate.allowed != true).accessibilityIdentifier("cloak.taskmarket.legalButton") }
                    else { Button("Read Combined ToS…") { store.openLegalConsent() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(store.snap?.networkGate.allowed != true).accessibilityIdentifier("cloak.taskmarket.legalButton") }
                }
            }
            LabeledContent("Guided Setup") { Button("Open Setup Tour…") { store.openTour() }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() }
        }
        Section("Withdrawal Destination Pin (Chain \(cid))") {
            VStack(alignment: .leading, spacing: 8) {
                TextField("Withdrawal destination address", text: $store.pinAddressText, prompt: Text("0x… withdrawal destination address")).labelsHidden().textFieldStyle(.roundedBorder)
                TMFlowLayout(spacing: 8) {
                    Button("Pin") { Task { await store.pinWithdrawal(chainID: cid) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    Button("Register…") { let dest = store.pinAddressText.trimmingCharacters(in: .whitespacesAndNewlines); Task { await store.prepareOp(kind: "setWithdrawalAddress", taskID: nil, worker: nil, artifactID: nil, bodyJSON: "{\"withdrawalAddress\":\(TaskmarketHelpers.jsonString(dest))}", escrowMicro: 0, feeMicro: 0) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(TaskmarketHelpers.nonEmpty(store.pinAddressText) == nil || !store.vaultWalletSealed)
                    Button("Verify vs Server") { Task { await store.verifyWithdrawalAgainstServer(chainID: cid) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
                if let pin = store.activePin { Text(verbatim: "Pinned locally: \(pin.pinnedAddress)").font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help(pin.pinnedAddress) }
                if let note = store.pinVerifyNote { Text(note).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            }
        }
        Section("Earning Guardrails & Device Grant") {
            Text("This computer may view work and prepare results up to your rolling 24h fee cap. Cloak always asks before publishing results, funding tasks, or deciding payment.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            SubtitledSwitchRow(title: "Require Touch ID / Device Auth on Financial Actions", subtitle: "Prompts macOS biometric or password confirmation before approving paid writes.", isOn: Binding(get: { store.snap?.config.requireBiometricOnFinancialOps ?? true }, set: { v in Task { await store.patchConfig(requireBiometricOnFinancialOps: v) } })).accessibilityIdentifier("cloak.taskmarket.toggleBiometric")
            VStack(alignment: .leading, spacing: 8) {
                Text("Rolling 24h Fee Allowance · Spent: \(TaskmarketHelpers.formatMicro(store.snap?.config.grant.feeSpentMicroUsd ?? 0)) · Expiry: \(TaskmarketHelpers.formatIsoShort(store.snap?.config.grant.expiresAt))").font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                TMFlowLayout(spacing: 12) {
                    labeledInput("24h Cap USD", text: $store.feeCapUSD, placeholder: "0.50", width: 88)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Grant Expiry").font(.caption2).foregroundStyle(.secondary)
                        AdaptiveSegmentedPicker(title: "Expiry", selection: $store.grantExpiryPreset) { ForEach(TaskmarketGrantExpiryPreset.allCases) { Text($0.rawValue).tag($0) } }
                    }
                    if store.grantExpiryPreset == .custom { labeledInput("Hours", text: $store.grantExpiryHours, placeholder: "24", width: 68) }
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text("Allowed categories (comma-separated)").font(.caption2).foregroundStyle(.secondary)
                    fieldWithButton { TextField("Allowed categories", text: $store.grantCategoriesText, prompt: Text("data-cleaning, json-extraction, csv-normalization")).labelsHidden().textFieldStyle(.roundedBorder) } button: { Button("Save Grant") { Task { await store.saveGrant() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize() }
                }
            }
            Stepper("Max Active Commitments: \(store.snap?.config.grant.maxActiveCommitments ?? 1)", value: Binding(get: { store.snap?.config.grant.maxActiveCommitments ?? 1 }, set: { v in Task { await store.updateGrant(maxCommitments: v) } }), in: 1...5).monospacedDigit()
        }
        Section {
            DisclosureGroup("Advanced Protocol, Network, Tor & Manual Lifecycle Ops", isExpanded: $showAdvanced) {
                VStack(alignment: .leading, spacing: 10) {
                    LabeledContent("Network Profile") { Picker("Network", selection: Binding(get: { store.activeChainID }, set: { v in if let net = TaskmarketNetwork(rawValue: v) { Task { await store.switchNetwork(to: net) } } })) { ForEach(TaskmarketNetwork.allCases) { Text($0.displayLabel).tag($0.rawValue) } }.pickerStyle(.menu).labelsHidden() }
                    if let baseURL = store.snap?.config.baseUrl { LabeledContent("API Endpoint") { Text(verbatim: baseURL).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).textSelection(.enabled).help(baseURL) } }
                    LabeledContent("Adapter") {
                        AdaptiveSegmentedPicker(title: "Adapter", selection: Binding(get: { store.snap?.config.adapter ?? "directApi" }, set: { v in Task { await store.patchConfig(adapter: v) } })) { Text("Direct API").tag("directApi"); Text("Bundled CLI").tag("bundledCli") }.accessibilityIdentifier("cloak.taskmarket.adapterPicker")
                    }
                    if store.snap?.config.adapter == "bundledCli" {
                        TMFlowLayout(spacing: 8) {
                            TextField("Bundled CLI path", text: $store.cliPathText, prompt: Text("Bundled CLI path")).labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 140, maxWidth: 260)
                            TextField("Bundled CLI wallet directory", text: $store.cliWalletDirText, prompt: Text("CLI wallet dir (outside workspaces/)")).labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 140, maxWidth: 260)
                            Button("Save CLI") { Task { await store.patchConfig(bundledCliPath: TaskmarketHelpers.nonEmpty(store.cliPathText), bundledCliWalletDir: TaskmarketHelpers.nonEmpty(store.cliWalletDirText)) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        }
                    }
                    Toggle(isOn: Binding(get: { store.snap?.config.requireTor ?? false }, set: { v in Task { await store.applyTorConfig(requireTor: v) } })) {
                        Text("Require Isolated Tor Circuit (no direct fallback)").fixedSize(horizontal: false, vertical: true)
                    }.toggleStyle(.switch).accessibilityIdentifier("cloak.taskmarket.toggleTor")
                    TMFlowLayout(spacing: 8) {
                        TextField("Tor SOCKS5 port", text: $store.torPortText, prompt: Text("Tor SOCKS5 port (auto)")).labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 120, idealWidth: 165, maxWidth: 190).accessibilityIdentifier("cloak.taskmarket.torPortInput")
                        Button("Apply Port") { Task { await store.applyTorConfig() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.torPortApply")
                        CalmStatusLabel(supervisor.torSocket != nil ? "Cloak Tor Socket Up" : "Cloak Tor Off", supervisor.torSocket != nil ? .ready : .off)
                        TorControlButton(supervisor: supervisor, settings: settings)
                    }
                    if let c = store.snap?.capabilities {
                        Text(verbatim: "Browse/Prepare: \(c.browse) · Claim: \(c.claim) · Submit: \(c.submit) · Stake/Paid Bids: Disabled · XMTP: Excluded")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Divider()
                    Text("Prepare Manual Worker / Requester Operation").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    TMFlowLayout(spacing: 8) {
                        let manualMissingID = TaskmarketHelpers.nonEmpty(store.actionTaskID) == nil
                        labeledPicker("Action", selection: $store.manualAction) { ForEach(TaskmarketManualAction.allCases) { Text($0.label).tag($0) } }
                        labeledInput("Task ID", text: $store.actionTaskID, placeholder: "0x…", width: 150); labeledInput("Worker 0x…", text: $store.actionWorker, placeholder: "0x…", width: 185); labeledInput("Artifact ID", text: $store.actionArtifactID, placeholder: "uuid", width: 140)
                        labeledInput("Note / Reason", text: $store.actionNote, placeholder: "optional", width: 160); labeledInput("Escrow USD", text: $store.actionEscrowUSD, placeholder: "0.00", width: 78); labeledInput("Fee USD", text: $store.actionFeeUSD, placeholder: "0.05", width: 74)
                        Button("Prepare") { let body = store.manualAction.requestBodyJSON(worker: store.actionWorker, note: store.actionNote); Task { await store.prepareOp(kind: store.manualAction.rawValue, taskID: TaskmarketHelpers.nonEmpty(store.actionTaskID), worker: TaskmarketHelpers.nonEmpty(store.actionWorker), artifactID: TaskmarketHelpers.nonEmpty(store.actionArtifactID), bodyJSON: body, escrowMicro: TaskmarketHelpers.parseMicro(store.actionEscrowUSD), feeMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD)) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(manualMissingID).tip(manualMissingID ? "Enter a Task ID first." : "Prepare manual operation for review.")
                    }
                }.padding(.top, 6)
            }
        }
    }
    @ViewBuilder private var importPrivateKeyRow: some View {
        fieldWithButton {
            SecureField("Base private key", text: $store.importKeyHex, prompt: Text("0x… 64-hex Base private key (sealed immediately, never logged)")).labelsHidden().textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
        } button: {
            Button("Import & Seal") { Task { await store.importDedicatedWallet() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(TaskmarketHelpers.nonEmpty(store.importKeyHex) == nil)
        }
    }
    @ViewBuilder private var existingBaseWalletImportControls: some View {
        Text("Importing replaces the sealed Taskmarket signer on this Mac (make sure you backed up any balance in the previous address first).").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        if !store.existingCloakBaseWallets.isEmpty { TMFlowLayout(spacing: 8) { ForEach(store.existingCloakBaseWallets) { w in Button("Use \(w.label) (\(ShieldedWalletAddress.short(w.address)))") { Task { await store.reuseExistingCloakBaseWallet(w) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() } } }
        importPrivateKeyRow
    }
    // MARK: - Reusable Cards & Sections
    private var actionQueueBox: some View {
        let lim = limitValue("actionQueue")
        return VStack(alignment: .leading, spacing: 6) {
            Text("Pending Action Queue (\(TaskmarketHelpers.formatCount(store.actionQueue.count)))").font(.caption.weight(.semibold))
            ForEach(store.actionQueue.prefix(lim)) { item in
                let label = item.command ?? item.action ?? "action"
                responsiveRow {
                    Text(verbatim: "\(item.taskId ?? "—") · \(label)").font(.caption.monospaced()).lineLimit(2).truncationMode(.middle).help("\(item.taskId ?? "") · \(label)")
                } trailing: {
                    if let tid = item.taskId {
                        actionQueueButton(for: item, taskID: tid)
                    }
                }
            }
            PagedListFooter(total: store.actionQueue.count, visible: limitBinding("actionQueue"), style: .push, controlSize: .mini)
        }.padding(8).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
    }
    @ViewBuilder private func actionQueueButton(for item: TMActionQueueItem, taskID tid: String) -> some View {
        let fee = TaskmarketHelpers.parseMicro(store.actionFeeUSD)
        switch item.resolvedOpKind {
        case "refundExpired": Button("Prepare Refund") { Task { await store.prepareOp(kind: "refundExpired", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: fee) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "settleTask": Button("Prepare Settle") { Task { await store.prepareOp(kind: "settleTask", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: fee) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "requesterTimeout": Button("Requester Timeout") { Task { await store.prepareOp(kind: "requesterTimeout", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: fee) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "forfeitClaim": Button("Forfeit Claim") { Task { await store.prepareOp(kind: "forfeitClaim", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: fee) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "cancelTask": Button("Cancel Task") { Task { await store.prepareOp(kind: "cancelTask", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: fee) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "releaseTask": Button("Release Claim") { Task { await store.prepareOp(kind: "releaseTask", taskID: tid, worker: nil, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: fee) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "reviewSubmissions": Button("Review…") { pageLimits["submissions"] = 50; store.openReviewSubmissions(taskID: tid, rewardMicro: nil) }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        case "stageDeliverable": Button("Stage…") { Task { await store.stageForCommittedTask(tid) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        default: Button("Inspect") { Task { await store.inspectTask(tid) } }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        }
    }
    @ViewBuilder private var highlightedSection: some View {
        if store.snap?.networkGate.allowed == true && (store.loadingHighlighted || store.highlightedError != nil || !store.highlightedTasks.isEmpty) {
            Section("Highlighted Tasks") {
                if let err = store.highlightedError {
                    bannerRow(err, symbol: "exclamationmark.triangle.fill", tint: .orange) {
                        Button("Retry") { Task { await store.loadHighlightedTasks() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(store.loadingHighlighted)
                    }
                } else if store.highlightedTasks.isEmpty {
                    HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Loading…").font(.caption).foregroundStyle(.secondary) }
                }
                ForEach(store.highlightedTasks) { richTaskCard($0.summary, rawJSON: $0.rawJSON) }
            }
        }
    }
    private func search() { pageLimits["browse"] = 50; Task { await store.searchTasks() } }
    private var browseEmptyText: String {
        guard let f = store.browseResult else { return "Search to see open tasks." }
        let network = TaskmarketNetwork(rawValue: store.activeChainID)?.name ?? "this network"
        return "No open \(f.mode == "claim" ? "claim " : "")tasks on \(network)\(f.query.isEmpty ? "" : " match “\(f.query)”")."
    }
    private func richTaskCard(_ t: TMRichTaskSummary, rawJSON: String? = nil) -> some View {
        let rec = t.chainId == store.activeChainID ? store.browseResult?.recommendations[t.id] : nil
        return VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                Text(t.displayTitle).font(.callout.weight(.semibold)).lineLimit(3).fixedSize(horizontal: false, vertical: true).help(t.displayTitle)
                if let mode = t.mode { CalmStatusLabel(mode.capitalized, .off, sep: true) }
                if let network = t.network, network.rawValue != store.activeChainID { CalmStatusLabel(network.name, network.isTestnet ? .attention : .working, sep: true) }
                if let status = t.status, status != "open" { CalmStatusLabel(status.capitalized, .off, sep: true) }
                CalmStatusLabel(t.netRewardUnknown == true ? "Auction (TBD)" : "Net \(TaskmarketHelpers.formatMicro(t.netRewardMicroUsd))", .ready, symbol: "dollarsign.circle", sep: true)
                if t.estimatedWorkerUsdBonus > 0 { CalmStatusLabel("+\(TaskmarketHelpers.formatMicro(t.estimatedWorkerUsdBonus)) Bonus", .working, sep: true) }
                if t.hasSponsoredRewards { CalmStatusLabel("Sponsored", .working, symbol: "sparkles", sep: true) }
                CalmStatusLabel(t.eligibility.eligible ? "Eligible" : "Ineligible", t.eligibility.eligible ? .off : .blocked, sep: true)
                if t.briefSafety.flagged { CalmStatusLabel("Prompt Risk: \(t.briefSafety.riskLevel)", .blocked, symbol: "exclamationmark.shield.fill", sep: true) }
            }
            TMFlowLayout(spacing: 6) {
                Text(verbatim: "\(t.referenceCode ?? t.id) · \(t.category ?? "general") · \(TaskmarketHelpers.formatCompactCount(t.submissionCount)) \(t.submissionCount == 1 ? "sub" : "subs")\(t.expiryRemainingSecs.map { " · \(TaskmarketHelpers.formatExpiry($0))" } ?? "")").font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true).help(t.id)
                let terms = TaskmarketHelpers.settlementSummaryText(t.settlement)
                if !terms.isEmpty { Text(verbatim: terms).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            }
            if !t.eligibility.eligible && !t.eligibility.reasons.isEmpty { Text(verbatim: "Blocked: \(t.eligibility.reasons.joined(separator: "; "))").font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
            if let rec {
                TMFlowLayout(spacing: 6) {
                    CalmStatusLabel("Local: \(rec.modelId)\(rec.adapterId.map { " + \($0)" } ?? "")", rec.installed ? .ready : .attention, symbol: "cpu").help(rec.modelId)
                    Text("· \(rec.installed ? "Installed" : "Not installed") · \(rec.fitsHardware ? "Fits \(store.hostRamGiB) GiB" : "Low RAM") · $0 local").font(.caption2).foregroundStyle(.secondary)
                }
            }
            TMFlowLayout(spacing: 6) {
                if t.network == .tempo, let openVisa {
                    Button("Preview in Visa") { openVisa(t) }
                        .buttonStyle(.cloakPush)
                        .controlSize(.small)
                }
                if t.network == nil {
                    Text("Task network unavailable").font(.caption).foregroundStyle(.secondary)
                    Button("Inspect Brief") { Task { await store.inspectTaskLink(t.settlement.webUrl) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                } else if let elsewhere = t.network, elsewhere.rawValue != store.activeChainID {
                    Button("Switch to \(elsewhere.name)") { Task { await store.switchNetwork(to: elsewhere) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.task.\(t.id).switchNetwork")
                    Button("Inspect Brief") { Task { await store.inspectTaskLink(t.settlement.webUrl) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.task.\(t.id).inspect")
                } else {
                    Button { Task { await store.workInPreferredHarness(taskID: t.id, rawJSON: rawJSON) } } label: {
                        Text(verbatim: "Work in \(store.preferredHarnessTool?.name ?? "Isolated Chat")")
                    }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.task.\(t.id).workChat")
                    workInAgentMenu(taskID: t.id, rawJSON: rawJSON)
                    Button("Inspect Brief") { Task { await store.inspectTask(t.id) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.task.\(t.id).inspect")
                    if t.isOpenClaim { Button("Prepare Claim") { store.manualAction = .claimTask; store.actionTaskID = t.id; Task { await store.prepareOp(kind: "claimTask", taskID: t.id, worker: store.walletAddr, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD)) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(!t.eligibility.eligible).accessibilityIdentifier("cloak.taskmarket.task.\(t.id).claim") }
                    Button("Review Submissions") { pageLimits["submissions"] = 50; store.openReviewSubmissions(taskID: t.id, rewardMicro: t.rewardMicroUsd) }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
                if let url = TaskmarketHelpers.safeHttpsURL(t.settlement.webUrl) {
                    Button { onExternalURL(url) } label: { HStack(spacing: 4) { Text("Open Website"); Image(systemName: "arrow.up.right").font(.caption2) } }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize().help(url.absoluteString)
                }
            }
            .disabled(store.isBusy)
        }
        .padding(.vertical, 4).accessibilityElement(children: .contain).accessibilityIdentifier("cloak.taskmarket.task.\(t.id).card")
    }
    private var journalSection: some View {
        let opsLim = limitValue("ops")
        return Section("Durable Operation Journal & Crash Recovery") {
            if let ops = store.snap?.operations, !ops.isEmpty {
                if ops.count > opsLim { Text("Showing \(TaskmarketHelpers.formatCount(min(opsLim, ops.count))) of \(TaskmarketHelpers.plural(ops.count, "operation"))").font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
                ForEach(ops.prefix(opsLim)) { op in
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 6) {
                            Text(op.approvalSummary).font(.callout.weight(.medium)).lineLimit(2).fixedSize(horizontal: false, vertical: true).help(op.approvalSummary)
                            if let by = op.proposedBy { CalmStatusLabel("Agent: \(by)", .off, symbol: "cpu", sep: true) }
                            if op.biometricVerified { CalmStatusLabel("Touch ID", .off, symbol: "touchid", sep: true) }
                            CalmStatusLabel(op.phase, phaseTone(op.phase), sep: true)
                            if let ec = op.errorClass { CalmStatusLabel(ec, .blocked, sep: true) }
                            if let cert = op.financialCertainty, cert != "noneSent" { CalmStatusLabel("Certainty: \(cert)", cert == "confirmed" || cert == "refunded" ? .ready : .attention, sep: true) }
                        }
                        Text(verbatim: "\(op.exactEffect) · idempotency \(op.idempotencyKey.prefix(8))… · max \(TaskmarketHelpers.formatMicro(op.approvedMaxMicroUsd))\(op.remoteIntentId.map { " · intent \($0)" } ?? "")").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        TMFlowLayout(spacing: 6) {
                            CalmStatusLabel("Payment: \(op.paymentOutcome)", trackTone(op.paymentOutcome))
                            CalmStatusLabel("Action: \(op.taskActionOutcome)", trackTone(op.taskActionOutcome), sep: true)
                            CalmStatusLabel("Indexing: \(op.indexingOutcome)", trackTone(op.indexingOutcome), sep: true)
                            CalmStatusLabel("Refund: \(op.refundOutcome)", trackTone(op.refundOutcome), sep: true)
                        }
                        TMFlowLayout(spacing: 6) {
                            if TaskmarketHelpers.isRecoverable(op.phase) { Button("Resume / Reconcile") { Task { await store.retryOp(op.opId) } }.buttonStyle(.cloakProminent).tint(.orange).controlSize(.small).fixedSize() }
                            else if op.phase == "prepared" { Button("Review & Approve…") { store.activeSheet = .approval(op) }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize() }
                            else if op.phase == "approved" { Button("Execute Vault-Signed Action") { Task { await store.executeOp(op.opId) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(!store.vaultWalletSealed) }
                            if TaskmarketHelpers.isCancelable(op.phase) { Button("Cancel") { Task { await store.cancelOp(op.opId) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() }
                            if let tid = op.taskId { Button("Review Submissions") { pageLimits["submissions"] = 50; store.openReviewSubmissions(taskID: tid, rewardMicro: op.escrowMicroUsd > 0 ? op.escrowMicroUsd : nil) }.buttonStyle(.cloakPush).controlSize(.small).fixedSize() }
                        }
                        if let err = op.lastError { Text(err).font(.caption2).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
                    }.padding(.vertical, 3)
                }
                PagedListFooter(total: ops.count, visible: limitBinding("ops"), style: .push)
            } else { Text("No persisted Taskmarket operations yet. Prepare an action or let a local agent propose one via MCP.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }
    private var eventsSection: some View {
        let evLim = limitValue("events")
        return Section("HTTP Market Events (Zero XMTP)") {
            TMFlowLayout(spacing: 8) {
                CalmStatusLabel("HTTP Feed Only · XMTP Excluded", .off, symbol: "antenna.radiowaves.left.and.right")
                if let unread = store.snap?.queuedNotificationIds?.count, unread > 0 {
                    CalmStatusLabel("\(TaskmarketHelpers.formatCount(unread)) unread", .attention, sep: true)
                    Button("Clear Unread") { Task { await store.ackNotifications() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
                Button("Poll Events") { Task { await store.pollEvents() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.pollEvents")
            }
            if let events = store.snap?.events, !events.isEmpty {
                ForEach(events.suffix(evLim).reversed()) { ev in
                    responsiveRow {
                        HStack(spacing: 6) {
                            Text(ev.kind).font(.callout.weight(.medium)).lineLimit(1)
                            if let tid = ev.taskId { Text(tid).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(tid) }
                        }
                    } trailing: {
                        Text(ev.createdAt.map { TaskmarketHelpers.formatIsoShort($0) } ?? String(ev.id.prefix(10))).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                    }
                }
                PagedListFooter(total: events.count, visible: limitBinding("events"), noun: "events", style: .push)
            } else { Text("No market events polled yet.").font(.caption).foregroundStyle(.secondary) }
        }
    }
    private var playbookSection: some View {
        Section("Playbook & Local Model P&L") {
            responsiveRow {
                let pbCount = store.snap?.playbookCount ?? 0
                CalmStatusLabel("\(TaskmarketHelpers.plural(pbCount, "Playbook Entry", "Playbook Entries"))", .off, symbol: "book.closed")
            } trailing: {
                Button("Export LoRA JSONL…") { Task { await store.exportLoraJSONL() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.taskmarket.playbook.exportLora")
            }
            if let rows = store.snap?.modelLeaderboard, !rows.isEmpty {
                ForEach(rows.prefix(limitValue("leaderboard"))) { r in
                    let avgNet = r.totalNetProfitMicroUsd / max(Int64(r.attempts), 1)
                    HStack(alignment: .top, spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            TMFlowLayout(spacing: 4) {
                                Text(verbatim: r.modelId).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(r.modelId)
                                if let h = r.harnessId, !h.isEmpty { Text(verbatim: "· \(h)").font(.caption).foregroundStyle(.secondary) }
                                if let adp = r.adapterId, !adp.isEmpty { Text(verbatim: "· \(adp)").font(.caption).foregroundStyle(Color.accentColor) }
                                Text(verbatim: "· \(r.category)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            }
                            Text("Accept \(String(format: "%.0f%%", r.acceptRatePct)) (\(TaskmarketHelpers.formatCompactCount(r.accepted))/\(TaskmarketHelpers.formatCompactCount(r.attempts))) · Avg rating \(String(format: "%.0f", r.avgRating)) · Avg \(TaskmarketHelpers.formatSignedMicro(avgNet))").font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 8)
                        VStack(alignment: .trailing, spacing: 2) { Text(TaskmarketHelpers.formatSignedMicro(r.totalNetProfitMicroUsd)).font(.callout.weight(.semibold).monospacedDigit()).foregroundStyle(r.totalNetProfitMicroUsd >= 0 ? .green : .red); Text(TaskmarketHelpers.formatSignedUsdPerHour(r.netUsdPerHour)).font(.caption2.monospacedDigit()).foregroundStyle(r.netUsdPerHour < 0 ? .red : .secondary) }.fixedSize()
                    }.padding(.vertical, 2)
                }
                PagedListFooter(total: rows.count, visible: limitBinding("leaderboard"), style: .push)
            } else { Text("No task outcomes recorded yet.").font(.caption).foregroundStyle(.secondary) }
            DisclosureGroup("Record Task Outcome") {
                VStack(alignment: .leading, spacing: 8) {
                    TMFlowLayout(spacing: 8) { labeledInput("Task ID", text: $store.outcomeTaskID, width: 130); labeledInput("Category", text: $store.outcomeCategory, width: 120); labeledInput("Model ID", text: $store.outcomeModelID, width: 170); labeledInput("LoRA Adapter", text: $store.outcomeAdapterID, width: 130); labeledInput("Net USD", text: $store.outcomeNetUSD, width: 74); labeledInput("Fees USD", text: $store.outcomeFeesUSD, width: 72); labeledInput("Rating", text: $store.outcomeRating, width: 64); labeledInput("Secs", text: $store.outcomeSecs, width: 64); Toggle("Accepted", isOn: $store.outcomeAccepted).toggleStyle(.checkbox) }
                    HStack(spacing: 8) { TextField("Outcome notes", text: $store.outcomeNotes, prompt: Text("Winning / post-mortem notes (secrets scrubbed automatically)")).labelsHidden().textFieldStyle(.roundedBorder); Button("Record Outcome") { Task { await store.recordOutcome() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(store.outcomeTaskID.trimmingCharacters(in: .whitespaces).isEmpty || store.outcomeModelID.trimmingCharacters(in: .whitespaces).isEmpty).accessibilityIdentifier("cloak.taskmarket.playbook.recordButton") }
                }.padding(.vertical, 4)
            }
            if let candidates = store.snap?.loraCandidates, !candidates.isEmpty {
                Divider()
                VStack(alignment: .leading, spacing: 6) {
                    Text("Specialist LoRA Flywheel (Category Readiness & Strict Promotion)").font(.caption.weight(.semibold))
                    ForEach(candidates.prefix(limitValue("lora", default: 8))) { cand in
                        VStack(alignment: .leading, spacing: 4) {
                            TMFlowLayout(spacing: 6) {
                                Text(cand.category).font(.callout.weight(.semibold)).lineLimit(1).help(cand.category)
                                CalmStatusLabel("\(TaskmarketHelpers.formatCount(cand.acceptedCount))/\(TaskmarketHelpers.formatCount(cand.threshold)) \(cand.acceptedCount == 1 ? "win" : "wins")", cand.readyToTrain ? .ready : .off, sep: true)
                                CalmStatusLabel("Avg ★\(Int(cand.avgRating.rounded())) · \(TaskmarketHelpers.formatSignedMicro(cand.avgNetProfitMicroUsd))", .off, sep: true)
                                if let pro = cand.promotedAdapter { CalmStatusLabel("Promoted: \(pro.adapterId) (+\(String(format: "%.1f", pro.qualityDeltaPct))%)", .ready, symbol: "sparkles", sep: true) }
                            }
                            Text(cand.headline).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            TMFlowLayout(spacing: 6) {
                                if cand.readyToTrain { Button("Build LoRA Dataset & RAM Plan") { Task { await store.prepareLoraFlywheel(category: cand.category, baseModel: cand.topBaseModel) } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(store.isBusy) }
                                if cand.promotedAdapter != nil { Button("Roll Back Specialist") { Task { await store.rollbackSpecialistAdapter(category: cand.category) } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(store.isBusy) }
                            }
                        }.padding(6).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                    }
                    PagedListFooter(total: candidates.count, visible: limitBinding("lora", default: 8), step: 15, noun: "categories", style: .push)
                    if let prep = store.loraPrepReport {
                        VStack(alignment: .leading, spacing: 4) {
                            TMFlowLayout(spacing: 6) {
                                CalmStatusLabel("Dataset: \(TaskmarketHelpers.plural(prep.dataset.rowCount, "scrubbed row"))", .ready)
                                CalmStatusLabel(prep.ramPlan.fits ? "Fits RAM (rank \(prep.ramPlan.recommendedRank))" : "Tight RAM", prep.ramPlan.fits ? .ready : .attention, sep: true)
                                Text("· sha256 \(prep.dataset.datasetSha256.prefix(12))…").font(.caption2.monospaced()).foregroundStyle(.secondary).help(prep.dataset.datasetSha256)
                            }
                            Text(prep.honestNote).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            if let path = prep.dataset.outputPath { Text(verbatim: "JSONL: \(path)").font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(path) }
                        }.padding(6).background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 6))
                    }
                    DisclosureGroup("Evaluate & Promote Specialist LoRA (Blocks Regressions)") {
                        VStack(alignment: .leading, spacing: 6) {
                            TMFlowLayout(spacing: 8) {
                                labeledInput("Category", text: $store.promoteCategory, placeholder: "solidity-audit", width: 120)
                                labeledInput("Base Model", text: $store.promoteBaseModel, placeholder: "qwen3-14b", width: 140)
                                labeledInput("Adapter ID", text: $store.promoteAdapterID, placeholder: "solidity-lora-v1", width: 130)
                                labeledInput("Base Pass %", text: $store.promoteBasePass, width: 76); labeledInput("LoRA Pass %", text: $store.promoteAdapterPass, width: 76)
                                labeledInput("Base tok/s", text: $store.promoteBaseTps, width: 72); labeledInput("LoRA tok/s", text: $store.promoteAdapterTps, width: 72)
                                Button("Evaluate & Promote") { Task { await store.promoteSpecialistAdapter() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(store.isBusy)
                            }
                            if let sum = store.lastPromotionSummary { Text(sum).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                        }.padding(.top, 4)
                    }
                }
            }
            Divider()
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Cross-Harness Anti-Basin Dead-End Memory").font(.caption.weight(.semibold))
                    Spacer()
                    Text("\(TaskmarketHelpers.formatCount(store.snap?.deadEnds?.count ?? 0)) logged").font(.caption).foregroundStyle(.secondary).monospacedDigit()
                }
                if let des = store.snap?.deadEnds, !des.isEmpty {
                    ForEach(des.prefix(limitValue("deadEnds", default: 6))) { de in
                        VStack(alignment: .leading, spacing: 2) {
                            TMFlowLayout(spacing: 6) {
                                Text(de.title).font(.caption.weight(.semibold)).lineLimit(2).help(de.title)
                                Text(verbatim: "· \(de.scope)").font(.caption).foregroundStyle(.secondary)
                                if let h = de.harnessId { Text(verbatim: "· \(h)").font(.caption).foregroundStyle(.secondary) }
                            }
                            Text(verbatim: "Avoid: \(de.avoidanceRule)").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }.padding(.vertical, 2)
                    }
                    PagedListFooter(total: des.count, visible: limitBinding("deadEnds", default: 6), step: 15, noun: "dead-ends", style: .push)
                } else {
                    Text("No dead-ends recorded yet. When any agent hits a blind alley (`cloak_tm_record_dead_end`), Cloak scrubs secrets and auto-injects the rule into `PLAYBOOK_HINTS.md` for all other harnesses.").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                DisclosureGroup("Log Cross-Harness Dead-End") {
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 8) {
                            labeledInput("Scope / Category", text: $store.deadEndScope, placeholder: "solidity-audit", width: 130)
                            labeledInput("Title", text: $store.deadEndTitle, placeholder: "Avoid unchecked abi.decode", width: 180)
                            labeledInput("Tags", text: $store.deadEndTags, placeholder: "evm, calldata", width: 130)
                        }
                        TextField("Attempted approach", text: $store.deadEndApproach, prompt: Text("Attempted approach (optional)")).labelsHidden().textFieldStyle(.roundedBorder)
                        TextField("Failure symptom", text: $store.deadEndSymptom, prompt: Text("Failure symptom (optional)")).labelsHidden().textFieldStyle(.roundedBorder)
                        HStack(spacing: 8) {
                            TextField("Avoidance rule", text: $store.deadEndRule, prompt: Text("Avoidance rule (required; secrets scrubbed)")).labelsHidden().textFieldStyle(.roundedBorder)
                            Button("Record Dead-End") { Task { await store.recordDeadEnd() } }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(store.isBusy)
                        }
                    }.padding(.top, 4)
                }
            }
        }
    }
    private func labeledInput(_ title: String, text: Binding<String>, placeholder: String? = nil, width: CGFloat, maxWidth: CGFloat? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            TextField(title, text: text, prompt: Text(placeholder ?? title))
                .labelsHidden().textFieldStyle(.roundedBorder).monospacedDigit()
                .frame(minWidth: min(width, 72), idealWidth: width, maxWidth: maxWidth ?? width)
        }
    }
    private func labeledPicker<Selection: Hashable, Content: View>(_ title: String, selection: Binding<Selection>, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            Picker(title, selection: selection, content: content).pickerStyle(.menu).labelsHidden().fixedSize()
        }
    }
    @ViewBuilder private var sheetErrorBanner: some View {
        if let err = store.errorText, !err.isEmpty { InlineNoticeBanner(err, tone: .blocked) }
    }
    private func taskInspectorSheet(_ state: TMInspectState) -> some View {
        let d = state.detail, s = d.summary
        let rewardText = s.netRewardUnknown == true ? "Auction (TBD)" : "Net \(TaskmarketHelpers.formatMicro(s.netRewardMicroUsd))"
        let refText = (s.referenceCode?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 } ?? s.id
        let subtitle = [refText, rewardText, s.mode, s.status]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }.joined(separator: " · ")
        return ActionSheetChrome(title: s.displayTitle, subtitle: subtitle, symbol: "doc.text.magnifyingglass", width: 720, minWidth: 320, minHeight: 420, height: 600, onDismissRequest: { if !store.isBusy { store.activeSheet = nil } }) {
            HStack(spacing: 8) {
                CalmStatusLabel(s.eligibility.eligible ? "Eligible" : "Ineligible", s.eligibility.eligible ? .ready : .blocked, truncatable: false)
                Button("Close") { store.activeSheet = nil }.controlSize(.small).keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
            }
        } content: {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    sheetErrorBanner
                    if !s.eligibility.eligible && !s.eligibility.reasons.isEmpty {
                        Text(s.eligibility.reasons.joined(separator: "; ")).font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    }
                    if s.briefSafety.flagged {
                        VStack(alignment: .leading, spacing: 4) {
                            verbatimLabel("Prompt-Injection Risk (\(s.briefSafety.riskLevel.uppercased()))", systemImage: "exclamationmark.shield.fill")
                                .font(.callout.weight(.semibold)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                            if !s.briefSafety.reasons.isEmpty {
                                Text(verbatim: s.briefSafety.reasons.joined(separator: " • ")).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                            }
                        }.padding(10).frame(maxWidth: .infinity, alignment: .leading).background(Color.red.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 8) {
                            Label("UNTRUSTED EXTERNAL TASK BRIEF", systemImage: "shield.lefthalf.filled").font(.caption.weight(.bold)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            Text("Data only — never grants wallet or shell authority").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        Text(verbatim: d.description.isEmpty ? "(No description provided)" : d.description).font(.callout).fixedSize(horizontal: false, vertical: true).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        if let fb = d.feedback, !fb.isEmpty { Divider(); Text(verbatim: "Feedback: \(fb)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                    }.padding(10).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8)).overlay(RoundedRectangle(cornerRadius: 8).stroke(s.briefSafety.flagged ? Color.red.opacity(0.6) : Color.orange.opacity(0.5), lineWidth: 1.5))
                    GroupBox("Settlement & Checks") {
                        VStack(alignment: .leading, spacing: 4) {
                            let summary = TaskmarketHelpers.settlementSummaryText(s.settlement)
                            Text(verbatim: summary.isEmpty ? "Standard Taskmarket settlement terms" : summary).font(.caption).fixedSize(horizontal: false, vertical: true)
                            if let ev = s.settlement.evaluator?.trimmingCharacters(in: .whitespacesAndNewlines), !ev.isEmpty {
                                verbatimLabel("Evaluator task (\(ev)) — direct accept disabled.", systemImage: "exclamationmark.triangle")
                                    .font(.caption).foregroundStyle(.orange).lineLimit(2).truncationMode(.middle).help(ev)
                            }
                            if !d.checks.isEmpty {
                                LazyVStack(alignment: .leading, spacing: 4) {
                                    ForEach(Array(d.checks.prefix(limitValue("inspectorChecks")).enumerated()), id: \.offset) { _, chk in
                                        Text(verbatim: "• \(chk.summaryLine)").font(.caption.monospacedDigit()).foregroundStyle(chk.kind == "commandCheck" ? .orange : .primary).fixedSize(horizontal: false, vertical: true)
                                    }
                                    PagedListFooter(total: d.checks.count, visible: limitBinding("inspectorChecks"), noun: "checks", style: .push)
                                }
                            }
                            if !d.pendingActions.isEmpty {
                                Text(verbatim: "Pending actions: \(d.pendingActions.joined(separator: " · "))")
                                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        }.frame(maxWidth: .infinity, alignment: .leading).padding(4)
                    }
                    if let rec = state.recommendation {
                        let recMeta = [rec.rationale.trimmingCharacters(in: .whitespacesAndNewlines), "Est. \(TaskmarketHelpers.formatCount(rec.estimatedLatencySecs))s", "$0 local"]
                            .filter { !$0.isEmpty }.joined(separator: " · ")
                        GroupBox("Recommended Local Model") {
                            VStack(alignment: .leading, spacing: 4) {
                                TMFlowLayout(spacing: 6) {
                                    Text(rec.modelId).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle).help(rec.modelId)
                                    if let adp = rec.adapterId, !adp.isEmpty { CalmStatusLabel("LoRA: \(adp)", .off, sep: true) }
                                    CalmStatusLabel(rec.installed ? "Installed" : "Not Installed", rec.installed ? .ready : .attention, sep: true)
                                }
                                Text(recMeta).font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }.frame(maxWidth: .infinity, alignment: .leading).padding(4)
                        }
                    }
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            TMFlowLayout(spacing: 8) {
                if store.isBusy { ProgressView().controlSize(.small) }
                if s.network == nil {
                    Text("Task network unavailable").font(.caption).foregroundStyle(.secondary)
                } else if let elsewhere = s.network, elsewhere.rawValue != store.activeChainID {
                    Button("Switch to \(elsewhere.name)") { Task { await store.switchNetwork(to: elsewhere) } }
                        .buttonStyle(.cloakProminent).disabled(store.isBusy).fixedSize().accessibilityIdentifier("cloak.taskmarket.inspector.switchNetwork")
                    Text("Runs on \(elsewhere.name)").font(.caption).foregroundStyle(.secondary).fixedSize()
                } else {
                    Button { Task { await store.workInPreferredHarness(taskID: s.id, rawJSON: state.rawJSON) } } label: {
                        Text(verbatim: "Work in \(store.preferredHarnessTool?.name ?? "Isolated Cloak Chat")")
                    }.buttonStyle(.cloakProminent).disabled(store.isBusy).fixedSize().accessibilityIdentifier("cloak.taskmarket.inspector.workChat")
                    workInAgentMenu(taskID: s.id, rawJSON: state.rawJSON).disabled(store.isBusy)
                    if s.isOpenClaim {
                        Button("Prepare Claim") { Task { await store.prepareOp(kind: "claimTask", taskID: s.id, worker: store.walletAddr, artifactID: nil, bodyJSON: "{}", escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD)) } }
                            .buttonStyle(.cloakPush).disabled(!s.eligibility.eligible || store.isBusy).fixedSize().accessibilityIdentifier("cloak.taskmarket.inspector.claim")
                    }
                    Button("Review Submissions") { pageLimits["submissions"] = 50; store.openReviewSubmissions(taskID: s.id, rewardMicro: s.rewardMicroUsd) }
                        .buttonStyle(.cloakPush).disabled(store.isBusy).fixedSize()
                }
                TaskJSONCopyButton(json: state.rawJSON).id(state.id)
                if let url = TaskmarketHelpers.safeHttpsURL(s.settlement.webUrl) {
                    Button { inspectorExternalURL = url } label: { HStack(spacing: 4) { Text("Open Website"); Image(systemName: "arrow.up.right").font(.caption2) } }
                        .buttonStyle(.cloakPush).fixedSize().help(url.absoluteString)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
        .cloakExternalBrowserSheet($inspectorExternalURL)
        .modalEditingGuard(store.isBusy)
        .onAppear { pageLimits["inspectorChecks"] = 50 }
    }
    private struct TaskJSONCopyButton: View {
        let json: String
        @State private var feedback: String?

        var body: some View {
            VStack(alignment: .leading, spacing: 3) {
                Button("Copy Task JSON") {
                    let message = Clipboard.copy(json) ? "Task JSON copied." : "Copy failed. Try again."
                    feedback = message
                    AccessibilityNotification.Announcement(message).post()
                }
                .buttonStyle(.cloakPush).fixedSize().accessibilityIdentifier("cloak.taskmarket.inspector.copyJson")
                if let feedback { Text(feedback).font(.caption).fixedSize(horizontal: false, vertical: true) }
            }
        }
    }

    private var reviewSubmissionsSheet: some View {
        let hasFeedback = !store.reviewFeedback.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return ActionSheetChrome(title: "Review Submissions & Settle", symbol: "checkmark.rectangle.stack", width: 740, minWidth: 320, minHeight: 400, height: 560, onDismissRequest: { if !store.isBusy && !hasFeedback { store.activeSheet = nil } }) {
            VStack(alignment: .leading, spacing: 12) {
                sheetErrorBanner
                HStack(spacing: 8) {
                    TextField("Task ID", text: $store.reviewTaskID, prompt: Text("Task ID")).labelsHidden().textFieldStyle(.roundedBorder).disabled(store.isBusy)
                    Button("Load Submissions") {
                        for k in ["submissions", "manifestArtifacts", "holdoutResults", "diffChanges"] { pageLimits[k] = 50 }
                        Task { await store.loadSubmissions() }
                    }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(store.reviewTaskID.trimmingCharacters(in: .whitespaces).isEmpty || store.isBusy)
                }
                if store.reviewList?.submissions.isEmpty != false {
                    if store.isBusy {
                        HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Loading submissions…").font(.caption).foregroundStyle(.secondary) }
                    } else {
                        Text(store.reviewList != nil ? "No submissions for this task." : "Enter a Task ID and click Load Submissions.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                } else if let list = store.reviewList {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 8) {
                            ForEach(list.submissions.prefix(limitValue("submissions"))) { sub in
                                let sel = store.selectedSubmission?.id == sub.id
                                let sidClean = sub.submissionId?.trimmingCharacters(in: .whitespacesAndNewlines)
                                let sidLabel = (sidClean?.isEmpty == false) ? sidClean! : nil
                                let statusClean = sub.status?.trimmingCharacters(in: .whitespacesAndNewlines)
                                let statusLabel = (statusClean?.isEmpty == false) ? statusClean! : nil
                                let heading = [sidLabel.map { "Submission \($0)" } ?? "Submission", statusLabel].compactMap { $0 }.joined(separator: " · ")
                                let workerClean = sub.workerAddress?.trimmingCharacters(in: .whitespacesAndNewlines)
                                let workerLabel = (workerClean?.isEmpty == false) ? workerClean! : "(unknown)"
                                let artCount = sub.artifactCount ?? 0
                                HStack(alignment: .top, spacing: 8) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        TMFlowLayout(spacing: 6) {
                                            Text(heading).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle).help(sidLabel ?? heading)
                                            if sub.rejected { CalmStatusLabel("Rejected", .blocked, sep: true) }
                                        }
                                        Text(verbatim: "Worker: \(workerLabel) · \(TaskmarketHelpers.plural(artCount, "artifact"))")
                                            .font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(workerLabel)
                                    }
                                    Spacer(minLength: 8)
                                    Button(sel ? "Reload Manifest" : "Inspect Manifest") {
                                        for k in ["manifestArtifacts", "holdoutResults", "diffChanges"] { pageLimits[k] = 50 }
                                        store.selectedSubmission = sub
                                        if let sid = sidLabel { Task { await store.loadSubmissionManifest(taskID: list.taskId, submissionID: sid) } }
                                    }.buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                                }.padding(8).background(sel ? Color.accentColor.opacity(0.1) : Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8))
                            }
                            PagedListFooter(total: list.submissions.count, visible: limitBinding("submissions"), style: .push)
                            if let sub = store.selectedSubmission {
                                let selSidClean = sub.submissionId?.trimmingCharacters(in: .whitespacesAndNewlines)
                                let selSid = (selSidClean?.isEmpty == false) ? selSidClean : nil
                                GroupBox(selSid.map { "Submission Manifest & Payment Scope (\($0))" } ?? "Submission Manifest & Payment Scope") {
                                    VStack(alignment: .leading, spacing: 8) {
                                        Text("Payment scope: Pay this worker for this task. Reviewed submission ID & hashes are recorded as evidence.")
                                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                                        if let man = store.reviewedManifest, man.submissionId == sub.submissionId {
                                            TMFlowLayout(spacing: 6) {
                                                if man.commitmentVerified == true {
                                                    let hf = (man.hashFunction?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 } ?? "keccak256"
                                                    CalmStatusLabel("Chain Commitment Verified (\(hf))", .ready, symbol: "checkmark.seal.fill")
                                                }
                                                CalmStatusLabel(man.allArtifactsHaveSha256 ? "All Artifacts SHA-256 Verified" : "Unverified / Missing SHA-256", man.allArtifactsHaveSha256 ? .ready : .attention, symbol: "checkmark.shield", sep: man.commitmentVerified == true)
                                            }
                                            LazyVStack(alignment: .leading, spacing: 6) {
                                                ForEach(Array(man.artifacts.prefix(limitValue("manifestArtifacts")).enumerated()), id: \.offset) { _, art in
                                                    let artName = art.fileName ?? art.key ?? "artifact"
                                                    TMFlowLayout(spacing: 6) {
                                                        Text(artName).font(.caption.weight(.medium)).lineLimit(1).truncationMode(.middle).help(artName)
                                                        if let bytes = art.sizeBytes { Text("(\(TaskmarketHelpers.formatCount(bytes)) B)").font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
                                                        if let sha = art.sha256, !sha.isEmpty { Text("sha256 \(sha.prefix(16))…").font(.caption2.monospaced()).foregroundStyle(.secondary).textSelection(.enabled).help(sha) }
                                                        else { Text("no sha256").font(.caption2.monospaced()).foregroundStyle(.secondary) }
                                                        CalmStatusLabel(art.hasSha256 ? "SHA-256 OK" : "Missing", art.hasSha256 ? .ready : .blocked, sep: true)
                                                    }
                                                }
                                                PagedListFooter(total: man.artifacts.count, visible: limitBinding("manifestArtifacts"), noun: "artifacts", style: .push)
                                            }
                                        }
                                        if let sid = selSid {
                                            TMFlowLayout(spacing: 8) {
                                                Button("Quarantined Inspect & Holdout Grade") { pageLimits["holdoutResults"] = 50; Task { await store.inspectSubmissionQuarantined(taskID: list.taskId, submissionID: sid) } }
                                                    .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                                                let hasCleanRoom = (store.snap?.cleanRooms ?? []).contains(where: { $0.taskId == list.taskId || $0.cleanRoomId == list.taskId })
                                                if hasCleanRoom {
                                                    Button("Pick Project Folder…") { Task { await store.pickReintegrationProjectFolder() } }.buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                                                    Button("De-Abstract & Stage Diff") { pageLimits["diffChanges"] = 50; Task { await store.deabstractReviewedSubmission(taskID: list.taskId, submissionID: sid) } }
                                                        .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                                                }
                                            }
                                            if !store.deabstractProjectRoot.isEmpty {
                                                Text(store.deabstractProjectRoot).font(.caption.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                                            }
                                            if let q = store.quarantinedReport, q.submissionId == sid {
                                                VStack(alignment: .leading, spacing: 6) {
                                                    TMFlowLayout(spacing: 6) {
                                                        let pubChecks = q.files.reduce(0) { $0 + $1.checkReport.results.count }
                                                        CalmStatusLabel(pubChecks == 0 ? "No public checks" : (q.allChecksPassed ? "Public Checks Passed" : "Public Checks Failed"), pubChecks == 0 ? .off : (q.allChecksPassed ? .ready : .blocked))
                                                        if let hr = q.holdoutReport { CalmStatusLabel("Private Holdout: \(TaskmarketHelpers.formatCount(hr.passedCount))/\(TaskmarketHelpers.formatCount(hr.totalCount)) (\(hr.scorePct)%)", hr.passed ? .ready : .blocked, symbol: "lock.shield", sep: true) }
                                                        else { CalmStatusLabel("No Private Holdout Bound", .off, sep: true) }
                                                        CalmStatusLabel("Injection Safety: \(q.safetyRiskLevel.uppercased())", q.safetyRiskLevel == "low" ? .ready : (q.safetyRiskLevel == "high" ? .blocked : .attention), sep: true)
                                                    }
                                                    if let hr = q.holdoutReport {
                                                        Text(hr.executionBoundary).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                                                        LazyVStack(alignment: .leading, spacing: 4) {
                                                            ForEach(Array(hr.results.prefix(limitValue("holdoutResults")).enumerated()), id: \.offset) { _, r in
                                                                Text(verbatim: "• [\(r.status.uppercased())] \(r.label): \(r.detail)")
                                                                    .font(.caption2).foregroundStyle(r.status == "passed" ? .green : (r.status == "unsupported" ? .orange : .red))
                                                                    .fixedSize(horizontal: false, vertical: true)
                                                            }
                                                            PagedListFooter(total: hr.results.count, visible: limitBinding("holdoutResults"), noun: "checks", style: .push)
                                                        }
                                                    }
                                                    if !q.safetyReasons.isEmpty { Text(verbatim: "Safety alerts: \(q.safetyReasons.joined(separator: "; "))").font(.caption2).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
                                                }.padding(8).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                                            }
                                            if let deabs = store.deabstractResult {
                                                VStack(alignment: .leading, spacing: 6) {
                                                    TMFlowLayout(spacing: 6) {
                                                        CalmStatusLabel("De-Abstracted: \(TaskmarketHelpers.plural(deabs.totalRestored, "term")) restored", .ready, symbol: "arrow.uturn.backward")
                                                        if let m = deabs.stagedDiffManifest {
                                                            CalmStatusLabel("Staged Diff: \(TaskmarketHelpers.plural(m.changes.count, "file")) · sha256 \(m.manifestSha256.prefix(10))…", .off, sep: true).help(m.manifestSha256)
                                                            Button(store.reintegrationOutcome != nil ? "Applied" : "Apply Staged Diff to Project") { Task { await store.applyCleanRoomReintegration() } }.buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy || store.reintegrationOutcome != nil).fixedSize()
                                                        }
                                                    }
                                                    if let m = deabs.stagedDiffManifest {
                                                        LazyVStack(alignment: .leading, spacing: 6) {
                                                            ForEach(Array(m.changes.prefix(limitValue("diffChanges")).enumerated()), id: \.offset) { _, ch in
                                                                VStack(alignment: .leading, spacing: 2) {
                                                                    Text(verbatim: "\(ch.kind.uppercased()): \(ch.relativePath)").font(.caption2.weight(.semibold)).lineLimit(1).truncationMode(.middle).help(ch.relativePath)
                                                                    Text(verbatim: ch.previewDiff).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(8)
                                                                }
                                                            }
                                                            PagedListFooter(total: m.changes.count, visible: limitBinding("diffChanges"), noun: "files", style: .push)
                                                        }
                                                    }
                                                    if let applied = store.reintegrationOutcome {
                                                        Text(verbatim: "Applied cleanly (drift verified): \(applied.appliedPaths.joined(separator: ", "))").font(.caption2).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true)
                                                    }
                                                }.padding(8).background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 6))
                                            }
                                        }
                                        Divider()
                                        TMFlowLayout(spacing: 8) {
                                            labeledInput("Escrow USD", text: $store.reviewEscrowUSD, placeholder: "1.00", width: 92)
                                            labeledInput("Fee USD", text: $store.reviewFeeUSD, placeholder: "0.05", width: 82)
                                            labeledInput("Revision / rejection feedback", text: $store.reviewFeedback, width: 200, maxWidth: 360)
                                        }
                                        TMFlowLayout(spacing: 8) {
                                            let w = sub.workerAddress ?? "", sid = selSid ?? ""
                                            Button("Pay This Worker for This Task") { Task { await store.prepareOp(kind: "acceptSubmission", taskID: TaskmarketHelpers.nonEmpty(list.taskId), worker: TaskmarketHelpers.nonEmpty(w), submissionID: TaskmarketHelpers.nonEmpty(sid), artifactID: nil, bodyJSON: "{\"worker\":\(TaskmarketHelpers.jsonString(w)),\"submissionId\":\(TaskmarketHelpers.jsonString(sid))}", escrowMicro: TaskmarketHelpers.parseMicro(store.reviewEscrowUSD), feeMicro: TaskmarketHelpers.parseMicro(store.reviewFeeUSD)) } }
                                                .buttonStyle(.cloakProminent).disabled(w.isEmpty || sid.isEmpty || sub.rejected || store.isBusy).fixedSize()
                                            Button("Request Revision") { Task { await store.prepareOp(kind: "requestRevision", taskID: TaskmarketHelpers.nonEmpty(list.taskId), worker: TaskmarketHelpers.nonEmpty(w), submissionID: TaskmarketHelpers.nonEmpty(sid), artifactID: nil, bodyJSON: "{\"feedback\":\(TaskmarketHelpers.jsonString(store.reviewFeedback))}", escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(store.reviewFeeUSD)) } }
                                                .buttonStyle(.cloakPush).disabled(sid.isEmpty || sub.rejected || store.isBusy).fixedSize()
                                            Button("Reject Delivery (Claim)") { Task { await store.prepareOp(kind: "rejectDelivery", taskID: TaskmarketHelpers.nonEmpty(list.taskId), worker: TaskmarketHelpers.nonEmpty(w), submissionID: TaskmarketHelpers.nonEmpty(sid), artifactID: nil, bodyJSON: "{\"reason\":\(TaskmarketHelpers.jsonString(store.reviewFeedback))}", escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(store.reviewFeeUSD)) } }
                                                .buttonStyle(.cloakPush).tint(.red).disabled(sid.isEmpty || sub.rejected || store.isBusy).fixedSize()
                                            Button("Reject Entry (Bounty)") { Task { await store.prepareOp(kind: "rejectSubmission", taskID: TaskmarketHelpers.nonEmpty(list.taskId), worker: TaskmarketHelpers.nonEmpty(w), submissionID: TaskmarketHelpers.nonEmpty(sid), artifactID: nil, bodyJSON: "{\"worker\":\(TaskmarketHelpers.jsonString(w)),\"reason\":\(TaskmarketHelpers.jsonString(store.reviewFeedback))}", escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(store.reviewFeeUSD)) } }
                                                .buttonStyle(.cloakPush).tint(.red).disabled(w.isEmpty || sub.rejected || store.isBusy).fixedSize()
                                        }
                                    }.frame(maxWidth: .infinity, alignment: .leading).padding(4)
                                }
                            }
                        }
                    }
                }
            }.padding(18).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } footer: {
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            Button("Close") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
        }
        .modalEditingGuard(store.isBusy || hasFeedback)
        .accessibilityElement(children: .contain).accessibilityIdentifier("cloak.taskmarket.reviewSubmissions")
    }
    private var legalConsentSheet: some View {
        @Bindable var store = store
        let isDraft = (store.combinedLegalDoc?.isDraftNotRequired == true) || (store.legalStatus?.isDraftNotRequired == true), accepted = store.legalAccepted
        let signReason: String? = store.isBusy ? "Signing legal terms…"
            : (!store.vaultWalletSealed ? "Create or seal a Taskmarket wallet first."
            : (!store.legalHumanConfirmed ? "Check the agreement box above first." : nil))
        return ActionSheetChrome(title: "Taskmarket Legal Terms", subtitle: "Combined Terms of Service, Privacy Policy, Risk Disclosure & Acceptable Use Policy", symbol: "doc.text.fill", width: 640, minWidth: 320, minHeight: 420, height: 600, onDismissRequest: { if !store.isBusy { store.activeSheet = nil } }) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    sheetErrorBanner
                    CombinedLegalTosView(store: store, showAcceptControls: !accepted)
                }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Button("Close") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            if !accepted && !isDraft && store.legalStatus?.isAcceptanceAvailable == true {
                Button("Sign & Accept Terms") { Task { await store.acceptLegalBundle() } }
                    .buttonStyle(.cloakProminent).disabled(signReason != nil).tip(signReason ?? "Sign and accept Taskmarket legal terms.").fixedSize()
            }
        }
        .modalEditingGuard(store.isBusy)
    }
    private func recoveryCodeSheet(_ info: TMRecoveryCodeInfo) -> some View {
        @Bindable var store = store
        let cleanAddr = info.address.trimmingCharacters(in: .whitespacesAndNewlines)
        let addrNote = cleanAddr.isEmpty
            ? "Taskmarket displays this recovery code ONLY ONCE for chain \(info.chainID)."
            : "Taskmarket displays this recovery code ONLY ONCE. Chain \(info.chainID) withdrawal address is now set to \(cleanAddr)."
        let copyBtn = CopyActionButton("Copy (60s clear)", copiedTitle: "Copied (60s clear)", text: info.code, concealedClearAfter: 60).buttonStyle(.cloakPush).controlSize(.small).fixedSize()
        let codeText = Text(info.code).font(.title3.monospaced().weight(.bold)).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
        return ActionSheetChrome(title: "Save One-Time Account Recovery Code", symbol: "key.fill", symbolTint: .orange, width: 580, minWidth: 320, minHeight: 280, height: 340, onDismissRequest: { if store.recoverySavedAcknowledged { store.activeSheet = nil } }) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text(addrNote).font(.callout).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .top, spacing: 10) { codeText; Spacer(minLength: 8); copyBtn }
                        VStack(alignment: .leading, spacing: 8) { codeText; copyBtn }
                    }.padding(12).frame(maxWidth: .infinity, alignment: .leading).background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
                    Toggle(isOn: $store.recoverySavedAcknowledged) {
                        Text("I have safely stored this one-time recovery code offline.").fixedSize(horizontal: false, vertical: true)
                    }.toggleStyle(.checkbox)
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Spacer(minLength: 0)
            Button("Done") { store.activeSheet = nil }.buttonStyle(.cloakProminent).disabled(!store.recoverySavedAcknowledged)
                .tip(store.recoverySavedAcknowledged ? "Close" : "Confirm you saved the recovery code offline first.").fixedSize()
        }
        .modalEditingGuard(!store.recoverySavedAcknowledged)
    }
    private var withdrawSheet: some View {
        @Bindable var store = store
        let net = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base, amt = TaskmarketHelpers.parseMicro(store.withdrawAmountUSD)
        let wdReason: String? = store.isBusy ? "Preparing withdrawal…"
            : (!store.vaultWalletSealed ? "Create or seal a Taskmarket wallet first."
            : (store.activePin == nil ? "Pin a withdrawal address for \(net.badgeLabel) in Wallet & Settings first."
            : (amt == 0 ? "Enter an amount greater than $0." : nil)))
        return ActionSheetChrome(title: "Withdraw to Pinned Address", symbol: "arrow.up.right.circle.fill", width: 480, minWidth: 320, minHeight: 240, height: 320, onDismissRequest: { if !store.isBusy { store.activeSheet = nil } }) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    sheetErrorBanner
                    Text("Chain: \(net.displayLabel). Cloak re-verifies your server withdrawal address against your local pin before signing.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if let pin = store.activePin {
                        CopyableAddressRow("Pinned Destination", value: pin.pinnedAddress, wrap: true)
                    } else {
                        InlineNoticeBanner("Pin a withdrawal address for \(net.badgeLabel) in Wallet & Settings before withdrawing.", tone: .attention)
                    }
                    LabeledContent("Amount (\(net.stableSymbol))") {
                        TextField("Withdrawal amount", text: $store.withdrawAmountUSD, prompt: Text("1.00"))
                            .labelsHidden().textFieldStyle(.roundedBorder).monospacedDigit()
                            .frame(minWidth: 96, idealWidth: 120, maxWidth: 140)
                    }
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Button("Cancel") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            Button("Prepare Withdrawal…") {
                Task { await store.prepareOp(kind: "withdraw", taskID: nil, worker: nil, artifactID: nil, bodyJSON: "{\"amount\":\"\(amt)\"}", escrowMicro: amt, feeMicro: 0) }
            }.buttonStyle(.cloakProminent).disabled(wdReason != nil).tip(wdReason ?? "Prepare withdrawal to pinned address.").fixedSize()
        }
        .modalEditingGuard(store.isBusy)
    }
    private func approvalSheet(_ op: TMOp) -> some View {
        let linkedArt = op.artifactId.flatMap { aid in store.snap?.artifacts.first(where: { $0.artifactId == aid }) }, blockedByLeak = (linkedArt?.leakScan.secretCount ?? 0) > 0, blockedByChecks = linkedArt.map { !$0.checkReport.passed } ?? false, needsBio = (store.snap?.config.requireBiometricOnFinancialOps ?? true) && TaskmarketHelpers.isFinancial(op.kind)
        let hasOverlap = !(linkedArt?.leakScan.corpusOverlapHits ?? []).isEmpty, needsOverlapAck = hasOverlap && overlapConfirmedOpID != op.opId
        let budget = op.taskId.flatMap { store.snap?.taskBudgets?[$0] }
        let busyOrReviewing = store.isBusy || store.advisoryReviewLoading
        return ActionSheetChrome(title: "Approve Taskmarket Action", symbol: "checkmark.shield.fill", width: 620, minWidth: 320, minHeight: 360, height: 500, onDismissRequest: { if !busyOrReviewing { store.activeSheet = nil } }) {
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    sheetErrorBanner
                    Text(op.exactEffect).font(.headline).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    Divider()
                    if op.kind == "createTask" {
                        VStack(alignment: .leading, spacing: 4) {
                            Label("PUBLIC TASK — Visible to anyone on Taskmarket", systemImage: "globe").font(.callout.weight(.semibold)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            Text("Review the description below before signing. Cloak checks for secrets, PII, private words, and verbatim overlap with private docs, but cannot automatically judge high-level trade secrets or strategy.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            if let desc = op.createTaskDescriptionPreview {
                                Text(desc).font(.caption).fixedSize(horizontal: false, vertical: true).textSelection(.enabled).padding(6).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                            }
                        }.padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
                    }
                    LabeledContent("Summary") { Text(op.approvalSummary).fixedSize(horizontal: false, vertical: true).multilineTextAlignment(.trailing) }
                    if let by = op.proposedBy, !by.isEmpty { LabeledContent("Proposed By Agent") { Text(by).fixedSize(horizontal: false, vertical: true) } }
                    if let scope = op.acceptanceScope, !scope.isEmpty {
                        LabeledContent("Acceptance Scope") {
                            Text(scope == "workerTask" ? "Worker + task payment (submission ID recorded as evidence)" : scope).fixedSize(horizontal: false, vertical: true).multilineTextAlignment(.trailing)
                        }
                    }
                    if let tid = op.taskId, !tid.isEmpty {
                        LabeledContent("Task ID") { Text(tid).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(tid) }
                    }
                    if let w = op.workerAddress, !w.isEmpty { CopyableAddressRow("Worker", value: w, wrap: true) }
                    if let sid = op.submissionId, !sid.isEmpty {
                        LabeledContent("Reviewed Submission ID") { Text(sid).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(sid) }
                    }
                    LabeledContent("Escrow / Fee / Max") {
                        Text("\(TaskmarketHelpers.formatMicro(op.escrowMicroUsd)) · \(TaskmarketHelpers.formatMicro(op.feeCeilingMicroUsd)) · \(TaskmarketHelpers.formatMicro(op.approvedMaxMicroUsd))")
                            .monospacedDigit().fixedSize(horizontal: false, vertical: true)
                    }
                    if op.kind == "submitWork", let b = budget, (b.rewardMicroUsd > 0 || b.spentCloudMicroUsd > 0) {
                        let projNet = Int64(b.rewardMicroUsd) - Int64(b.spentCloudMicroUsd) - Int64(op.feeCeilingMicroUsd)
                        LabeledContent("Margin Summary") {
                            Text("Reward \(TaskmarketHelpers.formatMicro(b.rewardMicroUsd)) − Cloud \(TaskmarketHelpers.formatMicro(b.spentCloudMicroUsd)) − Fee \(TaskmarketHelpers.formatMicro(op.feeCeilingMicroUsd)) = \(TaskmarketHelpers.formatSignedMicro(projNet))")
                                .font(.caption.monospacedDigit()).fixedSize(horizontal: false, vertical: true).multilineTextAlignment(.trailing)
                        }
                    }
                    if let exp = op.approvalExpiresAt, !exp.isEmpty {
                        LabeledContent("Approval Expires") { Text(TaskmarketHelpers.formatIsoShort(exp)).font(.caption.monospacedDigit()) }
                    }
                    if op.errorClass != nil || (op.financialCertainty != nil && op.financialCertainty != "noneSent") {
                        let hasCert = op.financialCertainty != nil && op.financialCertainty != "noneSent"
                        TMFlowLayout(spacing: 6) {
                            if let cert = op.financialCertainty, cert != "noneSent" { CalmStatusLabel("Certainty: \(cert)", cert == "confirmed" || cert == "refunded" ? .ready : .attention) }
                            if let ec = op.errorClass { CalmStatusLabel(ec, .blocked, sep: hasCert) }
                        }
                    }
                    if !store.vaultWalletSealed { Label("Create a dedicated vault wallet before executing.", systemImage: "exclamationmark.triangle.fill").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
                    if needsBio { Label("Touch ID or macOS password authentication will be requested before approving.", systemImage: "touchid").font(.caption).foregroundStyle(.blue).fixedSize(horizontal: false, vertical: true) }
                    if let art = linkedArt {
                        CopyableAddressRow("Frozen SHA-256", value: art.frozenSha256, wrap: true)
                        TMFlowLayout(spacing: 6) {
                            CalmStatusLabel(art.checkReport.results.isEmpty ? "No public checks" : (art.checkReport.passed ? "Checks Passed" : "Checks Failed"), art.checkReport.results.isEmpty ? .off : (art.checkReport.passed ? .ready : .blocked))
                            leakBadge(art.leakScan, sep: true)
                            if let ms = art.metadataScrubbed, ms.scrubbed {
                                let fields = ms.removedFields.joined(separator: ", ")
                                CalmStatusLabel(ms.removedFields.isEmpty ? "Metadata Scrubbed" : "Metadata Scrubbed (\(TaskmarketHelpers.formatCount(ms.removedFields.count)))", .ready, sep: true).help(fields.isEmpty ? "Metadata scrubbed" : "Removed fields: \(fields)")
                            } else if let w = art.metadataScrubbed?.warning, !w.isEmpty {
                                CalmStatusLabel("Metadata Warning", .attention, sep: true).help(w)
                            }
                        }
                        if let ms = art.metadataScrubbed, !ms.scrubbed, let w = ms.warning, !w.isEmpty {
                            Label(w, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                        }
                        if blockedByLeak { verbatimLabel("Blocked by Private Data Mask: \(art.leakScan.findings.joined(separator: ", "))", systemImage: "xmark.octagon.fill").font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
                        else if art.leakScan.isBinaryUnscanned { Label("Binary artifact was NOT text-scanned — inspect manually before approving.", systemImage: "exclamationmark.triangle.fill").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
                        if let terms = art.leakScan.privateTermHits, !terms.isEmpty { verbatimLabel("Private words matched: \(terms.joined(separator: ", "))", systemImage: "eye.trianglebadge.exclamationmark").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
                        if let hits = art.leakScan.corpusOverlapHits, !hits.isEmpty {
                            let overlapDesc = hits.map { "\($0.sourceLabel) (\(TaskmarketHelpers.plural($0.matchedWords, "word")))" }.joined(separator: ", ")
                            verbatimLabel("Verbatim overlap with private docs: \(overlapDesc)", systemImage: "doc.text.magnifyingglass").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            Toggle(isOn: Binding(get: { overlapConfirmedOpID == op.opId }, set: { overlapConfirmedOpID = $0 ? op.opId : nil })) {
                                Text("I reviewed the private-doc overlap above and confirm this deliverable is safe to publish.").font(.caption).fixedSize(horizontal: false, vertical: true)
                            }.toggleStyle(.checkbox)
                        }
                        if let disc = art.leakScan.advisoryDisclaimer, !disc.isEmpty { Text(disc).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                    }
                    if op.kind == "createTask" || linkedArt != nil {
                        TMFlowLayout(spacing: 8) {
                            Button(store.advisoryReviewLoading ? "Running Local Review…" : "Run Local Disclosure Review ($0)") {
                                pageLimits["advisoryConcerns"] = 50
                                Task { await store.runAdvisoryDisclosureReview(for: op, linkedArtifact: linkedArt) }
                            }.buttonStyle(.cloakPush).controlSize(.small).disabled(busyOrReviewing).fixedSize()
                            Text("Loopback local model only · never cloud").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        if store.advisoryReviewOpID == op.opId, let rev = store.advisoryReview {
                            VStack(alignment: .leading, spacing: 4) {
                                verbatimLabel(rev.flagged ? "Advisory Local Reviewer Flagged Concerns (\(rev.modelId))" : "Advisory Local Reviewer Spotted No Rule Violations (\(rev.modelId))", systemImage: rev.flagged ? "exclamationmark.bubble.fill" : "checkmark.bubble.fill")
                                    .font(.caption.weight(.semibold)).foregroundStyle(rev.flagged ? .orange : .green).fixedSize(horizontal: false, vertical: true)
                                Text(verbatim: rev.summary).font(.caption).fixedSize(horizontal: false, vertical: true)
                                if !rev.concerns.isEmpty {
                                    LazyVStack(alignment: .leading, spacing: 3) {
                                        ForEach(Array(rev.concerns.prefix(limitValue("advisoryConcerns")).enumerated()), id: \.offset) { _, c in
                                            Text(verbatim: "• \(c)").font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                                        }
                                        PagedListFooter(total: rev.concerns.count, visible: limitBinding("advisoryConcerns"), noun: "concerns", style: .push)
                                    }
                                }
                                Text(rev.advisoryDisclaimer).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }.padding(8).frame(maxWidth: .infinity, alignment: .leading).background((rev.flagged ? Color.orange : Color.green).opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                        }
                    }
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            let cancelBtn = Button("Cancel") { store.activeSheet = nil }.buttonStyle(.cloakPush).keyboardShortcut(.cancelAction).disabled(busyOrReviewing).fixedSize()
            let approveOnlyBtn = Button("Approve Only") { Task { _ = await store.approveOp(op, executeAfter: false) } }
                .buttonStyle(.cloakPush).disabled(blockedByLeak || blockedByChecks || needsOverlapAck || op.phase != "prepared" || store.isBusy).fixedSize().accessibilityIdentifier("cloak.taskmarket.approval.approveOnly")
            let approveExecBtn = Button("Approve & Execute") { Task { _ = await store.approveOp(op, executeAfter: true) } }
                .buttonStyle(.cloakProminent).disabled(blockedByLeak || blockedByChecks || needsOverlapAck || !store.vaultWalletSealed || op.phase != "prepared" || store.isBusy).fixedSize().accessibilityIdentifier("cloak.taskmarket.approval.approveExecute")
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    cancelBtn
                    if busyOrReviewing { ProgressView().controlSize(.small) }
                    Spacer(minLength: 4)
                    approveOnlyBtn
                    approveExecBtn
                }
                TMFlowLayout(spacing: 8) {
                    cancelBtn
                    if busyOrReviewing { ProgressView().controlSize(.small) }
                    approveOnlyBtn
                    approveExecBtn
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .modalEditingGuard(busyOrReviewing)
        .onAppear { pageLimits["advisoryConcerns"] = 50 }
    }
    // MARK: - Badge Helpers
    private func workInAgentMenu(taskID: String, rawJSON: String?) -> some View {
        Menu("Work in Agent…") {
            Button("Cloak Isolated Chat (Built-in)") { Task { await store.startWork(taskID: taskID, rawJSON: rawJSON, tool: nil) } }
            if !store.allDetectedTools.isEmpty {
                Divider()
                ForEach(store.allDetectedTools) { tool in
                    Button(tool.name) { Task { await store.startWork(taskID: taskID, rawJSON: rawJSON, tool: tool) } }
                }
            }
            Divider()
            Button("Manage Connected Apps…") { AppDelegate.current?.showSettings(on: .connectedApps) }
        }.controlSize(.small).fixedSize()
    }
    private func leakBadge(_ scan: TMLeakScan, sep: Bool = false) -> some View {
        if scan.secretCount > 0 { return CalmStatusLabel("Blocked: \(TaskmarketHelpers.formatCount(scan.secretCount)) \(scan.secretCount == 1 ? "secret" : "secrets")", .blocked, symbol: "exclamationmark.shield.fill", sep: sep) }
        if scan.isBinaryUnscanned { return CalmStatusLabel("Binary (Unscanned)", .attention, symbol: "doc.questionmark", sep: sep) }
        if scan.piiCount > 0 { return CalmStatusLabel("PII Warning (\(TaskmarketHelpers.formatCount(scan.piiCount)))", .attention, symbol: "eye.trianglebadge.exclamationmark", sep: sep) }
        return CalmStatusLabel("Leak Scan Clean", .ready, symbol: "checkmark.shield.fill", sep: sep)
    }
    private func phaseTone(_ p: String) -> Tone {
        switch p { case "completed": .ready; case "reconciling", "dispatched", "paymentSigned", "challengeRequested": .attention; case "failed": .blocked; case "cancelled": .off; default: .working }
    }
    private func trackTone(_ t: String) -> Tone {
        switch t { case "confirmed": .ready; case "pending", "uncertain": .attention; case "failed": .blocked; default: .off }
    }
}
