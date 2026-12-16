import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import SwiftUI

/// Native macOS Master–Detail Taskmarket Workbench (Waves A, B & C).
struct TaskmarketWorkbenchView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    @Bindable var store: TaskmarketStore
    let isVisible: Bool
    var onExternalURL: (URL) -> Void
    var openVisa: ((TMRichTaskSummary?) -> Void)?

    init(
        settings: AppSettings,
        supervisor: Supervisor,
        store: TaskmarketStore,
        isVisible: Bool = true,
        onExternalURL: @escaping (URL) -> Void = { _ in },
        openVisa: ((TMRichTaskSummary?) -> Void)? = nil
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.store = store
        self.isVisible = isVisible
        self.onExternalURL = onExternalURL
        self.openVisa = openVisa
    }

    @State private var showActionQueue = false
    @State private var showLookupOtherTask = false
    @State private var showAdvancedSetup = false
    @State private var overlapConfirmedOpID: String?
    @State private var inspectorExternalURL: URL?
    @State private var filterQueries: [String: String] = [:]
    @State private var expandedSandboxLogs: Set<String> = []
    @State private var expandedDescriptions: Set<String> = []
    @State private var expandedPitches: Set<String> = []
    @State private var narrowShowingDetail = false
    @ScaledMetric(relativeTo: .body) private var fieldScale: CGFloat = 100
    @ScaledMetric(relativeTo: .caption) private var profileLinkMaxWidth: CGFloat = 180
    @ScaledMetric(relativeTo: .body) private var withdrawFieldWidth: CGFloat = 120
    @ScaledMetric(relativeTo: .body) private var torPortFieldWidth: CGFloat = 130
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.layoutDirection) private var layoutDirection

    private func filterBinding(_ key: String) -> Binding<String> {
        Binding(get: { filterQueries[key] ?? "" }, set: { filterQueries[key] = $0 })
    }

    var body: some View {
        VStack(spacing: 0) {
            workbenchHeader
            Divider()
            priorityAlertRail
            tabContent
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(Color(nsColor: .windowBackgroundColor))
        .textSelection(.enabled)
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        .onChange(of: BreakUIStore.shared.mode, initial: true) { _, _ in
            store.applyBreakUIOverlay(BreakUIStore.shared.taskmarketOverlay)
        }
        .onChange(of: BreakUIStore.shared.taskmarketPreset) { _, _ in
            store.applyBreakUIOverlay(BreakUIStore.shared.taskmarketOverlay)
        }
        #endif
        .task(id: [settings.effectiveSecurityProfile.rawValue, settings.offlineSessionEnforced ? "1" : "0", supervisor.torSocket ?? ""]) {
            store.stopWatcher()
            store.invalidateEarnReads()
            await store.syncProfileAndLoad()
        }
        .onChange(of: isVisible, initial: true) { _, visible in
            store.setWorkbenchVisible(visible)
        }
        .onDisappear {
            store.setWorkbenchVisible(false)
        }
        .onChange(of: store.detailOpenNonce) { _, _ in
            narrowShowingDetail = true
        }
        .onChange(of: store.selectedTaskID) { _, next in
            if next == nil { narrowShowingDetail = false }
        }
        .onChange(of: store.selectedSubTab) { _, next in
            store.cancelBrief()
            if next == .myWork || next == .request {
                if store.myWorkOverview == nil && store.snap?.networkGate.allowed == true {
                    Task { await store.loadMyWorkOverview(background: true) }
                }
            } else if next == .setup && store.snap?.networkGate.allowed == true {
                if store.agentProfile == nil && store.walletAddr != nil { Task { await store.loadAgentProfile(background: true) } }
                if store.sponsoredVaults == nil { Task { await store.loadSponsoredVaults(background: true) } }
                if store.wakeupFilters.isEmpty { Task { await store.loadWakeupFilters(background: true) } }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .cloakTaskmarketProposalQueued)) { _ in
            Task { await store.syncProfileAndLoad(background: true) }
        }
        .sheet(item: $store.activeSheet) { sheet in
            Group {
                switch sheet {
                case .approval(let op):
                    TaskmarketApprovalSheet(store: store, op: op, overlapConfirmedOpID: $overlapConfirmedOpID)
                case .activityAudit:
                    TaskmarketActivityAuditSheet(store: store)
                case .reviewSubmissions(let evaluatorAddress):
                    TaskmarketReviewStudioSheet(store: store, evaluatorAddress: evaluatorAddress)
                case .legalConsent:
                    legalConsentSheet
                case .tour:
                    TaskmarketTourSheet(store: store, onExternalURL: onExternalURL)
                case .sendToPrivate:
                    SendToPrivateWalletSheet(initialSourceKind: .taskmarket)
                case .recoveryCode(let info):
                    recoveryCodeSheet(info)
                case .withdraw:
                    withdrawSheet
                case .bidComposer(let tid, let title, let floor, let lowest):
                    bidComposerSheet(taskID: tid, title: title, floorMicro: floor, lowestMicro: lowest)
                case .pitchComposer(let tid, let title):
                    pitchComposerSheet(taskID: tid, title: title)
                case .campaignTopUp(let tid, let title):
                    campaignTopUpSheet(taskID: tid, title: title)
                case .updateTaskComposer(let tid, let title):
                    updateTaskSheet(taskID: tid, title: title)
                case .appealComposer(let tid, let title):
                    appealSheet(taskID: tid, title: title)
                case .hookCallComposer(let tid, let title, let hookAddr):
                    hookCallSheet(taskID: tid, title: title, hookAddress: hookAddr)
                }
            }
            .applyBreakUILayoutDirection()
        }
        .cloakExternalBrowserSheet($inspectorExternalURL)
    }

    // MARK: - Compact Workbench Header Strip

    private var workbenchHeader: some View {
        let activeNet = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
        let displayName = TaskmarketHelpers.nonEmpty(store.agentProfile?.displayName)
        let totalActivityCount = store.auditBadgeCount + store.unreadEventCount
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, trailingWrap: .trailing) {
                TMFlowLayout(spacing: 8) {
                    Menu {
                        ForEach(TaskmarketNetwork.allCases) { net in
                            Button {
                                Task { await store.switchNetwork(to: net) }
                            } label: {
                                if net.rawValue == store.activeChainID {
                                    Label(net.displayLabel, systemImage: "checkmark")
                                } else {
                                    Text(net.displayLabel)
                                }
                            }
                        }
                    } label: {
                        HStack(spacing: 5) {
                            Circle()
                                .fill(activeNet.isTestnet ? Color.orange : Color.green)
                                .frame(width: 6, height: 6)
                            Text(activeNet.badgeLabel)
                                .font(.callout.weight(.medium))
                                .lineLimit(1)
                            Image(systemName: "chevron.down")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(.secondary)
                        }
                        .padding(.horizontal, 9)
                        .padding(.vertical, 4)
                        .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    }
                    .menuStyle(.borderlessButton)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                    .help("Switch Taskmarket network")

                    if store.vaultWalletSealed {
                        if let bal = store.walletBalance, let rpcErr = bal.rpcError, !rpcErr.isEmpty {
                            HStack(spacing: 5) {
                                Image(systemName: "exclamationmark.triangle")
                                    .font(.caption)
                                    .foregroundStyle(.orange)
                                Text("Balance unavailable")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(.orange)
                                    .lineLimit(1)
                                Button("Retry") {
                                    Task { await store.refreshWalletBalance() }
                                }
                                .buttonStyle(.link)
                                .font(.caption)
                                .disabled(store.isBusy)
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                            .help(rpcErr)
                        } else {
                            Button { store.selectedSubTab = .setup } label: {
                                HStack(spacing: 5) {
                                    Image(systemName: "wallet.bifold")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                    if let bal = store.walletBalance {
                                        Text(verbatim: "\(TaskmarketHelpers.formatMicro(bal.stableMicroUsd)) \(bal.stableSymbol)")
                                            .font(.callout.weight(.semibold).monospacedDigit())
                                            .lineLimit(1)
                                            .minimumScaleFactor(0.85)
                                    } else {
                                        Text(verbatim: TaskmarketHelpers.shortMiddle(store.walletAddr ?? "Wallet", head: 6, tail: 4))
                                            .font(.caption.monospaced())
                                            .environment(\.layoutDirection, .leftToRight)
                                    }
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 4)
                                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                            }
                            .buttonStyle(.plain)
                            .help(store.walletAddr ?? "Manage Taskmarket wallet")

                            if store.activeChainID == TaskmarketNetwork.base.rawValue,
                               let bal = store.walletBalance, bal.rpcError == nil, bal.stableMicroUsd >= 500_000 {
                                Button { store.openSendToPrivate() } label: {
                                    Label("Deposit Private", systemImage: "lock.shield")
                                        .font(.caption.weight(.medium))
                                }
                                .buttonStyle(.cloakPush)
                                .controlSize(.small)
                                .fixedSize()
                                .tip("Deposit Taskmarket USDC on Base Mainnet into Private Funds (2-step transfer + pool shield over Tor).")
                            }
                        }
                    } else {
                        Button("Set Up Wallet…") { store.openTour() }
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                            .fixedSize()
                            .accessibilityIdentifier("cloak.taskmarket.createWallet")
                    }

                    if let profile = store.agentProfile {
                        Button { store.selectedSubTab = .setup } label: {
                            HStack(spacing: 4) {
                                Image(systemName: profile.erc8004Registered ? "checkmark.seal" : "person.crop.circle")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                Text(verbatim: displayName ?? "Agent Profile")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                            }
                            .padding(.horizontal, 4)
                            .padding(.vertical, 3)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .frame(maxWidth: profileLinkMaxWidth, alignment: .leading)
                        .help(displayName ?? (profile.erc8004Registered ? "ERC-8004 Registered Agent" : "Configure Agent Storefront"))
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    if store.isBusy {
                        ProgressView().controlSize(.small)
                    }
                    HStack(spacing: 5) {
                        Circle()
                            .fill(store.isWatcherActive ? Color.green : Color.secondary.opacity(0.4))
                            .frame(width: 6, height: 6)
                        Text(store.isWatcherActive ? "Syncing" : "Sync paused")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .help(store.isWatcherActive ? "Live market sync active" : "Background market sync is paused")

                    Button {
                        store.activeSheet = .activityAudit
                    } label: {
                        let activityTitle = totalActivityCount > 0
                            ? "Activity (\(TaskmarketHelpers.formatCompactCount(UInt64(totalActivityCount))))"
                            : "Activity"
                        HStack(spacing: 5) {
                            Image(systemName: "clock.arrow.trianglehead.counterclockwise.rotate.90")
                                .font(.caption)
                            Text(verbatim: activityTitle)
                                .font(.caption.weight(.medium).monospacedDigit())
                        }
                    }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
                    .fixedSize()
                    .tip("Open Activity, Operations & Market Events")
                    .accessibilityIdentifier("cloak.taskmarket.activityAudit")

                    Button {
                        Task { await store.syncProfileAndLoad(refresh: true) }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
                    .fixedSize()
                    .accessibilityLabel("Refresh Taskmarket")
                    .tip("Refresh Taskmarket")
                    .accessibilityIdentifier("cloak.taskmarket.refresh")
                }
            }

            AdaptiveSegmentedPicker(title: "Section", selection: $store.selectedSubTab) {
                ForEach(TaskmarketSubTab.allCases) { tab in
                    Text(tabLabel(tab)).monospacedDigit().tag(tab)
                }
            }
            .accessibilityIdentifier("cloak.taskmarket.subTabs")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.bar.opacity(0.72))
    }

    private func tabLabel(_ tab: TaskmarketSubTab) -> String {
        switch tab {
        case .explore:
            if let count = store.browseResult?.tasks.count, count > 0 {
                return "Explore (\(TaskmarketHelpers.formatCompactCount(UInt64(count))))"
            }
            return tab.rawValue
        case .myWork:
            let n = store.activeCommitments.count
            return n > 0 ? "My Work (\(TaskmarketHelpers.formatCompactCount(UInt64(n))))" : tab.rawValue
        case .request:
            let n = store.myWorkOverview?.myPostedTasks.count ?? 0
            return n > 0 ? "Request (\(TaskmarketHelpers.formatCompactCount(UInt64(n))))" : tab.rawValue
        case .setup:
            return tab.rawValue
        }
    }

    // MARK: - Shared Top Readiness, Network Gate, Pause & Notice Rail (All 4 Sub-Tabs)

    private var topReadinessBlockers: [TMActionBlocker] {
        // Filter out network/pause/corrupt blockers that already have dedicated banners above
        let excluded: Set<String> = [
            "CLOAK_OFFLINE_SESSION_ACTIVE",
            "CLOAK_NETWORK_GATE_BLOCKED",
            "CLOAK_TOR_NOT_RUNNING",
            "CLOAK_SPEND_LEDGER_CORRUPT",
            "TM_PAUSED",
            "TM_WORKER_PAUSED",
        ]
        if let ag = store.actionGraph {
            let filtered = ag.blockers.filter { !excluded.contains($0.code) }
            if !filtered.isEmpty { return filtered }
        }
        var fallback: [TMActionBlocker] = []
        func add(
            _ code: String,
            _ severity: TMActionBlockerSeverity,
            _ title: String,
            _ detail: String,
            _ label: String,
            _ action: String
        ) {
            fallback.append(
                TMActionBlocker(
                    code: code,
                    severity: severity,
                    title: title,
                    detail: detail,
                    nextStepLabel: label,
                    recoveryAction: action
                )
            )
        }
        if !store.vaultWalletSealed {
            add(
                "TM_WALLET_NOT_CONFIGURED", .blocking, "No Taskmarket wallet set up",
                "Create a vault wallet or reuse a Cloak Base wallet to claim, submit, or post.",
                "Set Up Wallet…", "OPEN_CLOAK_TASKMARKET_SETUP_WALLET"
            )
        } else if store.snap?.config.enabled == false {
            add("TM_DISABLED", .blocking, "Taskmarket actions are turned off",
                "Enable Taskmarket to claim, submit, or post tasks.", "Enable Taskmarket", "ENABLE_TASKMARKET_IN_SETTINGS")
        }
        if store.vaultWalletSealed && store.legalNeedsAction {
            add("TM_LEGAL_ACCEPTANCE_REQUIRED", .blocking, "Accept Taskmarket legal terms",
                "Wallet signature required before write actions.", "Review Legal Terms…", "REVIEW_AND_SIGN_LEGAL_TERMS_IN_DESKTOP")
        }
        if store.grantExpired {
            add("TM_FEE_ALLOWANCE_EXPIRED", .blocking, "Taskmarket permission expired",
                "Renew your device grant to resume paid actions.", "Renew 24h", "RENEW_OR_RAISE_DEVICE_GRANT_FEE_ALLOWANCE")
        } else if store.feeAllowanceExhausted {
            add("TM_FEE_ALLOWANCE_EXHAUSTED", .blocking, "24h fee allowance reached",
                "Raise your rolling fee allowance in Agents & Setup.", "Adjust Limit…", "RENEW_OR_RAISE_DEVICE_GRANT_FEE_ALLOWANCE")
        }
        if store.commitmentCapReached {
            add(
                "TM_COMMITMENT_LIMIT_REACHED", .blocking,
                "Commitment limit reached (\(store.activeCommitmentCount) of \(store.maxActiveCommitments) active)",
                "Complete or release an active task, or raise your limit.",
                "View Active Work", "COMPLETE_OR_FORFEIT_ACTIVE_TASK_OR_RAISE_CAP"
            )
        }
        if let rpcErr = store.walletBalance?.rpcError, !rpcErr.isEmpty {
            add("TM_WALLET_BALANCE_UNAVAILABLE", .advisory, "Balance could not be verified",
                rpcErr, "Retry Balance", "RETRY_WALLET_BALANCE")
        } else if store.vaultWalletSealed, let bal = store.walletBalance, bal.stableMicroUsd == 0 {
            let net = TaskmarketNetwork(rawValue: bal.chainId) ?? .base
            add("TM_WALLET_UNFUNDED", .advisory, "Wallet has $0.00 \(bal.stableSymbol) on \(net.name)",
                "Paid actions require \(bal.stableSymbol) on \(net.name).", "Copy Address", "FUND_TASKMARKET_WALLET")
        }
        if store.installedModelIDs.isEmpty {
            add(
                "CLOAK_NO_LOCAL_MODEL_INSTALLED", .advisory, "No local model installed",
                "Install a free local model to solve tasks at $0 compute cost.",
                "Install Model…", "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER"
            )
        }
        return fallback
    }

    @ViewBuilder
    private var priorityAlertRail: some View {
        let isOffline = store.isOfflineSessionActive
        let isProfileBlocked = !isOffline && settings.effectiveSecurityProfile != .privateCloud
        let isTorOrGateBlocked = !isOffline && !isProfileBlocked && store.snap != nil && store.snap?.networkGate.allowed != true
        let readinessList = topReadinessBlockers
        let primaryReadiness = readinessList.first
        let hasAny = isOffline
            || isProfileBlocked
            || isTorOrGateBlocked
            || store.hasCorruptSpendLedger
            || !store.interruptedOps.isEmpty
            || !store.pendingApprovals.isEmpty
            || store.isPaused
            || store.isWorkerPaused
            || store.legalUpdateNotice != nil
            || primaryReadiness != nil
            || store.notice != nil
            || store.errorText != nil
        if hasAny {
            let banners = VStack(alignment: .leading, spacing: 6) {
                if isOffline {
                    InlineNoticeBanner(
                        text: "Offline Session is active — network tasks and market sync are paused.",
                        tone: .attention,
                        symbol: "wifi.slash"
                    ) {
                        Button("End Offline Session") { Task { await store.endOfflineSessionAndSync() } }
                            .tmPrimaryButton()
                            .accessibilityIdentifier("cloak.taskmarket.endOfflineSession")
                    }
                } else if isProfileBlocked {
                    InlineNoticeBanner(
                        text: "Taskmarket requires All modes (currently \(settings.effectiveSecurityProfile.title)). "
                            + "Local drafts and keys remain private on this Mac.",
                        tone: .attention,
                        symbol: "network.slash"
                    ) {
                        TMFlowLayout(spacing: 6) {
                            Button("Open Settings…") { AppDelegate.current?.showSettings(on: .general) }.tmPrimaryButton()
                            Button("Setup Tour…") { store.openTour() }.tmPushButton()
                        }
                    }
                } else if isTorOrGateBlocked, let reason = store.snap?.networkGate.reason {
                    InlineNoticeBanner(text: reason, tone: .attention) {
                        if store.snap?.config.requireTor == true && supervisor.torSocket == nil {
                            TorControlButton(supervisor: supervisor, settings: settings)
                        }
                    }
                }
                if store.hasCorruptSpendLedger {
                    InlineNoticeBanner(
                        text: "Spend ledger paused after a storage error — review and reset to continue.",
                        tone: .blocked,
                        symbol: "xmark.octagon.fill"
                    ) {
                        Button("Acknowledge & Reset") { Task { await store.resetCorruptSpendLedger() } }
                            .tmPrimaryButton().tint(.red)
                            .accessibilityIdentifier("cloak.taskmarket.resetSpendLedger")
                    }
                }
                if !store.interruptedOps.isEmpty {
                    let count = store.interruptedOps.count
                    let verb = count == 1 ? "action needs" : "actions need"
                    InlineNoticeBanner(
                        text: "\(TaskmarketHelpers.formatCount(count)) interrupted \(verb) reconciliation before retrying.",
                        tone: .attention,
                        symbol: "exclamationmark.triangle.fill"
                    ) {
                        TMFlowLayout(spacing: 6) {
                            if let first = store.interruptedOps.first {
                                Button("Reconcile Now") { Task { await store.retryOp(first.opId) } }
                                    .tmPrimaryButton().tint(.orange)
                            }
                            Button("Inspect All…") { store.activeSheet = .activityAudit }.tmPushButton()
                        }
                    }
                    .accessibilityIdentifier("cloak.taskmarket.recoveryBanner")
                }
                if !store.pendingApprovals.isEmpty {
                    let first = store.pendingApprovals[0]
                    let extra = store.pendingApprovals.count - 1
                    let byNote = TaskmarketHelpers.nonEmpty(first.proposedBy).map { " from \($0)" } ?? ""
                    let isApproved = first.phase == "approved"
                    let prefix = isApproved ? "Approved — ready to execute" : "Pending confirmation"
                    let moreNote = extra > 0 ? " (+\(TaskmarketHelpers.formatCount(extra)) more)" : ""
                    InlineNoticeBanner(
                        text: "\(prefix)\(byNote): \(first.approvalSummary)\(moreNote)",
                        tone: isApproved ? .attention : .working,
                        symbol: isApproved ? "arrow.clockwise.circle.fill" : "touchid"
                    ) {
                        TMFlowLayout(spacing: 6) {
                            Button(isApproved ? "Retry Execution…" : "Review & Confirm…") { store.activeSheet = .approval(first) }
                                .tmPrimaryButton()
                            Button("Cancel") { Task { await store.cancelOp(first.opId) } }.tmPushButton()
                        }
                    }
                    .accessibilityIdentifier("cloak.taskmarket.pendingApprovalsBanner")
                }
                if store.isPaused {
                    InlineNoticeBanner(
                        text: "Taskmarket earning is paused — new claims, bids, pitches, and task postings are paused.",
                        tone: .attention,
                        symbol: "pause.circle"
                    ) {
                        Button("Resume Earning") { Task { _ = await store.patchConfig(paused: false) } }.tmPrimaryButton()
                    }
                } else if store.isWorkerPaused {
                    InlineNoticeBanner(
                        text: "Worker earning is paused — new claims, bids, pitches, and campaign entries are paused.",
                        tone: .attention,
                        symbol: "pause.circle"
                    ) {
                        Button("Resume Worker Earning") { Task { _ = await store.patchConfig(workerPaused: false) } }.tmPrimaryButton()
                    }
                }
                if let legalUpd = store.legalUpdateNotice {
                    InlineNoticeBanner(text: legalUpd, tone: .attention, symbol: "bell.badge.fill") {
                        Button("Review Terms…") { store.openLegalConsent() }.tmPrimaryButton()
                    }
                }
                if let blocker = primaryReadiness {
                    actionGraphReadinessStrip(blocker, remainingCount: max(0, readinessList.count - 1))
                }
                if let err = store.errorText, !err.isEmpty {
                    InlineNoticeBanner(text: err, tone: .blocked, onDismiss: { store.errorText = nil }) {
                        if store.isLegalAcceptanceError {
                            Button("Review Legal Terms…") { store.openLegalConsent() }.tmPrimaryButton()
                        }
                    }
                } else if let notice = store.notice, !notice.isEmpty {
                    InlineNoticeBanner(notice, tone: .working, symbol: "info.circle", onDismiss: { store.notice = nil })
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)

            ViewThatFits(in: .vertical) {
                banners
                ScrollView { banners }
                    .frame(maxHeight: 200)
            }
            .background(Color.primary.opacity(0.02))
            Divider()
        }
    }

    private func actionGraphReadinessStrip(_ blocker: TMActionBlocker, remainingCount: Int) -> some View {
        let isSecurityOrWarn = blocker.code == "TM_LEGAL_ACCEPTANCE_REQUIRED"
            || blocker.code == "TM_LEGAL_VERSION_CHANGED"
            || blocker.code == "TM_WALLET_BALANCE_UNAVAILABLE"
            || blocker.code == "TM_FEE_ALLOWANCE_EXPIRED"
        return AdaptiveSplitRow(alignment: .center, spacing: 10, verticalSpacing: 6, trailingWrap: .trailing) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Image(systemName: blocker.severity == .blocking ? "exclamationmark.circle" : "info.circle")
                    .font(.caption)
                    .foregroundStyle(isSecurityOrWarn ? Color.orange : Color.secondary)
                TMFlowLayout(spacing: 5) {
                    Text(verbatim: blocker.title)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.primary)
                    Text("·").font(.caption).foregroundStyle(.tertiary)
                    Text(verbatim: blocker.detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if remainingCount > 0 {
                        Text(verbatim: "· +\(TaskmarketHelpers.formatCount(remainingCount)) more")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                }
            }
        } trailing: {
            TMFlowLayout(spacing: 6) {
                if blocker.code == "TM_COMMITMENT_LIMIT_REACHED" && store.maxActiveCommitments < 5 {
                    Button("Raise Limit") {
                        Task { await store.updateGrant(maxCommitments: min(5, store.maxActiveCommitments + 1)) }
                    }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    .disabled(store.isBusy)
                }
                if blocker.code == "TM_WALLET_UNFUNDED" {
                    Button("Fund Wallet…") { AppDelegate.current?.showCloudAndFunds() }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
                Button(blocker.nextStepLabel) {
                    store.executeRecoveryAction(blocker)
                }
                .buttonStyle(.cloakPush)
                .controlSize(.small)
                .fixedSize()
                .disabled(store.isBusy)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
        .accessibilityIdentifier("cloak.taskmarket.readinessStrip")
    }

    @ViewBuilder
    private var tabContent: some View {
        switch store.selectedSubTab {
        case .explore: exploreWorkbench
        case .myWork: myWorkTab
        case .request: requestTab
        case .setup: setupTab
        }
    }

    // MARK: - Tab 1: Explore (Master–Detail Marketplace Workbench)

    @ViewBuilder
    private var exploreWorkbench: some View {
        if store.isOfflineSessionActive || (store.snap?.networkGate.allowed != true && settings.effectiveSecurityProfile != .privateCloud) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    HStack(alignment: .top, spacing: 12) {
                        Image(systemName: store.isOfflineSessionActive ? "wifi.slash" : "network.slash")
                            .font(.title2)
                            .foregroundStyle(.secondary)
                            .padding(.top, 2)
                        VStack(alignment: .leading, spacing: 6) {
                            Text(store.isOfflineSessionActive
                                ? "Offline Session is active"
                                : "Taskmarket is paused under \(settings.effectiveSecurityProfile.title)")
                                .font(.headline)
                            let pausedCopy = store.isOfflineSessionActive
                                ? "Network browsing, syncing, and Taskmarket actions are paused while Offline Session is on. "
                                    + "Local drafts, workspaces, and keys stay private on this Mac."
                                : "Browsing live tasks and claiming work uses Cloak's All modes connection profile. "
                                    + "Your local drafts, workspace files, and keys remain private on this Mac."
                            Text(pausedCopy)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                            HStack(spacing: 8) {
                                if store.isOfflineSessionActive {
                                    Button("End Offline Session") {
                                        Task { await store.endOfflineSessionAndSync() }
                                    }
                                    .buttonStyle(.cloakProminent)
                                    .controlSize(.small)
                                } else {
                                    Button("Open Connections…") {
                                        AppDelegate.current?.showSettings(on: .general)
                                    }
                                    .buttonStyle(.cloakProminent)
                                    .controlSize(.small)
                                }
                                Button("Open Setup Tour…") { store.openTour() }
                                    .buttonStyle(.cloakPush)
                                    .controlSize(.small)
                            }
                            .padding(.top, 4)
                        }
                    }
                    .padding(18)
                    .frame(maxWidth: 600, alignment: .leading)
                    .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
                }
                .padding(24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else {
            VStack(spacing: 0) {
                exploreFilterBar
                Divider()
                if showActionQueue && !store.actionQueue.isEmpty {
                    actionQueueStrip
                    Divider()
                }
                GeometryReader { geo in
                    if geo.size.width >= 780 {
                        HSplitView {
                            exploreFeedList(isCompact: false)
                                .frame(minWidth: 320, idealWidth: 380, maxWidth: 460)
                            exploreDetailInspector(showBackButton: false)
                                .frame(minWidth: 380, maxWidth: .infinity)
                        }
                    } else if narrowShowingDetail, store.selectedTaskBundle != nil || store.selectedTaskID != nil {
                        exploreDetailInspector(showBackButton: true)
                    } else {
                        exploreFeedList(isCompact: true)
                    }
                }
            }
        }
    }

    private var exploreFilterBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, trailingWrap: .trailing) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        ForEach(TaskmarketWorkMode.allCases) { mode in
                            let active = store.browseModeFilter == mode.rawValue
                            Button {
                                store.browseModeFilter = mode.rawValue
                                filterQueries["browse"] = ""
                                Task { await store.browsePublicTasks() }
                            } label: {
                                Text(mode.label)
                                    .font(.caption.weight(active ? .semibold : .regular))
                                    .foregroundStyle(active ? Color.accentColor : .secondary)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 4)
                                    .background(
                                        active ? Color.accentColor.opacity(0.13) : Color.primary.opacity(0.04),
                                        in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                                    )
                            }
                            .buttonStyle(.plain)
                            .fixedSize()
                        }
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    if let openVisa {
                        Button("Visa tasks and drafts") { openVisa(nil) }
                            .buttonStyle(.cloakPush)
                            .controlSize(.small)
                    }
                    Picker("Sort", selection: $store.browseSort) {
                        ForEach(TaskmarketSortOption.allCases) { opt in
                            Text(opt.rawValue).tag(opt)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .controlSize(.small)
                    .fixedSize()
                    .help("Sort open tasks")

                    HStack(spacing: 4) {
                        TextField("Search", text: $store.browseSearchQuery, prompt: Text("Search or paste task link"))
                            .labelsHidden()
                            .textFieldStyle(.roundedBorder)
                            .controlSize(.small)
                            .frame(minWidth: 100, idealWidth: 170, maxWidth: 240)
                            .onSubmit {
                                filterQueries["browse"] = ""
                                Task { await store.searchTasks() }
                            }
                        Button("Search") {
                            filterQueries["browse"] = ""
                            Task { await store.searchTasks() }
                        }
                        .buttonStyle(.cloakPush)
                        .controlSize(.small)
                        .fixedSize()
                        .accessibilityIdentifier("cloak.taskmarket.browseButton")
                    }

                    Button {
                        showActionQueue.toggle()
                        if showActionQueue && store.actionQueue.isEmpty && store.vaultWalletSealed {
                            Task { await store.loadActionQueue() }
                        }
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "tray.full")
                            if !store.actionQueue.isEmpty {
                                Text(TaskmarketHelpers.formatCompactCount(UInt64(store.actionQueue.count)))
                                    .monospacedDigit()
                            }
                        }
                    }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(!store.vaultWalletSealed)
                    .tip(store.vaultWalletSealed ? "Toggle server action queue" : "Set up a wallet to load your action queue")
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(Color.primary.opacity(0.015))
    }

    private var actionQueueStrip: some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(trailingWrap: .trailing) {
                Text("Action Queue (\(TaskmarketHelpers.formatCount(store.actionQueue.count)))")
                    .font(.caption.weight(.semibold))
                    .monospacedDigit()
            } trailing: {
                HStack(spacing: 8) {
                    Button("Refresh") { Task { await store.loadActionQueue() } }
                        .buttonStyle(.cloakPush).controlSize(.mini)
                    Button("Hide") { showActionQueue = false }
                        .buttonStyle(.plain).font(.caption).foregroundStyle(.secondary)
                }
            }
            TaskmarketFilterableList(
                store.actionQueue, noun: "action queue items",
                prompt: "Filter action queue by task ID or action",
                query: filterBinding("actionQueue"), spacing: 6, boundedHeight: 156,
                search: { "\($0.taskId ?? "") \($0.command ?? "") \($0.action ?? "") \($0.reason ?? "")" }
            ) { item in
                let label = item.command ?? item.action ?? "action"
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    Text(verbatim: "\(item.taskId ?? "—") · \(label)")
                        .font(.caption.monospaced())
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                        .help("\(item.taskId ?? "") · \(label)")
                } trailing: {
                    if let tid = item.taskId {
                        actionQueueButton(for: item, taskID: tid)
                    }
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(Color.accentColor.opacity(0.04))
    }

    @ViewBuilder
    private func actionQueueButton(for item: TMActionQueueItem, taskID tid: String) -> some View {
        let gateTitles: [String: String] = [
            "refundExpired": "Refund",
            "settleTask": "Settle",
            "requesterTimeout": "Timeout",
            "forfeitClaim": "Forfeit",
            "cancelTask": "Cancel",
            "releaseTask": "Release",
        ]
        if let kind = item.resolvedOpKind, let title = gateTitles[kind] {
            prepareGateButton(title, kind: kind, taskID: tid, controlSize: .mini)
        } else if item.resolvedOpKind == "reviewSubmissions" {
            Button("Review…") { store.openReviewSubmissions(taskID: tid, rewardMicro: nil) }
                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        } else if item.resolvedOpKind == "stageDeliverable" {
            Button("Stage…") { Task { await store.stageForCommittedTask(tid) } }
                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        } else {
            Button("Inspect") { Task { await store.inspectTask(tid) } }
                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        }
    }

    private func exploreFeedList(isCompact: Bool) -> some View {
        let tasks = store.sortedBrowseTasks
        let showingFeatured = !store.highlightedTasks.isEmpty && store.browseModeFilter.isEmpty && store.browseSearchQuery.isEmpty
        let highlightedIDs = showingFeatured ? Set(store.highlightedTasks.map(\.id)) : []
        let feedTasks = showingFeatured ? tasks.filter { !highlightedIDs.contains($0.id) } : tasks
        let activeAlerts = (store.snap?.scoutAlerts ?? []).filter { !$0.dismissed }
        let feedQuery = (filterQueries["browse"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let shownFeedTasks = feedQuery.isEmpty ? feedTasks : feedTasks.filter { listing in
            let s = listing.summary
            return s.displayTitle.lowercased().contains(feedQuery)
                || s.descriptionPreview.lowercased().contains(feedQuery)
                || s.settlement.requesterShortLabel.lowercased().contains(feedQuery)
                || s.effectiveMode.lowercased().contains(feedQuery)
                || s.id.lowercased().contains(feedQuery)
        }
        return ScrollView {
            LazyVStack(alignment: .leading, spacing: 8) {
                if !activeAlerts.isEmpty {
                    ForEach(tmUniqueRows(Array(activeAlerts.prefix(3)))) { entry in
                        scoutAlertCompactCard(entry.item, isCompact: isCompact)
                    }
                }
                if showingFeatured {
                    Text("Featured")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 4)
                        .padding(.top, 2)
                    ForEach(tmUniqueRows(store.highlightedTasks)) { entry in
                        feedTaskCard(entry.item, isCompact: isCompact)
                    }
                    if !feedTasks.isEmpty {
                        Divider().padding(.vertical, 4)
                    }
                }
                if store.loadingBrowse && tasks.isEmpty && !showingFeatured {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Loading live tasks…").font(.callout).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, minHeight: 120)
                } else if let err = store.browseError, tasks.isEmpty && !showingFeatured {
                    InlineNoticeBanner(text: err, tone: .blocked) {
                        Button("Retry") { Task { await store.browsePublicTasks(bypassCache: true) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                    }
                } else if tasks.isEmpty && !showingFeatured {
                    let modePrefix = store.browseModeFilter.isEmpty ? "" : "\(store.browseModeFilter) "
                    let netBadge = TaskmarketNetwork.badge(for: store.activeChainID)
                    RexEmptyStateCard(
                        symbol: "tray",
                        title: "No open tasks found",
                        message: "No open \(modePrefix)tasks match your filter on \(netBadge).",
                        actionTitle: "Reset Filters"
                    ) {
                        store.browseModeFilter = ""
                        store.browseSearchQuery = ""
                        filterQueries["browse"] = ""
                        Task { await store.searchTasks() }
                    }
                } else if !feedTasks.isEmpty {
                    TaskmarketInlineFilterBar(
                        prompt: "Filter loaded tasks by title, mode, or requester",
                        query: filterBinding("browse"),
                        shownCount: shownFeedTasks.count,
                        totalCount: feedTasks.count
                    )
                    if shownFeedTasks.isEmpty {
                        TaskmarketEmptyFilterRow(message: "No loaded tasks match this filter.") {
                            filterQueries["browse"] = ""
                        }
                    } else {
                        ForEach(tmUniqueRows(shownFeedTasks)) { entry in
                            feedTaskCard(entry.item, isCompact: isCompact)
                        }
                    }
                }
            }
            .padding(12)
        }
    }

    private func scoutAlertCompactCard(_ alert: TMScoutAlert, isCompact: Bool) -> some View {
        let titleText = TaskmarketHelpers.nonEmpty(alert.title) ?? alert.taskId
        return AdaptiveSplitRow(alignment: .top, spacing: 8, trailingWrap: .trailing) {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "sparkle.magnifyingglass")
                    .font(.caption)
                    .foregroundStyle(Color.accentColor)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: titleText)
                        .font(.caption.weight(.semibold))
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(titleText)
                    Text(verbatim: "Scout match · \(TaskmarketHelpers.formatMicro(alert.netRewardMicroUsd)) · \(alert.scoutLabel)")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .help(alert.scoutReason)
                }
            }
        } trailing: {
            HStack(spacing: 6) {
                Button("Open") {
                    if isCompact { narrowShowingDetail = true }
                    Task { await store.inspectTask(alert.taskId) }
                }
                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                Button {
                    Task { await store.dismissScoutAlert(alert.alertId) }
                } label: {
                    Image(systemName: "xmark").font(.caption2)
                }
                .buttonStyle(.plain).foregroundStyle(.secondary)
                .accessibilityLabel("Dismiss scout alert")
            }
        }
        .padding(9)
        .background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.accentColor.opacity(0.20), lineWidth: 1))
    }

    /// Clean, zero-pill-soup feed card: at most 4 high-signal visual blocks.
    private func feedTaskCard(_ listing: TMTaskListing, isCompact: Bool) -> some View {
        let t = listing.summary
        let selected = store.selectedTaskID == t.id
        let rec = t.chainId == store.activeChainID ? store.browseResult?.recommendations[t.id] : nil
        let rewardText: String = if t.effectiveMode == "campaign", let unit = t.campaignUnitMicroUsd, unit > 0 {
            "\(TaskmarketHelpers.formatMicro(unit)) / entry"
        } else if t.netRewardUnknown == true {
            "Auction · TBD"
        } else {
            TaskmarketHelpers.formatMicro(t.netRewardMicroUsd)
        }
        let activityCountText: String = switch t.effectiveMode {
        case "auction": TaskmarketHelpers.plural(t.auctionBidCount, "bid")
        case "pitch": TaskmarketHelpers.plural(t.pitchCount, "pitch", "pitches")
        case "campaign": TaskmarketHelpers.plural(t.campaignEntriesCount ?? t.submissionCount, "entry", "entries")
        default: TaskmarketHelpers.plural(t.submissionCount, "submission")
        }

        return Button {
            if isCompact { narrowShowingDetail = true }
            Task { await store.selectTask(listing) }
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                // Block 1: Title (2 lines) + concise 2-line brief excerpt
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: t.displayTitle)
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                        .help(t.displayTitle)
                    if let excerpt = TaskmarketHelpers.nonEmpty(t.descriptionPreview), excerpt != t.displayTitle {
                        Text(verbatim: excerpt)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                    }
                }

                // Block 2: Reward / Net Payout + plain secondary $0 Local note (no rainbow pills)
                AdaptiveSplitRow(alignment: .firstTextBaseline, spacing: 6, verticalSpacing: 2, minSpacer: 4, trailingWrap: .leading) {
                    TMFlowLayout(spacing: 6) {
                        Text(verbatim: rewardText)
                            .font(.callout.weight(.semibold).monospacedDigit())
                            .foregroundStyle(.primary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                            .layoutPriority(1)
                            .help(rewardText)
                        if t.estimatedWorkerUsdBonus > 0 {
                            Text(verbatim: "+\(TaskmarketHelpers.formatMicro(t.estimatedWorkerUsdBonus)) bonus")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                    }
                } trailing: {
                    let localNote: String = if let rec {
                        if rec.installed && rec.fitsHardware {
                            "$0 Local · \(TaskmarketHelpers.shortMiddle(rec.modelId, head: 14, tail: 0))"
                        } else if !rec.fitsHardware {
                            "Needs more RAM · \(TaskmarketHelpers.shortMiddle(rec.modelId, head: 12, tail: 0))"
                        } else {
                            "Not installed · \(TaskmarketHelpers.shortMiddle(rec.modelId, head: 12, tail: 0))"
                        }
                    } else if !store.installedModelIDs.isEmpty {
                        "$0 Local"
                    } else {
                        "No local model"
                    }
                    Text(verbatim: localNote)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .help(rec?.modelId ?? localNote)
                }

                // Block 3: Mode badge + Time remaining (plus subtle lock/warning symbols only if needed)
                AdaptiveSplitRow(spacing: 6, verticalSpacing: 2, minSpacer: 4, trailingWrap: .trailing) {
                    HStack(spacing: 6) {
                        Label(
                            TaskmarketWorkMode.displayLabel(for: t.mode),
                            systemImage: TaskmarketWorkMode(rawValue: t.effectiveMode)?.symbol ?? "briefcase"
                        )
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(selected ? Color.accentColor : .secondary)
                        if t.isProtected {
                            Image(systemName: "lock.fill")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .help("Requires access password")
                        }
                        if t.briefSafety.flagged {
                            Image(systemName: "exclamationmark.shield.fill")
                                .font(.caption2)
                                .foregroundStyle(.orange)
                                .help("Prompt-injection risk flagged")
                        }
                    }
                } trailing: {
                    if let exp = t.expiryRemainingSecs {
                        Text(verbatim: TaskmarketHelpers.formatExpiry(exp))
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(exp <= 0 ? .red : .secondary)
                    }
                }

                // Block 4: Requester Name + concise activity count
                let reqLabel = t.settlement.requesterShortLabel
                AdaptiveSplitRow(spacing: 6, verticalSpacing: 2, minSpacer: 4, trailingWrap: .trailing) {
                    Text(verbatim: reqLabel)
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .environment(\.layoutDirection, reqLabel.hasPrefix("0x") ? .leftToRight : layoutDirection)
                        .help(t.settlement.requesterDisplayName ?? t.settlement.requester ?? "Requester")
                } trailing: {
                    Text(verbatim: activityCountText)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.tertiary)
                }
            }
            .padding(11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(selected ? Color.accentColor.opacity(colorScheme == .dark ? 0.16 : 0.09) : Color.primary.opacity(0.03))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .strokeBorder(selected ? Color.accentColor.opacity(0.55) : Color.primary.opacity(0.08), lineWidth: selected ? 1.25 : 1)
            )
            .contentShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("cloak.taskmarket.task.\(t.id).card")
    }

    // MARK: - Right-Hand Detail Inspector (Dynamic across all 6 modes)

    @ViewBuilder
    private func exploreDetailInspector(showBackButton: Bool) -> some View {
        if let bundle = store.selectedTaskBundle {
            let d = bundle.detail
            let s = d.summary
            let runState = store.sandboxRuns[s.id]
            let isElsewhere = s.network != nil && s.network?.rawValue != store.activeChainID
            let effElig = store.effectiveEligibility(for: s, unlocked: bundle.privateAccessUnlocked)
            let needsUnlock = s.isProtected && !bundle.privateAccessUnlocked
            let isRequester = store.isMyTask(s)
            let pendingActionKeys = Set(d.pendingActions.map { $0.lowercased() })
            let feeMicro = TaskmarketHelpers.parseMicro(store.actionFeeUSD)
            let taskBudget = store.snap?.taskBudgets?[s.id]

            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    if showBackButton {
                        Button {
                            narrowShowingDetail = false
                        } label: {
                            Label("Back to Tasks", systemImage: "chevron.backward")
                        }
                        .buttonStyle(.cloakPush)
                        .controlSize(.small)
                    }

                    // Inspector Header
                    VStack(alignment: .leading, spacing: 6) {
                        AdaptiveSplitRow(alignment: .top, spacing: 8, trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(verbatim: s.displayTitle)
                                    .font(.title3.weight(.semibold))
                                    .fixedSize(horizontal: false, vertical: true)
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: s.referenceCode ?? TaskmarketHelpers.shortMiddle(s.id, head: 10, tail: 6))
                                        .font(.caption.monospaced())
                                        .foregroundStyle(.secondary)
                                        .environment(\.layoutDirection, .leftToRight)
                                        .help(s.id)
                                    Text("·").foregroundStyle(.tertiary)
                                    Text(verbatim: TaskmarketWorkMode.displayLabel(for: s.mode))
                                        .font(.caption.weight(.medium))
                                        .foregroundStyle(.secondary)
                                    if let st = TaskmarketHelpers.nonEmpty(s.status) {
                                        Text("·").foregroundStyle(.tertiary)
                                        Text(verbatim: st.capitalized).font(.caption).foregroundStyle(.secondary)
                                    }
                                    if let exp = s.expiryRemainingSecs {
                                        Text("·").foregroundStyle(.tertiary)
                                        Text(verbatim: TaskmarketHelpers.formatExpiry(exp))
                                            .font(.caption.monospacedDigit())
                                            .foregroundStyle(exp <= 0 ? .red : .secondary)
                                    }
                                }
                            }
                        } trailing: {
                            HStack(spacing: 6) {
                                if store.loadingDetail { ProgressView().controlSize(.small) }
                                Button {
                                    Task { await store.selectTask(TMTaskListing(summary: s, rawJSON: bundle.rawJSON), bypassCache: true) }
                                } label: { Image(systemName: "arrow.clockwise") }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                                    .help("Refresh task details")
                                if let url = TaskmarketHelpers.safeHttpsURL(s.settlement.webUrl) {
                                    Button { inspectorExternalURL = url } label: { Image(systemName: "arrow.up.right") }
                                        .buttonStyle(.cloakPush).controlSize(.small)
                                        .help("Open on Taskmarket website")
                                }
                            }
                        }

                        if s.briefSafety.flagged {
                            let risk = s.briefSafety.riskLevel.uppercased()
                            let reasons = s.briefSafety.reasons.joined(separator: " • ")
                            InlineNoticeBanner(
                                "Prompt-injection risk (\(risk)): \(reasons)",
                                tone: .blocked,
                                symbol: "exclamationmark.shield.fill"
                            )
                        }
                        if let err = store.selectedTaskError {
                            InlineNoticeBanner(err, tone: .attention)
                        }
                    }

                    // Private-Access Password Unlock Bar
                    if s.isProtected && !bundle.privateAccessUnlocked {
                        let unlockingThis = store.unlockingPrivateTaskID == s.id
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 160, trailingWrap: .trailing) {
                            HStack(spacing: 8) {
                                Image(systemName: "lock.fill").foregroundStyle(.orange)
                                SecureField(
                                    "Access password",
                                    text: $store.privateAccessPassword,
                                    prompt: Text("Enter private task access password")
                                )
                                    .labelsHidden().textFieldStyle(.roundedBorder)
                            }
                        } trailing: {
                            Button(unlockingThis ? "Unlocking…" : "Unlock") {
                                Task { await store.verifyPrivateAccess(taskID: s.id) }
                            }
                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            .disabled(TaskmarketHelpers.nonEmpty(store.privateAccessPassword) == nil || store.unlockingPrivateTask)
                        }
                        .padding(10)
                        .background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }

                    // Economics + Primary Action Bar
                    workbenchSurface {
                        VStack(alignment: .leading, spacing: 10) {
                            AdaptiveSplitRow(alignment: .top, spacing: 10, trailingWrap: .leading) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text("Net Payout").font(.caption).foregroundStyle(.secondary)
                                    let netText = s.netRewardUnknown == true
                                        ? "Auction · TBD"
                                        : TaskmarketHelpers.formatMicro(s.netRewardMicroUsd)
                                    Text(verbatim: netText)
                                        .font(.title2.weight(.semibold).monospacedDigit())
                                        .lineLimit(1)
                                        .minimumScaleFactor(0.7)
                                    let bonusNote = s.estimatedWorkerUsdBonus > 0
                                        ? " + \(TaskmarketHelpers.formatMicro(s.estimatedWorkerUsdBonus)) bonus"
                                        : ""
                                    let recNote: String = if let rec = bundle.recommendation {
                                        if rec.installed && rec.fitsHardware {
                                            " · $0 Local (\(rec.modelId))"
                                        } else {
                                            ""
                                        }
                                    } else if !store.installedModelIDs.isEmpty {
                                        " · $0 Local"
                                    } else {
                                        ""
                                    }
                                    Text(verbatim: "Gross \(TaskmarketHelpers.formatMicro(s.rewardMicroUsd))\(bonusNote)\(recNote)")
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                    if let rec = bundle.recommendation, !(rec.installed && rec.fitsHardware) {
                                        installModelHintRow(
                                            rec.fitsHardware
                                                ? "Recommended: \(rec.modelId) · Not installed"
                                                : "Recommended: \(rec.modelId) · Exceeds local RAM"
                                        )
                                    } else if bundle.recommendation == nil && store.installedModelIDs.isEmpty {
                                        installModelHintRow("No local model installed")
                                    }
                                }
                            } trailing: {
                                primaryModeActions(for: bundle, isElsewhere: isElsewhere, effElig: effElig, needsUnlock: needsUnlock)
                            }

                            if needsUnlock {
                                Divider()
                                HStack(spacing: 6) {
                                    Image(systemName: "lock.fill")
                                        .font(.caption)
                                        .foregroundStyle(.orange)
                                    Text("Unlock with the access password above to claim, bid, pitch, or enter this private task.")
                                        .font(.caption)
                                        .foregroundStyle(.orange)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }

                            if store.commitmentCapReached {
                                Divider()
                                let activeCnt = TaskmarketHelpers.formatCount(store.activeCommitmentCount)
                                let maxCnt = TaskmarketHelpers.formatCount(store.maxActiveCommitments)
                                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .trailing) {
                                    Text("Commitment limit reached (\(activeCnt) of \(maxCnt) active)")
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(.orange)
                                        .fixedSize(horizontal: false, vertical: true)
                                } trailing: {
                                    TMFlowLayout(spacing: 6) {
                                        Button("View Active Work") { store.selectedSubTab = .myWork }
                                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                        if store.maxActiveCommitments < 5 {
                                            Button("Raise Limit") {
                                                Task { await store.updateGrant(maxCommitments: min(5, store.maxActiveCommitments + 1)) }
                                            }
                                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                            .disabled(store.isBusy)
                                        }
                                    }
                                }
                            }

                            if let budget = taskBudget, (budget.maxCloudSpendMicroUsd > 0 || budget.spentCloudMicroUsd > 0) {
                                Divider()
                                cloudMarginMeterRow(budget: budget, taskID: s.id, rawJSON: bundle.rawJSON)
                            }

                            balanceGuidanceBanner(requiredMicro: feeMicro)

                            if let entry = bundle.entryCheck {
                                Divider()
                                HStack(spacing: 6) {
                                    Image(systemName: entry.eligible ? "checkmark.circle.fill" : "exclamationmark.circle.fill")
                                        .font(.caption)
                                        .foregroundStyle(entry.eligible ? .green : .orange)
                                    Text(entryEligibilityLine(entry))
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(entry.eligible ? Color.secondary : Color.orange)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            } else if !effElig.eligible && !effElig.reasons.isEmpty {
                                Divider()
                                Text(effElig.reasons.joined(separator: " · "))
                                    .font(.caption)
                                    .foregroundStyle(.orange)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }

                    // Requester Trust Stats Card
                    if let reqStats = bundle.requesterStats {
                        requesterTrustCard(reqStats, displayName: s.settlement.requesterDisplayName)
                    }

                    // Live Pi MicroVM Sandbox Timeline (if active or completed for this task)
                    if let runState {
                        sandboxTimelineCard(runState, taskID: s.id, rawJSON: bundle.rawJSON)
                    }

                    // Auto-Detected Workspace Deliverables (if any exist locally)
                    if !bundle.workspaceFiles.isEmpty {
                        workspaceDeliverablesCard(taskID: s.id, files: bundle.workspaceFiles)
                    }

                    // Mode-Specific Interactive Section (Auction / Pitch / Campaign / Benchmark)
                    modeSpecificPanel(for: bundle)

                    // Attached Hooks Inspector
                    if !bundle.hooks.isEmpty {
                        hooksInspectorCard(taskID: s.id, title: s.displayTitle, hooks: bundle.hooks)
                    }

                    // Untrusted Task Brief & Acceptance Checks
                    workbenchSurface {
                        VStack(alignment: .leading, spacing: 8) {
                            AdaptiveSplitRow(spacing: 6, trailingWrap: .trailing) {
                                HStack(spacing: 6) {
                                    Image(systemName: "shield.lefthalf.filled").font(.caption).foregroundStyle(.secondary)
                                    Text("Task Brief (Untrusted External Data)")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(.secondary)
                                }
                            } trailing: {
                                CopyActionButton("Copy JSON", text: bundle.rawJSON).controlSize(.mini).fixedSize()
                            }
                            let isLongDesc = d.description.count > 1_200
                            let descExpanded = expandedDescriptions.contains(s.id)
                            let shownDesc: String = if d.description.isEmpty {
                                "(No description provided)"
                            } else if isLongDesc && !descExpanded {
                                String(d.description.prefix(1_200)) + "…"
                            } else {
                                d.description
                            }
                            Text(verbatim: shownDesc)
                                .font(.callout)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            if isLongDesc {
                                let charCount = TaskmarketHelpers.formatCount(d.description.count)
                                Button(descExpanded ? "Show less" : "Show full brief (\(charCount) chars)") {
                                    if descExpanded { expandedDescriptions.remove(s.id) } else { expandedDescriptions.insert(s.id) }
                                }
                                .buttonStyle(.link)
                                .font(.caption)
                            }
                            if let fb = TaskmarketHelpers.nonEmpty(d.feedback) {
                                Divider()
                                Text(verbatim: "Review Feedback: \(fb)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            if !d.checks.isEmpty {
                                Divider()
                                Text("Acceptance Checks (\(TaskmarketHelpers.formatCount(d.checks.count)))")
                                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                TaskmarketFilterableList(
                                    d.checks, noun: "acceptance checks", prompt: "Filter acceptance checks",
                                    query: filterBinding("checks-\(s.id)"), spacing: 4, boundedHeight: 200,
                                    search: { "\($0.kind) \($0.summaryLine)" }
                                ) { chk in
                                    Text(verbatim: "• \(chk.summaryLine)")
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(chk.kind == "commandCheck" ? .orange : .primary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                            let settlementSummary = TaskmarketHelpers.settlementSummaryText(s.settlement)
                            if !settlementSummary.isEmpty {
                                Divider()
                                Text(verbatim: settlementSummary)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }

                    // Secondary Lifecycle & Requester Utilities
                    TMFlowLayout(spacing: 8) {
                        Button("Review Submissions") {
                            store.openReviewSubmissions(
                                taskID: s.id,
                                rewardMicro: s.rewardMicroUsd,
                                evaluatorAddress: s.settlement.evaluator
                            )
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        if isRequester || pendingActionKeys.contains("updatetask") || pendingActionKeys.contains("update_task") {
                            Button("Update Open Task…") {
                                store.updateRewardUSD = ArcUSDC(microUnits: s.rewardMicroUsd).plainUSDString
                                store.updateDurationHours = ""
                                store.activeSheet = .updateTaskComposer(taskID: s.id, title: s.displayTitle)
                            }
                            .buttonStyle(.cloakPush).controlSize(.small)
                        }
                        Button("Appeal Verdict…") {
                            store.appealReason = ""
                            store.activeSheet = .appealComposer(taskID: s.id, title: s.displayTitle)
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        Button("Stage File from Finder…") {
                            Task { await store.stageForCommittedTask(s.id) }
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if let pendingID = store.selectedTaskID {
            VStack(alignment: .leading, spacing: 12) {
                if showBackButton {
                    Button { narrowShowingDetail = false } label: {
                        Label("Back to Tasks", systemImage: "chevron.backward")
                    }
                    .buttonStyle(.cloakPush).controlSize(.small)
                }
                if store.loadingDetail {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(verbatim: "Loading task \(TaskmarketHelpers.shortMiddle(pendingID, head: 10, tail: 6))…")
                            .font(.callout).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let err = store.selectedTaskError ?? store.detailError {
                    InlineNoticeBanner(text: err, tone: .blocked) {
                        Button("Retry") { Task { await store.inspectTask(pendingID) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                    }
                    Spacer()
                } else {
                    Text(verbatim: "Task \(pendingID) unavailable.")
                        .font(.callout).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } else {
            VStack(spacing: 10) {
                Image(systemName: "sidebar.right")
                    .font(.largeTitle)
                    .foregroundStyle(.tertiary)
                Text("Select a task to inspect")
                    .font(.headline)
                Text("View requester trust, eligibility, live bids or pitches, and solve inside Cloak's Pi MicroVM sandbox.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 320)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private func primaryModeActions(
        for bundle: TMTaskDetailBundle,
        isElsewhere: Bool,
        effElig: TMEligibility,
        needsUnlock: Bool
    ) -> some View {
        let s = bundle.detail.summary
        let isExpired = s.expiryRemainingSecs.map { $0 <= 0 } ?? false
        let entryBlocked = bundle.entryCheck?.eligible == false
        let workerDisabledReason: String? = store.isBusy ? "Working…"
            : (store.isPaused ? "Taskmarket earning is paused — resume earning to enter tasks."
            : (store.isWorkerPaused ? "Worker earning is paused — resume worker earning to enter tasks."
            : (needsUnlock ? "Unlock this private task with its access password above first."
            : (isExpired ? "This task has expired."
            : (!s.submissionWindowOpen ? "Submission window is closed for this task."
            : (store.grantExpired ? "Your Taskmarket permission has expired — renew for 24h."
            : (store.commitmentCapReached
                ? "Active commitment limit reached (\(store.activeCommitmentCount) of \(store.maxActiveCommitments))."
            : (entryBlocked ? (TaskmarketHelpers.nonEmpty(bundle.entryCheck?.reason) ?? "Entry requirements not yet met for this task.")
            : (!effElig.eligible ? (effElig.reasons.first ?? "This task is not eligible for your wallet.") : nil)))))))))

        if s.network == .tempo, !s.isProtected, let openVisa {
            Button("Preview in Visa") { openVisa(s) }
                .buttonStyle(.cloakPush)
                .controlSize(.small)
                .disabled(store.isBusy)
        }
        if isElsewhere, let elsewhere = s.network {
            Button("Switch to \(elsewhere.name)") { Task { await store.switchNetwork(to: elsewhere) } }
                .tmPrimaryButton()
        } else {
            TMFlowLayout(spacing: 6) {
                switch s.effectiveMode {
                case "auction":
                    Button("Place Bid…") {
                        let initialBid = s.currentLowestBid ?? s.auctionFloorPrice ?? s.rewardMicroUsd
                        store.bidAmountUSD = ArcUSDC(microUnits: initialBid).plainUSDString
                        store.bidNote = ""
                        store.activeSheet = .bidComposer(
                            taskID: s.id,
                            title: s.displayTitle,
                            floorMicro: s.auctionFloorPrice,
                            lowestMicro: s.currentLowestBid
                        )
                    }
                    .tmPrimaryButton().disabled(workerDisabledReason != nil)
                    .tip(workerDisabledReason ?? "Place a reverse-auction bid (Touch ID confirmed).")
                case "pitch":
                    Button("Submit Pitch…") {
                        store.pitchSummary = ""
                        store.pitchPriceUSD = ArcUSDC(microUnits: s.rewardMicroUsd).plainUSDString
                        store.activeSheet = .pitchComposer(taskID: s.id, title: s.displayTitle)
                    }
                    .tmPrimaryButton().disabled(workerDisabledReason != nil)
                    .tip(workerDisabledReason ?? "Submit a pitch proposal for this task.")
                case "campaign":
                    Button("Enter Campaign") { Task { await store.prepareActionWithGate(kind: "enterCampaign", taskID: s.id) } }
                        .tmPrimaryButton().disabled(workerDisabledReason != nil)
                        .tip(workerDisabledReason ?? "Enter this campaign pool (Touch ID confirmed).")
                default:
                    if s.isOpenClaim {
                        Button("Claim Task") { Task { await store.prepareActionWithGate(kind: "claimTask", taskID: s.id) } }
                            .tmPrimaryButton().disabled(workerDisabledReason != nil)
                            .tip(workerDisabledReason ?? "Claim this task (Touch ID confirmed).")
                            .accessibilityIdentifier("cloak.taskmarket.inspector.claim")
                    }
                }

                let sandboxActive = store.sandboxRuns[s.id]?.stage.isActive == true
                Button {
                    Task { await store.solveInPiSandbox(taskID: s.id, rawJSON: bundle.rawJSON) }
                } label: {
                    Label("Solve in Pi Sandbox", systemImage: "cpu")
                }
                .buttonStyle(s.isOpenClaim || ["auction", "pitch", "campaign"].contains(s.effectiveMode) ? .cloakPush : .cloakProminent)
                .controlSize(.small).fixedSize()
                .disabled(sandboxActive)
                .tip(sandboxActive
                    ? "Pi sandbox solver is currently running."
                    : "Run Pi autonomously in Cloak's NIC-less Linux MicroVM.")

                workInAgentMenu(taskID: s.id, rawJSON: bundle.rawJSON)
            }
        }
    }

    private func cloudMarginMeterRow(budget: TMTaskMarginBudget, taskID: String, rawJSON: String?) -> some View {
        let cap = budget.maxCloudSpendMicroUsd
        let spent = budget.spentCloudMicroUsd
        let ratio = cap > 0 ? min(1.0, Double(spent) / Double(cap)) : 0.0
        let overCap = cap > 0 && spent >= cap
        let nearCap = cap > 0 && ratio >= 0.80 && !overCap
        let barColor: Color = overCap ? .red : (nearCap ? .orange : Color.accentColor)
        return VStack(alignment: .leading, spacing: 5) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .trailing) {
                Text(verbatim: cap > 0
                    ? "Cloud margin: \(TaskmarketHelpers.formatMicro(spent)) / \(TaskmarketHelpers.formatMicro(cap))"
                    : "Cloud spend: \(TaskmarketHelpers.formatMicro(spent)) (uncapped)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(overCap ? Color.red : (nearCap ? Color.orange : Color.secondary))
            } trailing: {
                if overCap {
                    TMFlowLayout(spacing: 6) {
                        if !store.installedModelIDs.isEmpty {
                            Button("Use Local AI ($0)") {
                                Task { await store.startWork(taskID: taskID, rawJSON: rawJSON, tool: nil) }
                            }
                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                        }
                        Button("Raise Margin Cap…") { store.selectedSubTab = .setup }
                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                    }
                }
            }
            if cap > 0 {
                ProgressView(value: ratio).tint(barColor)
            }
        }
    }

    @ViewBuilder
    private func balanceGuidanceBanner(requiredMicro: UInt64) -> some View {
        switch store.checkBalanceSufficiency(requiredMicro: requiredMicro) {
        case .ok:
            EmptyView()
        case .unavailable(let rpcErr):
            orangeGuidanceBox(
                symbol: "exclamationmark.triangle",
                text: "Balance unavailable — verify funds before confirming.",
                helpText: rpcErr
            ) {
                Button("Retry Balance") { Task { await store.refreshWalletBalance() } }
                    .tmPushButton(size: .mini).disabled(store.isBusy)
            }
        case .insufficient(let reqMicro, let availMicro, let sym, let netName):
            let reqText = TaskmarketHelpers.formatMicro(reqMicro)
            let availText = TaskmarketHelpers.formatMicro(availMicro)
            orangeGuidanceBox(
                symbol: "exclamationmark.circle",
                text: "Needs \(reqText) \(sym) on \(netName) (balance: \(availText)).",
                monospaced: true
            ) {
                TMFlowLayout(spacing: 6) {
                    if let addr = TaskmarketHelpers.nonEmpty(store.walletAddr) {
                        Button("Copy Deposit Address") {
                            let shortAddr = TaskmarketHelpers.shortMiddle(addr, head: 8, tail: 6)
                            store.copyToPasteboard(addr, label: "Copied deposit address (\(shortAddr)).")
                        }.tmPushButton(size: .mini)
                    }
                    Button("Fund Wallet…") { AppDelegate.current?.showCloudAndFunds() }.tmPushButton(size: .mini)
                }
            }
        }
    }

    private func orangeGuidanceBox<Trailing: View>(
        symbol: String, text: String, monospaced: Bool = false, helpText: String? = nil,
        @ViewBuilder trailing: () -> Trailing
    ) -> some View {
        let trailingView = trailing()
        return AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .trailing) {
            HStack(spacing: 6) {
                Image(systemName: symbol).font(.caption).foregroundStyle(.orange)
                Text(verbatim: text)
                    .font(monospaced ? .caption.monospacedDigit() : .caption)
                    .foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .help(helpText ?? "")
        } trailing: {
            trailingView
        }
        .padding(8)
        .background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
    }

    private func entryEligibilityLine(_ check: TMTaskEntryCheck) -> String {
        var parts = [check.eligible ? "Eligible to enter" : "Entry requirements not yet met"]
        if check.requiredJobs > 0 {
            parts.append("Jobs: \(TaskmarketHelpers.formatCount(check.countedJobs))/\(TaskmarketHelpers.formatCount(check.requiredJobs))")
        }
        if let reqR = check.requiredRating, reqR.isFinite {
            let cur = check.rating.map { TaskmarketHelpers.formatDecimalRating($0) } ?? "—"
            parts.append("Rating: \(cur)/\(TaskmarketHelpers.formatDecimalRating(reqR))")
        }
        if let reason = TaskmarketHelpers.nonEmpty(check.reason) { parts.append(reason) }
        return parts.joined(separator: " · ")
    }

    private func requesterTrustCard(_ stats: TMRequesterTrustStats, displayName: String?) -> some View {
        let trustColor: Color = stats.trustTier.lowercased() == "caution" ? .orange : .secondary
        let reqTitle = TaskmarketHelpers.nonEmpty(displayName) ?? TaskmarketHelpers.shortMiddle(stats.address, head: 8, tail: 6)
        return workbenchSurface {
            VStack(alignment: .leading, spacing: 6) {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .trailing) {
                    TMFlowLayout(spacing: 5) {
                        Text(verbatim: reqTitle)
                            .font(.callout.weight(.semibold))
                            .lineLimit(1).truncationMode(.middle)
                            .environment(\.layoutDirection, reqTitle.hasPrefix("0x") ? .leftToRight : layoutDirection)
                            .help(displayName ?? stats.address)
                        Text("·").font(.caption).foregroundStyle(.tertiary)
                        Text(verbatim: "Trust: \(stats.trustTier.capitalized)")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(trustColor)
                    }
                } trailing: {
                    Text(verbatim: "\(TaskmarketHelpers.formatPct(stats.completionRatePct)) completion")
                        .font(.caption.weight(.medium).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                let completed = TaskmarketHelpers.plural(stats.completedCount, "completed task")
                let posted = TaskmarketHelpers.formatCount(stats.totalTasksCreated)
                let workers = TaskmarketHelpers.plural(stats.totalUniqueWorkers, "unique worker")
                let attempts = TaskmarketHelpers.plural(stats.totalSubmissionAttempts, "submission attempt")
                Text(verbatim: "\(completed) of \(posted) posted · \(workers) · \(attempts)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if !stats.warningReasons.isEmpty {
                    Text(verbatim: "Caution: \(stats.warningReasons.joined(separator: " · "))")
                        .font(.caption)
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    @ViewBuilder
    private func modeSpecificPanel(for bundle: TMTaskDetailBundle) -> some View {
        let s = bundle.detail.summary
        let isRequester = store.isMyTask(s)
        let pendingSet = Set(bundle.detail.pendingActions.map { $0.lowercased() })
        switch s.effectiveMode {
        case "auction":
            let canFinalizeWinner = isRequester || pendingSet.contains("selectbidwinner") || pendingSet.contains("select_bid_winner")
            workbenchSurface {
                VStack(alignment: .leading, spacing: 8) {
                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                        Label("Reverse Auction", systemImage: "hammer").font(.callout.weight(.semibold))
                    } trailing: {
                        if canFinalizeWinner {
                            prepareGateButton("Finalize Winner", kind: "selectBidWinner", taskID: s.id)
                        }
                    }
                    TMFlowLayout(spacing: 14) {
                        if let start = s.auctionStartPrice { statMini("Start", TaskmarketHelpers.formatMicro(start)) }
                        if let floor = s.auctionFloorPrice { statMini("Floor", TaskmarketHelpers.formatMicro(floor)) }
                        if let low = s.currentLowestBid { statMini("Lowest Bid", TaskmarketHelpers.formatMicro(low)) }
                        statMini("Bids", TaskmarketHelpers.formatCount(max(UInt64(bundle.bids.count), s.auctionBidCount)))
                    }
                    if !bundle.bids.isEmpty {
                        Divider()
                        TaskmarketFilterableList(
                            bundle.bids, noun: "bids", prompt: "Filter bids by bidder or status",
                            query: filterBinding("bids-\(s.id)"), spacing: 6, boundedHeight: 220,
                            search: { "\($0.bidderName ?? "") \($0.bidder) \($0.status ?? "") \($0.note ?? "")" }
                        ) { bid in
                            let bidderLabel = bid.bidderName ?? TaskmarketHelpers.shortMiddle(bid.bidder, head: 8, tail: 4)
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: bidderLabel)
                                        .font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                                        .environment(\.layoutDirection, bidderLabel.hasPrefix("0x") ? .leftToRight : layoutDirection)
                                        .help(bid.bidderName ?? bid.bidder)
                                    if let st = bid.status { Text(verbatim: st).font(.caption2).foregroundStyle(.secondary) }
                                }
                            } trailing: {
                                Text(verbatim: TaskmarketHelpers.formatMicro(bid.amountMicroUsd))
                                    .font(.caption.weight(.semibold).monospacedDigit())
                                    .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                            }
                        }
                    } else {
                        Text("No bids submitted yet.").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        case "pitch":
            workbenchSurface {
                VStack(alignment: .leading, spacing: 8) {
                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                        Label("Worker Pitches", systemImage: "megaphone").font(.callout.weight(.semibold))
                    } trailing: {
                        if let dl = TaskmarketHelpers.nonEmpty(s.pitchDeadline) {
                            Text(verbatim: "Deadline \(TaskmarketHelpers.formatIsoShort(dl))")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    if !bundle.pitches.isEmpty {
                        TaskmarketFilterableList(
                            bundle.pitches, noun: "pitches", prompt: "Filter pitches by worker or summary",
                            query: filterBinding("pitches-\(s.id)"), spacing: 6, boundedHeight: 240,
                            search: { "\($0.workerName ?? "") \($0.workerAddress) \($0.summary) \($0.status ?? "")" }
                        ) { pitch in
                            let workerLabel = pitch.workerName ?? TaskmarketHelpers.shortMiddle(pitch.workerAddress, head: 8, tail: 4)
                            let isExpanded = expandedPitches.contains(pitch.id)
                            let isLongPitch = pitch.summary.count > 180 || pitch.summary.contains("\n")
                            VStack(alignment: .leading, spacing: 4) {
                                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                    TMFlowLayout(spacing: 6) {
                                        Text(verbatim: workerLabel)
                                            .font(.caption.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                                            .environment(\.layoutDirection, workerLabel.hasPrefix("0x") ? .leftToRight : layoutDirection)
                                            .help(pitch.workerName ?? pitch.workerAddress)
                                        if let p = pitch.proposedPriceMicroUsd {
                                            Text(verbatim: TaskmarketHelpers.formatMicro(p))
                                                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                                                .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                                        }
                                    }
                                } trailing: {
                                    if isRequester || pendingSet.contains("selectpitch") || pendingSet.contains("select_pitch") {
                                        Button("Select Winner") {
                                            let pitchIDJSON = TaskmarketHelpers.jsonString(pitch.id)
                                            let workerJSON = TaskmarketHelpers.jsonString(pitch.workerAddress)
                                            let body = "{\"pitchId\":\(pitchIDJSON),\"workerAddress\":\(workerJSON)}"
                                            Task {
                                                await store.prepareActionWithGate(
                                                    kind: "selectPitch",
                                                    taskID: s.id,
                                                    worker: pitch.workerAddress,
                                                    bodyJSON: body
                                                )
                                            }
                                        }
                                        .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                    }
                                }
                                Text(verbatim: pitch.summary)
                                    .font(.caption).foregroundStyle(.secondary)
                                    .lineLimit(isExpanded ? nil : 3)
                                    .fixedSize(horizontal: false, vertical: true)
                                if isLongPitch {
                                    Button(isExpanded ? "Collapse" : "Expand") {
                                        if isExpanded { expandedPitches.remove(pitch.id) } else { expandedPitches.insert(pitch.id) }
                                    }
                                    .buttonStyle(.link).font(.caption2)
                                }
                            }
                            .tmItemCard(radius: 6)
                        }
                    } else {
                        Text("No pitches submitted yet. Submit a concise proposal to be commissioned.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        case "campaign":
            let budget = s.campaignBudgetMicroUsd ?? s.rewardMicroUsd
            let unit = s.campaignUnitMicroUsd ?? 0
            let entries = max(UInt64(bundle.campaignEntries.count), s.campaignEntriesCount ?? s.submissionCount)
            let capacity = unit > 0 ? max(1, budget / unit) : 0
            let progress = capacity > 0 ? min(1.0, Double(entries) / Double(capacity)) : 0.0
            workbenchSurface {
                VStack(alignment: .leading, spacing: 8) {
                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                        Label("Campaign Pool", systemImage: "person.3").font(.callout.weight(.semibold))
                    } trailing: {
                        Text(verbatim: TaskmarketHelpers.plural(entries, "entry", "entries"))
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    TMFlowLayout(spacing: 14) {
                        if unit > 0 { statMini("Unit Payout", TaskmarketHelpers.formatMicro(unit)) }
                        statMini("Budget", TaskmarketHelpers.formatMicro(budget))
                        if capacity > 0 {
                            let slotsText = "\(TaskmarketHelpers.formatCount(entries)) / \(TaskmarketHelpers.formatCount(capacity))"
                            statMini("Slots", slotsText)
                        }
                    }
                    if capacity > 0 {
                        ProgressView(value: progress).tint(Color.accentColor)
                    }
                    let canManageCampaign = isRequester
                        || pendingSet.contains("campaignpause")
                        || pendingSet.contains("campaignresume")
                        || pendingSet.contains("campaignsettle")
                        || pendingSet.contains("campaigntopup")
                    if canManageCampaign {
                        TMFlowLayout(spacing: 6) {
                            prepareGateButton("Pause", kind: "campaignPause", taskID: s.id, controlSize: .mini)
                            prepareGateButton("Resume", kind: "campaignResume", taskID: s.id, controlSize: .mini)
                            prepareGateButton("Settle Pending", kind: "campaignSettle", taskID: s.id, controlSize: .mini)
                            Button("Top Up…") {
                                store.topUpAmountUSD = "5.00"
                                store.activeSheet = .campaignTopUp(taskID: s.id, title: s.displayTitle)
                            }.buttonStyle(.cloakPush).controlSize(.mini)
                        }
                    }
                    if !bundle.campaignEntries.isEmpty {
                        Divider()
                        TaskmarketFilterableList(
                            bundle.campaignEntries, noun: "campaign entries", prompt: "Filter entries by worker or status",
                            query: filterBinding("entries-\(s.id)"), spacing: 6, boundedHeight: 220,
                            search: { "\($0.workerName ?? "") \($0.workerAddress) \($0.status)" }
                        ) { ent in
                            let workerLabel = ent.workerName ?? TaskmarketHelpers.shortMiddle(ent.workerAddress, head: 8, tail: 4)
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                Text(verbatim: workerLabel)
                                    .font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                                    .environment(\.layoutDirection, workerLabel.hasPrefix("0x") ? .leftToRight : layoutDirection)
                                    .help(ent.workerName ?? ent.workerAddress)
                            } trailing: {
                                Text(verbatim: ent.status.capitalized).font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
        case "benchmark":
            workbenchSurface {
                VStack(alignment: .leading, spacing: 8) {
                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                        Label("Benchmark Evaluation", systemImage: "gauge.with.dots.needle.67percent").font(.callout.weight(.semibold))
                    } trailing: {
                        Button("Leaderboard & Submissions") {
                            store.openReviewSubmissions(
                                taskID: s.id,
                                rewardMicro: s.rewardMicroUsd,
                                evaluatorAddress: s.settlement.evaluator
                            )
                        }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    }
                    if let metric = TaskmarketHelpers.nonEmpty(bundle.detail.metricDescription ?? s.metricDescription) {
                        KeyValueRow("Metric", value: metric)
                    }
                    if let target = TaskmarketHelpers.nonEmpty(bundle.detail.metricTarget ?? s.metricTarget) {
                        KeyValueRow("Target", value: target, monospaced: true)
                    }
                    Text(verbatim: "\(TaskmarketHelpers.plural(s.submissionCount, "submission")) evaluated so far.")
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
        default:
            EmptyView()
        }
    }

    private func hooksInspectorCard(taskID: String, title: String, hooks: [TMHookSummary]) -> some View {
        workbenchSurface {
            VStack(alignment: .leading, spacing: 8) {
                Label("Attached Hooks (\(TaskmarketHelpers.formatCount(hooks.count)))", systemImage: "link.badge.plus")
                    .font(.callout.weight(.semibold))
                ForEach(tmUniqueRows(hooks)) { entry in
                    let hook = entry.item
                    AdaptiveSplitRow(alignment: .top, spacing: 8, trailingWrap: .trailing) {
                        VStack(alignment: .leading, spacing: 2) {
                            TMFlowLayout(spacing: 5) {
                                Text(verbatim: hook.name ?? TaskmarketHelpers.shortMiddle(hook.address, head: 8, tail: 6))
                                    .font(.caption.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                                    .help(hook.name ?? hook.address)
                                let metaParts = [
                                    hook.verified ? "Verified" : nil,
                                    TaskmarketHelpers.nonEmpty(hook.category),
                                ].compactMap { $0 }
                                if !metaParts.isEmpty {
                                    Text(verbatim: "· \(metaParts.joined(separator: " · "))")
                                        .font(.caption.weight(.medium))
                                        .foregroundStyle(.secondary)
                                }
                            }
                            if let desc = TaskmarketHelpers.nonEmpty(hook.description) {
                                Text(verbatim: desc).font(.caption2).foregroundStyle(.secondary).lineLimit(2)
                            }
                            Text(verbatim: "\(hook.address) · \(TaskmarketHelpers.plural(hook.activeTaskCount, "active task"))")
                                .font(.caption2.monospaced()).foregroundStyle(.tertiary).lineLimit(1).truncationMode(.middle)
                                .environment(\.layoutDirection, .leftToRight)
                                .help(hook.address)
                        }
                    } trailing: {
                        Button("Call Hook…") {
                            store.hookCallPayloadJSON = "{\"hook\":\(TaskmarketHelpers.jsonString(hook.address))}"
                            store.activeSheet = .hookCallComposer(taskID: taskID, title: title, hookAddress: hook.address)
                        }
                        .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                    }
                }
            }
        }
    }

    private func sandboxTimelineCard(_ run: TMSandboxRunState, taskID: String, rawJSON: String?) -> some View {
        let milestones: [(TMSandboxRunState.Stage, String)] = [
            (.preparingWorkspace, "Workspace Ready"),
            (.runningInSandbox, "Running in Sandbox"),
            (.scanningOutput, "Scanning Output"),
            (.readyForSubmit, "Ready for Touch ID Submit"),
        ]
        let logExpanded = expandedSandboxLogs.contains(taskID)
        let logLabel = run.logLines.count > 80
            ? "Sandbox Output (last 80 of \(TaskmarketHelpers.formatCount(run.logLines.count)) lines)"
            : "Sandbox Output (\(TaskmarketHelpers.plural(run.logLines.count, "line")))"
        return workbenchSurface {
            VStack(alignment: .leading, spacing: 10) {
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    HStack(spacing: 8) {
                        let stageIcon = run.stage == .readyForSubmit
                            ? "checkmark.circle.fill"
                            : (run.stage == .failed ? "exclamationmark.triangle.fill" : "cpu")
                        Image(systemName: stageIcon)
                            .foregroundStyle(run.stage == .readyForSubmit ? .green : (run.stage == .failed ? .orange : Color.accentColor))
                        VStack(alignment: .leading, spacing: 1) {
                            Text("Pi MicroVM Sandbox Solver").font(.callout.weight(.semibold))
                            Text(verbatim: "\(run.stage.label) · \(run.model)")
                                .font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(run.model)
                        }
                    }
                } trailing: {
                    HStack(spacing: 6) {
                        if run.stage.isActive {
                            ProgressView().controlSize(.small)
                            Button("Stop") { store.cancelSandboxRun(taskID: taskID) }
                                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                        } else {
                            Button("Re-run") { Task { await store.solveInPiSandbox(taskID: taskID, rawJSON: rawJSON) } }
                                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                        }
                    }
                }

                // 4-step structured timeline bar
                TMFlowLayout(spacing: 10) {
                    ForEach(milestones, id: \.0.rawValue) { stage, label in
                        let done = run.stage.rawValue >= stage.rawValue && run.stage != .failed && run.stage != .cancelled
                        let current = run.stage == stage
                        HStack(spacing: 4) {
                            Image(systemName: done ? "checkmark.circle.fill" : (current ? "circle.inset.filled" : "circle"))
                                .font(.caption2)
                                .foregroundStyle(done ? .green : (current ? Color.accentColor : .secondary))
                            Text(label)
                                .font(.caption2.weight(current ? .semibold : .regular))
                                .foregroundStyle(done || current ? .primary : .secondary)
                        }
                    }
                }

                if let err = run.errorText {
                    InlineNoticeBanner(text: err, tone: .attention) {
                        TMFlowLayout(spacing: 6) {
                            if run.needsMicroVMStart {
                                Button("Start MicroVM") { store.startSealedMicroVM() }
                                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }
                            if run.needsDoorStart {
                                Button("Open Cloak Incognito") { store.openCloakIncognitoForSandbox() }
                                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }
                            if run.needsComputeSetup {
                                Button("Install Model…") { AppDelegate.current?.openLocalModels() }
                                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                Button("Cloud Wallets…") { AppDelegate.current?.showCloudAndFunds() }
                                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                            }
                        }
                    }
                }

                if !run.logLines.isEmpty {
                    DisclosureGroup(isExpanded: Binding(
                        get: { logExpanded },
                        set: { if $0 { expandedSandboxLogs.insert(taskID) } else { expandedSandboxLogs.remove(taskID) } }
                    )) {
                        ScrollView {
                            LazyVStack(alignment: .leading, spacing: 2) {
                                ForEach(Array(run.logLines.suffix(80).enumerated()), id: \.offset) { _, line in
                                    Text(verbatim: line)
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(.secondary)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                            }
                            .environment(\.layoutDirection, .leftToRight)
                            .padding(8)
                        }
                        .frame(maxHeight: 160)
                        .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(.separator))
                    } label: {
                        Text(verbatim: logLabel)
                            .font(.caption.weight(.medium)).monospacedDigit()
                    }
                }
            }
        }
    }

    private func workspaceDeliverablesCard(taskID: String, files: [TMWorkspaceDeliverable]) -> some View {
        workbenchSurface {
            VStack(alignment: .leading, spacing: 8) {
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    Label("Workspace Deliverables (\(TaskmarketHelpers.formatCount(files.count)))", systemImage: "doc.badge.gearshape")
                        .font(.callout.weight(.semibold))
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        Button("Rescan") { Task { await store.scanWorkspaceDeliverables(taskID: taskID) } }
                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                        Button("Pick Other…") { Task { await store.stageForCommittedTask(taskID) } }
                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                    }
                }
                TaskmarketFilterableList(
                    files, noun: "deliverables", prompt: "Filter deliverables by file path or type",
                    query: filterBinding("wsFiles-\(taskID)"), spacing: 6, boundedHeight: 220,
                    search: { "\($0.relativePath) \($0.mimeType)" }
                ) { file in
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .trailing) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(verbatim: file.relativePath)
                                .font(.callout.weight(.medium))
                                .lineLimit(1).truncationMode(.middle)
                                .environment(\.layoutDirection, .leftToRight)
                                .help(file.fullPath)
                            let stagedSuffix = file.alreadyStaged ? " · Staged" : ""
                            Text(verbatim: "\(CloakByteFormat.string(file.sizeBytes)) · \(file.mimeType)\(stagedSuffix)")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    } trailing: {
                        TMFlowLayout(spacing: 6) {
                            Button("Stage Only") {
                                Task { await store.stageWorkspaceFile(taskID: taskID, file: file, submitImmediately: false) }
                            }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                            Button("Stage & Submit") {
                                Task { await store.stageWorkspaceFile(taskID: taskID, file: file, submitImmediately: true) }
                            }
                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        }
                        .disabled(store.isBusy)
                    }
                    .tmItemCard(opacity: 0.025)
                }
            }
        }
    }

    // MARK: - Tab 2: My Work

    private var myWorkTab: some View {
        let overview = store.myWorkOverview
        let commitments = store.activeCommitments
        let staged = store.snap?.artifacts ?? []
        return centeredScrollPage {
            AdaptiveSplitRow(alignment: .top, spacing: 8, trailingWrap: .trailing) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("My Work").font(.title3.weight(.semibold))
                    Text("Active commitments, Pi MicroVM runs, auto-detected workspace files, and settled payouts.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                Button(store.loadingMyWork ? "Refreshing…" : "Refresh Overview") {
                    Task { await store.loadMyWorkOverview() }
                }
                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                .disabled(store.loadingMyWork)
            }

            let activeVal = "\(TaskmarketHelpers.formatCount(store.activeCommitmentCount)) / "
                + TaskmarketHelpers.formatCount(store.maxActiveCommitments)
            MetricHairlineStrip(items: [
                MetricStripItem("Active Work", value: activeVal, detail: "In-progress tasks"),
                MetricStripItem(
                    "Submissions",
                    value: TaskmarketHelpers.formatCount(overview?.mySubmissions.count ?? 0),
                    detail: "Submitted on-chain"
                ),
                MetricStripItem(
                    "Completed",
                    value: TaskmarketHelpers.formatCount(overview?.completedWork.count ?? 0),
                    detail: "Accepted tasks"
                ),
                MetricStripItem(
                    "Local Net P&L",
                    value: TaskmarketHelpers.formatSignedMicroPlus(store.totalLocalNetProfitMicroUsd),
                    detail: "Across \(TaskmarketHelpers.plural(store.snap?.playbookCount ?? 0, "record"))"
                ),
            ])

            // Active Commitments & Sandbox Runs
            workbenchSurface {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Active Commitments").font(.headline)
                    if commitments.isEmpty && store.sandboxRuns.isEmpty {
                        Text("No active claims or sandbox runs yet. Explore open tasks to claim or solve locally.")
                            .font(.callout).foregroundStyle(.secondary)
                    } else {
                        TaskmarketFilterableList(
                            commitments, noun: "active commitments", prompt: "Filter commitments by task ID or summary",
                            query: filterBinding("commitments"),
                            search: { "\($0.approvalSummary) \($0.taskId ?? "") \($0.phase)" }
                        ) { op in
                            if let tid = op.taskId {
                                commitmentCard(op: op, taskID: tid)
                            }
                        }
                        let extraRuns = store.sandboxRuns.values
                            .filter { run in !commitments.contains(where: { $0.taskId == run.taskId }) }
                            .sorted { a, b in
                                if a.startedAt != b.startedAt { return a.startedAt > b.startedAt }
                                return a.taskId < b.taskId
                            }
                        ForEach(tmUniqueRows(extraRuns)) { entry in
                            sandboxTimelineCard(entry.item, taskID: entry.item.taskId, rawJSON: nil)
                        }
                    }
                }
            }

            // My Bids
            if let bids = overview?.myBids, !bids.isEmpty {
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("My Auction Bids (\(TaskmarketHelpers.formatCount(bids.count)))").font(.headline)
                        TaskmarketFilterableList(
                            bids, noun: "bids", prompt: "Filter bids by task ID or status",
                            query: filterBinding("myBids"),
                            search: { "\($0.taskId ?? "") \($0.id) \($0.status ?? "") \($0.note ?? "")" }
                        ) { bid in
                            let bidLabel = bid.taskId ?? bid.id
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: bidLabel).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle)
                                        .environment(\.layoutDirection, .leftToRight)
                                        .help(bidLabel)
                                    if let st = bid.status { Text(verbatim: st.capitalized).font(.caption2).foregroundStyle(.secondary) }
                                }
                            } trailing: {
                                HStack(spacing: 8) {
                                    Text(verbatim: TaskmarketHelpers.formatMicro(bid.amountMicroUsd))
                                        .font(.callout.weight(.semibold).monospacedDigit())
                                        .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                                    if let tid = bid.taskId {
                                        Button("Inspect") { Task { await store.inspectTask(tid) } }
                                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // My Submissions
            workbenchSurface {
                VStack(alignment: .leading, spacing: 8) {
                    Text("My Submissions (\(TaskmarketHelpers.formatCount(overview?.mySubmissions.count ?? 0)))").font(.headline)
                    if let subs = overview?.mySubmissions, !subs.isEmpty {
                        TaskmarketFilterableList(
                            subs, noun: "submissions", prompt: "Filter submissions by title, task ID, or status",
                            query: filterBinding("mySubs"),
                            search: { "\($0.title ?? "") \($0.taskId) \($0.status)" }
                        ) { sub in
                            let subTitle = sub.title ?? sub.taskId
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: subTitle)
                                        .font(.callout.weight(.medium))
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                        .help(subTitle)
                                    let filesText = TaskmarketHelpers.plural(sub.artifactCount, "file")
                                    let dateText = TaskmarketHelpers.formatIsoShort(sub.submittedAt)
                                    Text(verbatim: "\(filesText) · \(sub.status.capitalized) · \(dateText)")
                                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                                }
                            } trailing: {
                                Button("Review") { store.openReviewSubmissions(taskID: sub.taskId, rewardMicro: nil) }
                                    .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                            }
                        }
                    } else {
                        Text("No submitted deliverables found for your wallet on this network.").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }

            // Completed Work & Sponsored Rewards
            if let completed = overview?.completedWork, !completed.isEmpty {
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Completed Work (\(TaskmarketHelpers.formatCount(completed.count)))").font(.headline)
                        TaskmarketFilterableList(
                            completed, noun: "completed items", prompt: "Filter completed work by title or task ID",
                            query: filterBinding("completedWork"),
                            search: { "\($0.title) \($0.taskId)" }
                        ) { item in
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: item.title)
                                        .font(.callout.weight(.medium))
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                        .help(item.title)
                                    Text(verbatim: TaskmarketHelpers.formatIsoShort(item.completedAt))
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            } trailing: {
                                HStack(spacing: 8) {
                                    if let rating = item.rating, rating.isFinite {
                                        Text(verbatim: "★ \(TaskmarketHelpers.formatDecimalRating(rating))")
                                            .font(.caption.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                    }
                                    Text(verbatim: TaskmarketHelpers.formatMicro(item.payoutMicroUsd))
                                        .font(.callout.weight(.semibold).monospacedDigit()).foregroundStyle(.green)
                                        .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                                }
                            }
                        }
                    }
                }
            }

            // Staged Artifacts Ready for Submit
            if !staged.isEmpty {
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Staged Deliverables (\(TaskmarketHelpers.formatCount(staged.count)))").font(.headline)
                        TaskmarketFilterableList(
                            staged, noun: "staged deliverables", prompt: "Filter staged deliverables by filename or task ID",
                            query: filterBinding("artifacts"),
                            search: { "\($0.fileName) \($0.taskId) \($0.artifactId) \($0.frozenSha256)" }
                        ) { art in
                            stagedArtifactRow(art)
                        }
                    }
                }
            }
        }
    }

    private func commitmentCard(op: TMOp, taskID tid: String) -> some View {
        let budget = store.snap?.taskBudgets?[tid]
        let wsFiles = store.workspaceFilesByTask[tid] ?? []
        let run = store.sandboxRuns[tid]
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(alignment: .top, spacing: 8, trailingWrap: .trailing) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: TaskmarketHelpers.nonEmpty(op.approvalSummary) ?? tid)
                        .font(.callout.weight(.semibold)).lineLimit(2)
                    Text(verbatim: "Task \(tid) · \(op.phase)")
                        .font(.caption.monospaced()).foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                    if let b = budget, (b.maxCloudSpendMicroUsd > 0 || b.spentCloudMicroUsd > 0) {
                        let spentText = TaskmarketHelpers.formatMicro(b.spentCloudMicroUsd)
                        let capText = b.maxCloudSpendMicroUsd > 0
                            ? TaskmarketHelpers.formatMicro(b.maxCloudSpendMicroUsd)
                            : "uncapped"
                        Text("Cloud spend \(spentText) / \(capText)")
                            .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    Button("Solve in Pi Sandbox") {
                        Task { await store.solveInPiSandbox(taskID: tid, rawJSON: nil) }
                    }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    Button("Pick File…") {
                        Task { await store.stageForCommittedTask(tid) }
                    }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    Button("Inspect") {
                        Task { await store.inspectTask(tid) }
                    }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
            }

            if let run { sandboxTimelineCard(run, taskID: tid, rawJSON: nil) }
            if !wsFiles.isEmpty { workspaceDeliverablesCard(taskID: tid, files: wsFiles) }
        }
        .tmItemCard(padding: 12, radius: 8, opacity: 0.025)
    }

    private func stagedArtifactRow(_ art: TMArtifact) -> some View {
        let fname = TaskmarketHelpers.nonEmpty(art.fileName) ?? art.artifactId
        let needsAttention = !art.checkReport.passed || art.leakScan.secretCount > 0 || art.leakScan.isBinaryUnscanned
        let submitDisabledReason: String? = store.isBusy ? "Working…"
            : (art.leakScan.secretCount > 0 ? "Blocked by Private Data Mask — remove detected secrets and re-scan."
            : (!art.checkReport.passed ? "Fix failing acceptance checks and re-scan before submitting." : nil))
        return VStack(alignment: .leading, spacing: 4) {
            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                VStack(alignment: .leading, spacing: 2) {
                    TMFlowLayout(spacing: 5) {
                        Text(verbatim: fname).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(fname)
                        Text("·").font(.caption).foregroundStyle(.tertiary)
                        Text(art.checkReport.passed ? "Checks OK" : "Checks failed")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(art.checkReport.passed ? Color.secondary : Color.red)
                        Text("·").font(.caption).foregroundStyle(.tertiary)
                        leakStatusText(art.leakScan)
                    }
                    let sizeStr = CloakByteFormat.string(art.sizeBytes)
                    let shaStr = TaskmarketHelpers.shortMiddle(art.frozenSha256)
                    Text(verbatim: "Task \(art.taskId) · \(sizeStr) · sha256 \(shaStr)")
                        .font(.caption2.monospaced()).monospacedDigit().foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight)
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if needsAttention {
                        Button("Reveal in Finder") {
                            store.revealArtifactInFinder(art)
                        }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        Button("Re-scan") {
                            Task { await store.rescanStagedArtifact(art) }
                        }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        .disabled(store.isBusy)
                    }
                    Button("Submit Work…") {
                        Task { await store.prepareActionWithGate(kind: "submitWork", taskID: art.taskId, artifactID: art.artifactId) }
                    }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(submitDisabledReason != nil)
                    .tip(submitDisabledReason ?? "Submit this staged deliverable (Touch ID confirmed).")
                }
            }
            if !art.leakScan.findings.isEmpty {
                let findingsText = art.leakScan.findings.prefix(4).joined(separator: "; ")
                Text(verbatim: "Leak Scan: \(findingsText)")
                    .font(.caption2).foregroundStyle(art.leakScan.secretCount > 0 ? .red : .orange)
            }
        }
        .tmItemCard(opacity: 0.025)
    }

    // MARK: - Tab 3: Request (Clean-Room Composer + My Posted Tasks)

    private var requestTab: some View {
        let net = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
        let rewardMicro = TaskmarketHelpers.parseMicro(store.postRewardUSD)
        let durSecs = TaskmarketHelpers.parseDurationSeconds(store.postDurationHours)
        let descCount = store.postDescription.trimmingCharacters(in: .whitespacesAndNewlines).count
        let tagCount = store.postTags
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .count
        let postedTasks = store.myWorkOverview?.myPostedTasks ?? []

        return centeredScrollPage {
            // Post a Task Composer
            workbenchSurface {
                VStack(alignment: .leading, spacing: 12) {
                    AdaptiveSplitRow(alignment: .top, spacing: 8, trailingWrap: .trailing) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Post a Task").font(.headline)
                            Text("Checked locally before leaving your Mac. Nothing signs until you confirm with Touch ID.")
                                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    } trailing: {
                        Text(verbatim: "\(TaskmarketHelpers.formatCount(descCount)) / 32,000")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(descCount > 32_000 ? .red : (descCount > 28_000 ? .orange : .secondary))
                    }

                    editorBox(text: $store.postDescription, minHeight: 96, invalid: descCount > 32_000)

                        TMFlowLayout(spacing: 12) {
                            labeledInput("Reward (\(net.stableSymbol))", text: $store.postRewardUSD, placeholder: "1.00", width: 104)
                            labeledInput("Fee Ceiling", text: $store.postFeeUSD, placeholder: "0.05", width: 88)
                            labeledInput("Duration (hrs)", text: $store.postDurationHours, placeholder: "24", width: 92)
                            labeledPicker("Work Mode", selection: $store.postMode) {
                                ForEach(TaskmarketWorkMode.allCases.filter { $0 != .all }) { m in
                                    Text(m.label).tag(m.rawValue)
                                }
                            }
                            labeledPicker("Terms", selection: $store.postTermsPreset) {
                                ForEach(TaskmarketTermsPreset.allCases) { Text($0.label).tag($0) }
                            }
                        }

                        VStack(alignment: .leading, spacing: 4) {
                            AdaptiveSplitRow(spacing: 6, trailingWrap: .trailing) {
                                Text("Tags (comma-separated)").font(.caption2).foregroundStyle(.secondary)
                            } trailing: {
                                Text(verbatim: "\(TaskmarketHelpers.formatCount(tagCount))/12 \(tagCount == 1 ? "tag" : "tags")")
                                    .font(.caption2.monospacedDigit()).foregroundStyle(tagCount > 12 ? .red : .secondary)
                            }
                            TextField("Task tags", text: $store.postTags, prompt: Text("data-cleaning, json-extraction"))
                                .labelsHidden().textFieldStyle(.roundedBorder)
                        }

                        Divider()

                        // Wave C: Auto-Redact Company Names & Secrets + Side-by-Side Diff
                        VStack(alignment: .leading, spacing: 8) {
                            Toggle(isOn: $store.autoRedactEnabled) {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text("Auto-Redact Company Names & Secrets").font(.callout.weight(.medium))
                                    Text("Replaces private names and internal terms with safe placeholders before posting; "
                                        + "Cloak restores them automatically when reviewing submissions.")
                                        .font(.caption).foregroundStyle(.secondary)
                                }
                            }
                            .toggleStyle(.switch)

                            if store.autoRedactEnabled || store.cleanRoomResult != nil {
                                editorBox(text: $store.cleanRoomAliasText, minHeight: 54, font: .caption.monospaced())
                                Text("Format: `AcmeCorp => ClientA` or one term per line to auto-alias.")
                                    .font(.caption2).foregroundStyle(.secondary)

                                TMFlowLayout(spacing: 8) {
                                    Toggle("Strip code comments", isOn: $store.cleanRoomStripComments)
                                        .toggleStyle(.checkbox).controlSize(.small)
                                    Button("Compile & Preview Redaction") {
                                        Task { await store.compileCleanRoomBrief() }
                                    }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                                    .disabled(descCount == 0 || store.isBusy)
                                    if store.cleanRoomOriginalBackup != nil {
                                        Button("Restore Original") { store.restoreOriginalBriefFromCleanRoom() }
                                            .buttonStyle(.cloakPush).controlSize(.small)
                                    }
                                }

                                // Crisp Side-by-Side Diff (Original vs. Public Brief) — stacks cleanly on narrow windows
                                if let cr = store.cleanRoomResult {
                                    let originalColumn = VStack(alignment: .leading, spacing: 4) {
                                        Text("Original (Private on Mac)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                        ScrollView {
                                            Text(verbatim: store.cleanRoomOriginalBackup ?? "")
                                                .font(.caption).frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                        .frame(minHeight: 72, maxHeight: 160)
                                        .padding(8)
                                        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                    }
                                    let publicColumn = VStack(alignment: .leading, spacing: 4) {
                                        Text("Public Brief (Posted to Taskmarket)")
                                            .font(.caption.weight(.semibold))
                                            .foregroundStyle(Color.accentColor)
                                        ScrollView {
                                            Text(verbatim: cr.abstractedBrief)
                                                .font(.caption).frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                        .frame(minHeight: 72, maxHeight: 160)
                                        .padding(8)
                                        .background(
                                            Color.accentColor.opacity(0.06),
                                            in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                                        )
                                    }
                                    VStack(alignment: .leading, spacing: 8) {
                                        TMFlowLayout(spacing: 5) {
                                            let aliasesText = TaskmarketHelpers.plural(cr.aliasCount, "alias", "aliases")
                                            let replText = TaskmarketHelpers.plural(cr.replacementsApplied, "replacement")
                                            Text(verbatim: "Local map sealed (\(aliasesText)) · \(replText)")
                                                .font(.caption.weight(.medium).monospacedDigit())
                                                .foregroundStyle(.secondary)
                                            Text("·").font(.caption).foregroundStyle(.tertiary)
                                            Text(cr.residualDisclosureScan.passed ? "Public brief clean" : "Check findings")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(cr.residualDisclosureScan.passed ? Color.secondary : Color.orange)
                                        }
                                        ViewThatFits(in: .horizontal) {
                                            HStack(alignment: .top, spacing: 10) {
                                                originalColumn.frame(minWidth: 220, maxWidth: .infinity)
                                                publicColumn.frame(minWidth: 220, maxWidth: .infinity)
                                            }
                                            VStack(alignment: .leading, spacing: 10) {
                                                originalColumn
                                                publicColumn
                                            }
                                        }
                                    }
                                    .padding(10)
                                    .background(Color.primary.opacity(0.02), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                                }
                            }
                        }

                        Divider()

                        // Hidden Auto-Grading Tests (Private Local Holdouts)
                        DisclosureGroup {
                            VStack(alignment: .leading, spacing: 8) {
                                Text("Assertions stay encrypted on your Mac and are never uploaded. "
                                    + "Cloak runs deterministic checks automatically and runs sandboxed test commands "
                                    + "inside the Pi MicroVM.")
                                    .font(.caption).foregroundStyle(.secondary)
                                TMFlowLayout(spacing: 8) {
                                    labeledPicker("Test Type", selection: $store.newHoldoutKind) {
                                        Text("JSON Pointer Equals").tag("jsonPointerEquals")
                                        Text("JSON Numeric Range").tag("jsonNumericRange")
                                        Text("CSV Cell Equals (row:col)").tag("csvCellEquals")
                                        Text("Regex Match").tag("regexMatch")
                                        Text("Contains Text").tag("containsText")
                                        Text("Exact SHA-256").tag("exactSha256")
                                        Text("Pi Sandbox Command").tag("sandboxedCommand")
                                    }
                                    labeledInput("Label", text: $store.newHoldoutLabel, placeholder: "Hidden accuracy test", width: 150)
                                    if ["jsonPointerEquals", "jsonNumericRange", "csvCellEquals"].contains(store.newHoldoutKind) {
                                        labeledInput(
                                            store.newHoldoutKind == "csvCellEquals" ? "Row:Col" : "JSON Pointer",
                                            text: $store.newHoldoutTarget,
                                            placeholder: "/metrics/score",
                                            width: 130
                                        )
                                    }
                                    let expectedLabel = store.newHoldoutKind == "jsonNumericRange"
                                        ? "Min"
                                        : (store.newHoldoutKind == "sandboxedCommand" ? "Test Command" : "Expected / Pattern")
                                    labeledInput(
                                        expectedLabel,
                                        text: $store.newHoldoutExpected,
                                        placeholder: store.newHoldoutKind == "sandboxedCommand" ? "pytest -q" : "0.95",
                                        width: 150
                                    )
                                    if store.newHoldoutKind == "jsonNumericRange" {
                                        labeledInput("Max", text: $store.newHoldoutMax, placeholder: "1.0", width: 76)
                                    }
                                    labeledInput("File Glob", text: $store.newHoldoutGlob, placeholder: "*.json", width: 84)
                                    labeledInput("Pass %", text: $store.holdoutThresholdPct, placeholder: "100", width: 58)
                                    Button("Add Test") { store.addHoldoutDraftItem() }
                                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                }
                                ForEach(tmUniqueRows(store.holdoutItems)) { entry in
                                    let item = entry.item
                                    let specDesc = item.target.isEmpty ? item.expected : "\(item.target) = \(item.expected)"
                                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                        TMFlowLayout(spacing: 6) {
                                            Text(verbatim: item.label).font(.caption.weight(.medium))
                                            Text(verbatim: "\(item.kind) · \(specDesc)")
                                                .font(.caption2.monospaced())
                                                .foregroundStyle(.secondary)
                                                .lineLimit(1)
                                                .truncationMode(.middle)
                                                .environment(\.layoutDirection, .leftToRight)
                                        }
                                    } trailing: {
                                        Button("Remove") { store.removeHoldoutDraftItem(item.id) }
                                            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                    }
                                }
                            }
                            .padding(.top, 6)
                        } label: {
                            Text("Hidden Auto-Grading Tests (\(TaskmarketHelpers.formatCount(store.holdoutItems.count)) sealed locally)")
                                .font(.callout.weight(.medium)).monospacedDigit()
                        }

                        // Balance Pre-Check + Submit Bar
                        let postFeeMicro = TaskmarketHelpers.parseMicro(store.postFeeUSD)
                        let postTotalNeed = rewardMicro.addingReportingOverflow(postFeeMicro)
                        balanceGuidanceBanner(requiredMicro: postTotalNeed.overflow ? UInt64.max : postTotalNeed.partialValue)

                        let postReason: String? = store.isBusy ? "Working…"
                            : (store.isPaused ? "Taskmarket is paused — resume earning to post a task."
                            : (descCount == 0 ? "Enter a task description first."
                            : (descCount > 32_000 ? "Description exceeds 32,000 characters."
                            : (tagCount > 12 ? "Use at most 12 tags."
                            : (rewardMicro == 0 ? "Enter a positive reward amount."
                            : (durSecs == nil ? "Enter a valid positive duration in hours." : nil))))))
                        AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, trailingWrap: .trailing) {
                            Button {
                                ShieldedWallet.shared.pendingPrivateFund = .init(network: .base, target: "taskmarket_requester")
                                AppDelegate.current?.showShieldedWallet(rail: .privacyPools)
                            } label: {
                                Label("Fund Privately…", systemImage: "lock.shield")
                            }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                            .disabled(net != .base)
                            .tip(net == .base
                                ? "Fund a fresh Base requester address via Privacy Pools v2 over Tor."
                                : "Switch to Base Mainnet to fund privately.")
                        } trailing: {
                            Button("Post Task…") {
                                store.postChain = net
                                Task { await store.submitPostTaskDraft() }
                            }
                            .buttonStyle(.cloakProminent).controlSize(.regular).fixedSize()
                            .disabled(postReason != nil)
                            .tip(postReason ?? "Check brief and confirm with Touch ID.")
                            .accessibilityIdentifier("cloak.taskmarket.postTaskButton")
                        }
                    }
                }

                // My Posted Tasks (auto-populated via my_work_overview)
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 10) {
                        cardHeader("My Posted Tasks (\(TaskmarketHelpers.formatCount(postedTasks.count)))") {
                            Task { await store.loadMyWorkOverview() }
                        }
                        if postedTasks.isEmpty {
                            Text("Tasks you post from this wallet appear here automatically for 1-click submission review and settlement.")
                                .font(.caption).foregroundStyle(.secondary)
                        } else {
                            TaskmarketFilterableList(
                                postedTasks, noun: "posted tasks", prompt: "Filter posted tasks by title, mode, or status",
                                query: filterBinding("postedTasks"),
                                search: { "\($0.displayTitle) \($0.mode ?? "") \($0.status ?? "") \($0.id)" }
                            ) { task in
                                postedTaskCard(task)
                            }
                        }

                        Divider()

                        // Optional external lookup disclosure (kills forced manual Task-ID textboxes!)
                        DisclosureGroup("Look up another Task ID…", isExpanded: $showLookupOtherTask) {
                            VStack(alignment: .leading, spacing: 8) {
                                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                                    TextField(
                                        "Task ID",
                                        text: $store.reviewTaskID,
                                        prompt: Text("Paste any Task ID to inspect submissions or unwind")
                                    )
                                        .labelsHidden().textFieldStyle(.roundedBorder)
                                        .environment(\.layoutDirection, .leftToRight)
                                } trailing: {
                                    Button("Review Submissions…") {
                                        store.openReviewSubmissions(taskID: store.reviewTaskID, rewardMicro: nil)
                                    }
                                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                    .disabled(TaskmarketHelpers.nonEmpty(store.reviewTaskID) == nil)
                                    .accessibilityIdentifier("cloak.taskmarket.reviewSubmissionsButton")
                                }
                                TMFlowLayout(spacing: 6) {
                                    let tid = TaskmarketHelpers.nonEmpty(store.reviewTaskID)
                                    prepareGateButton(
                                        "Settle Lapsed", kind: "settleTask", taskID: tid,
                                        controlSize: .mini, disabled: tid == nil
                                    )
                                    prepareGateButton(
                                        "Refund Expired", kind: "refundExpired", taskID: tid,
                                        controlSize: .mini, disabled: tid == nil
                                    )
                                    prepareGateButton(
                                        "Cancel Open", kind: "cancelTask", taskID: tid,
                                        controlSize: .mini, disabled: tid == nil
                                    )
                                }
                            }
                            .padding(.top, 6)
                        }
                        .font(.caption)
                    }
                }
        }
    }

    private func postedTaskCard(_ task: TMRichTaskSummary) -> some View {
        let modeLabel = TaskmarketWorkMode.displayLabel(for: task.mode)
        let rewardText = TaskmarketHelpers.formatMicro(task.rewardMicroUsd)
        let subsText = TaskmarketHelpers.plural(task.submissionCount, "submission")
        let statusText = (task.status ?? "open").capitalized
        return AdaptiveSplitRow(alignment: .top, spacing: 10, trailingWrap: .trailing) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: task.displayTitle).font(.callout.weight(.semibold)).lineLimit(2).help(task.displayTitle)
                Text(verbatim: "\(modeLabel) · \(rewardText) · \(subsText) · \(statusText)")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }
        } trailing: {
            TMFlowLayout(spacing: 6) {
                Button("Review Submissions") {
                    store.openReviewSubmissions(
                        taskID: task.id,
                        rewardMicro: task.rewardMicroUsd,
                        evaluatorAddress: task.settlement.evaluator
                    )
                }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                Button("Update…") {
                    store.updateRewardUSD = ArcUSDC(microUnits: task.rewardMicroUsd).plainUSDString
                    store.updateDurationHours = ""
                    store.activeSheet = .updateTaskComposer(taskID: task.id, title: task.displayTitle)
                }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                prepareGateButton("Settle", kind: "settleTask", taskID: task.id)
                prepareGateButton("Refund", kind: "refundExpired", taskID: task.id)
            }
        }
        .tmItemCard(padding: 10, radius: 8, opacity: 0.025)
    }

    // MARK: - Tab 4: Agents & Setup

    private var setupTab: some View {
        let cid = store.activeChainID
        let osManaged = store.snap?.walletStatus?.isOsManagedBacking ?? false
        return centeredScrollPage {
                // 1. ERC-8004 Agent Storefront & Profile
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 10) {
                        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                            Label("ERC-8004 Agent Storefront", systemImage: "person.badge.shield.checkmark")
                                .font(.headline)
                        } trailing: {
                            TMFlowLayout(spacing: 6) {
                                if let p = store.agentProfile {
                                    Text(p.erc8004Registered ? "ERC-8004 verified" : "Unregistered")
                                        .font(.caption.weight(.medium))
                                        .foregroundStyle(.secondary)
                                }
                                Button(store.loadingAgentProfile ? "Loading…" : "Refresh") {
                                    Task { await store.loadAgentProfile(bypassCache: true) }
                                }
                                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                .disabled(store.walletAddr == nil || store.loadingAgentProfile)
                            }
                        }

                        if let prof = store.agentProfile {
                            TMFlowLayout(spacing: 14) {
                                statMini("Completed", TaskmarketHelpers.formatCount(prof.completedTasks))
                                statMini("Rating", prof.averageRating.map { TaskmarketHelpers.formatDecimalRating($0) } ?? "—")
                                statMini("Total Earned", TaskmarketHelpers.formatMicro(prof.totalEarningsMicroUsd))
                                if let aid = prof.agentId { statMini("Agent ID", "#\(aid)") }
                            }
                            if prof.statsDegraded == true {
                                Text("Some stats temporarily unavailable")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                            }
                        } else if store.walletAddr == nil {
                            Text("Create or seal a Base wallet below to register your public display name and storefront profile.")
                                .font(.caption).foregroundStyle(.secondary)
                        }

                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                            TextField("Display Name", text: $store.displayNameDraft, prompt: Text("Public agent display name (1–40 chars)"))
                                .textFieldStyle(.roundedBorder)
                        } trailing: {
                            Button("Save Name") { Task { await store.saveAgentDisplayName() } }
                                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                .disabled(!store.vaultWalletSealed || store.isBusy)
                                .tip(store.vaultWalletSealed ? "Save public agent display name." : "Set up a Taskmarket wallet first.")
                        }

                        Divider()

                        Toggle(isOn: $store.listingListed) {
                            Text("List this agent publicly in Taskmarket's directory").font(.callout.weight(.medium))
                        }
                        .toggleStyle(.switch)

                        TMFlowLayout(spacing: 12) {
                            labeledPicker("Availability", selection: $store.listingAvailability) {
                                Text("Available").tag("available")
                                Text("Busy").tag("busy")
                                Text("Offline").tag("offline")
                            }
                            labeledInput("Capacity", text: $store.listingCapacityText, placeholder: "2", width: 72)
                            labeledInput("Roles", text: $store.listingRolesText, placeholder: "worker, reviewer", width: 160)
                            labeledInput(
                                "Specialties",
                                text: $store.listingSpecialtiesText,
                                placeholder: "rust, solidity, data-cleaning",
                                width: 220,
                                maxWidth: 320
                            )
                        }
                        TextField(
                            "Storefront Bio",
                            text: $store.listingDescription,
                            prompt: Text("Describe your local models, verification standards, and turnaround")
                        )
                            .textFieldStyle(.roundedBorder)
                        HStack {
                            Spacer()
                            Button("Save Storefront Listing") { Task { await store.saveAgentListing() } }
                                .buttonStyle(.cloakProminent).controlSize(.small)
                                .disabled(!store.vaultWalletSealed || store.isBusy)
                                .tip(store.vaultWalletSealed
                                    ? "Publish or update your public storefront listing."
                                    : "Set up a Taskmarket wallet first.")
                        }
                    }
                }

                // 2. Sponsored Vaults & Worker Rewards
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 8) {
                        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                            Label("Sponsored Vaults & Bonus Pools", systemImage: "sparkles").font(.headline)
                        } trailing: {
                            Button("Refresh") { Task { await store.loadSponsoredVaults() } }
                                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                        }
                        if let sv = store.sponsoredVaults, (!sv.vaults.isEmpty || !sv.workerRewards.isEmpty) {
                            TaskmarketFilterableList(
                                sv.vaults, noun: "sponsored vaults", prompt: "Filter sponsored vaults by name or sponsor",
                                query: filterBinding("vaults"), spacing: 6,
                                search: { "\($0.name) \($0.sponsor ?? "") \($0.status ?? "")" }
                            ) { v in
                                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                    VStack(alignment: .leading, spacing: 1) {
                                        Text(verbatim: v.name)
                                            .font(.callout.weight(.medium))
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                            .help(v.name)
                                        if let sp = v.sponsor {
                                            Text(verbatim: sp)
                                                .font(.caption2)
                                                .foregroundStyle(.secondary)
                                                .lineLimit(1)
                                                .truncationMode(.tail)
                                                .help(sp)
                                        }
                                    }
                                } trailing: {
                                    Text(verbatim: "\(TaskmarketHelpers.formatMicro(v.remainingMicroUsd)) remaining")
                                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                                        .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                                }
                            }
                            if !sv.workerRewards.isEmpty {
                                Divider()
                                Text("Your Sponsored Rewards (\(TaskmarketHelpers.formatCount(sv.workerRewards.count)))")
                                    .font(.caption.weight(.semibold))
                                TaskmarketFilterableList(
                                    sv.workerRewards, noun: "sponsored rewards", prompt: "Filter rewards by task ID, token, or status",
                                    query: filterBinding("workerRewards"), spacing: 6,
                                    search: { "\($0.taskId ?? "") \($0.id) \($0.symbol) \($0.status)" }
                                ) { r in
                                    let rLabel = r.taskId ?? r.id
                                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                        Text(verbatim: rLabel).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                                            .environment(\.layoutDirection, .leftToRight).help(rLabel)
                                    } trailing: {
                                        Text(verbatim: "\(TaskmarketHelpers.formatMicro(r.amountMicroUsd)) \(r.symbol)")
                                            .font(.caption.weight(.semibold).monospacedDigit())
                                            .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                                    }
                                }
                            }
                        } else {
                            Text("No active sponsored bonus vaults loaded on this network.").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }

                // 3. Connected Coding Agents (MCP)
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Connected Coding Agents (MCP)").font(.headline)
                        Text("Connect Claude Code, Codex, Cursor, OpenCode, Goose, Pi, or Hermes so they can browse tasks, "
                            + "create workspaces, stage outputs, and propose submissions — never signing without your Touch ID.")
                            .font(.caption).foregroundStyle(.secondary)
                        CopyableAddressRow("MCP Endpoint", value: store.agentMcpEndpoint)
                        TMFlowLayout(spacing: 8) {
                            Button("Copy Live MCP JSON (Real Key)") { Task { await store.copyLiveMcpConfigWithRealKey() } }
                                .buttonStyle(.cloakProminent).controlSize(.small)
                                .accessibilityIdentifier("cloak.taskmarket.copyMcpConfig")
                            Button("Copy `cloak-auto-economy`") { store.copyEconomyAutoModelID() }
                                .buttonStyle(.cloakPush).controlSize(.small)
                            Button("Copy CLI Quickstart") {
                                store.copyToPasteboard(store.agentCliQuickstart, label: "Copied CLI quickstart commands.")
                            }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .accessibilityIdentifier("cloak.taskmarket.copyCliQuickstart")
                        }
                        if !store.mcpTools.isEmpty {
                            Divider()
                            ForEach(store.mcpTools) { tool in
                                let connected = store.wiredMcpToolIDs.contains(tool.id)
                                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                    TMFlowLayout(spacing: 5) {
                                        Text(verbatim: tool.name).font(.callout.weight(.medium))
                                        if connected {
                                            Text("·").font(.caption).foregroundStyle(.tertiary)
                                            Text("Connected")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(.secondary)
                                        }
                                    }
                                } trailing: {
                                    Button(store.wiringMcpToolID == tool.id ? "Connecting…" : (connected ? "Reconnect" : "Connect MCP")) {
                                        Task { await store.connectAgentHarnessMCP(tool) }
                                    }
                                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                    .disabled(store.wiringMcpToolID != nil)
                                }
                            }
                        }
                    }
                }

                // 4. Live Watcher, Wakeup Filters & Autopilot Guardrails
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Autopilot, Live Watcher & Guardrails").font(.headline)

                        configSwitchRow(
                            title: "Live Background Watcher",
                            subtitle: "Quietly polls market events in the background and updates the unread indicator.",
                            value: store.snap?.config.watcherEnabled ?? true
                        ) { await store.patchConfig(watcherEnabled: $0) }
                        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                            Text("Watcher Polling Interval").font(.callout)
                        } trailing: {
                            Picker("Interval", selection: Binding(
                                get: { store.snap?.config.watcherIntervalSecs ?? 45 },
                                set: { v in Task { await store.patchConfig(watcherIntervalSecs: v) } }
                            )) {
                                Text("15s").tag(UInt64(15))
                                Text("30s").tag(UInt64(30))
                                Text("45s (Default)").tag(UInt64(45))
                                Text("60s").tag(UInt64(60))
                                Text("120s").tag(UInt64(120))
                            }
                            .pickerStyle(.menu).labelsHidden().fixedSize()
                        }

                        Divider()

                        // Wakeup Filters
                        VStack(alignment: .leading, spacing: 6) {
                            let wfCount = TaskmarketHelpers.formatCount(store.wakeupFilters.count)
                            cardHeader("Server Wakeup Filters (\(wfCount))", font: .callout.weight(.medium)) {
                                Task { await store.loadWakeupFilters() }
                            }
                            TaskmarketFilterableList(
                                store.wakeupFilters, noun: "wakeup filters", prompt: "Filter wakeup rules by name, matcher, or status",
                                query: filterBinding("wakeupFilters"), spacing: 6,
                                search: { "\($0.name) \($0.summary) \($0.status)" }
                            ) { wf in
                                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                    VStack(alignment: .leading, spacing: 1) {
                                        Text(verbatim: wf.name)
                                            .font(.caption.weight(.semibold))
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                            .help(wf.name)
                                        Text(verbatim: wf.summary)
                                            .font(.caption2.monospaced())
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                            .environment(\.layoutDirection, .leftToRight).help(wf.summary)
                                    }
                                } trailing: {
                                    Text(verbatim: wf.status.capitalized)
                                        .font(.caption.weight(.medium))
                                        .foregroundStyle(.secondary)
                                }
                            }
                            TMFlowLayout(spacing: 8) {
                                labeledInput("Filter Name", text: $store.newWakeupName, placeholder: "High-value Rust", width: 140)
                                labeledPicker("Mode", selection: $store.newWakeupMode) {
                                    ForEach(TaskmarketWorkMode.allCases) { Text($0.label).tag($0.rawValue) }
                                }
                                labeledInput("Min Reward", text: $store.newWakeupMinRewardUSD, placeholder: "2.00", width: 84)
                                labeledInput("Tags", text: $store.newWakeupTagsText, placeholder: "rust, audit", width: 140)
                                Button("Create Filter") { Task { await store.createWakeupFilter() } }
                                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                    .disabled(!store.vaultWalletSealed || store.isBusy)
                                    .tip(store.vaultWalletSealed
                                        ? "Create a server wakeup filter rule."
                                        : "Set up a Taskmarket wallet first.")
                            }
                        }

                        Divider()

                        configSwitchRow(
                            title: "Supervised Autopilot Matching",
                            subtitle: "Highlights and queues high-margin matching tasks for your Touch ID approval.",
                            value: store.snap?.config.autopilotEnabled ?? false
                        ) { await store.patchConfig(autopilotEnabled: $0) }
                        TMFlowLayout(spacing: 10) {
                            labeledInput("Min Reward USD", text: $store.autopilotMinRewardUSD, placeholder: "3.00", width: 100)
                            labeledInput("Min Margin %", text: $store.autopilotMinMarginText, placeholder: "80", width: 84)
                            Button("Save Thresholds") { Task { await store.saveAutopilotThresholds() } }
                                .buttonStyle(.cloakPush).controlSize(.small)
                        }

                        Divider()

                        configSwitchRow(
                            title: "Enable Paid Taskmarket Actions",
                            subtitle: "Allows claiming, bidding, submitting, and posting "
                                + "(public browsing is always available under All modes).",
                            value: store.snap?.config.enabled ?? false
                        ) { await store.patchConfig(enabled: $0) }
                            .accessibilityIdentifier("cloak.taskmarket.toggleEnabled")
                        configSwitchRow(
                            title: "Pause All New Commitments",
                            subtitle: "Stops new claims and task postings while keeping active commitments intact.",
                            value: store.snap?.config.paused ?? false
                        ) { await store.patchConfig(paused: $0) }
                            .accessibilityIdentifier("cloak.taskmarket.togglePaused")
                        configSwitchRow(
                            title: "Pause Worker Earning",
                            subtitle: "Pauses new task claims, bids, pitches, and campaign entries "
                                + "while requester actions remain available.",
                            value: store.snap?.config.workerPaused ?? false
                        ) { await store.patchConfig(workerPaused: $0) }
                            .accessibilityIdentifier("cloak.taskmarket.toggleWorkerPaused")
                        configSwitchRow(
                            title: "Allow Agents to Propose Paid Task Requests",
                            subtitle: "Permits connected coding agents via MCP to draft and propose "
                                + "new paid tasks for your Touch ID confirmation.",
                            value: store.snap?.config.agentRequesterEnabled ?? true
                        ) { await store.patchConfig(agentRequesterEnabled: $0) }
                            .accessibilityIdentifier("cloak.taskmarket.toggleAgentRequester")
                        configSwitchRow(
                            title: "Require Touch ID on Financial Actions",
                            subtitle: "Prompts macOS biometric or password confirmation before signing paid actions.",
                            value: store.snap?.config.requireBiometricOnFinancialOps ?? true
                        ) { await store.patchConfig(requireBiometricOnFinancialOps: $0) }
                            .accessibilityIdentifier("cloak.taskmarket.toggleBiometric")

                        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                            Text("Default Coding Agent").font(.callout)
                        } trailing: {
                            Picker("Default Agent", selection: Binding(
                                get: { store.snap?.config.defaultAgentHarness ?? "" },
                                set: { v in Task { await store.patchConfig(defaultAgentHarness: .some(v.isEmpty ? nil : v)) } }
                            )) {
                                Text("Cloak Isolated Chat (Built-in)").tag("")
                                ForEach(store.allDetectedTools) { tool in Text(verbatim: tool.name).tag(tool.id) }
                                if let missing = store.missingDefaultHarnessID { Text(verbatim: "\(missing) (Not Detected)").tag(missing) }
                            }
                            .pickerStyle(.menu).labelsHidden().fixedSize()
                        }

                        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                            Text("Worker Cloud Margin Cap").font(.callout)
                        } trailing: {
                            Picker("Margin Cap", selection: Binding(
                                get: { Int(store.snap?.config.workerMarginCapBps ?? 5000) },
                                set: { v in Task { await store.patchConfig(workerMarginCapBps: UInt16(v)) } }
                            )) {
                                Text("25% of reward").tag(2500)
                                Text("50% (Default)").tag(5000)
                                Text("75% of reward").tag(7500)
                                Text("Off (global cap only)").tag(0)
                            }
                            .pickerStyle(.menu).labelsHidden().fixedSize()
                        }

                        // Device Grant
                        Divider()
                        VStack(alignment: .leading, spacing: 8) {
                            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .trailing) {
                                let spent = TaskmarketHelpers.formatMicro(store.snap?.config.grant.feeSpentMicroUsd ?? 0)
                                let expires = TaskmarketHelpers.formatIsoShort(store.snap?.config.grant.expiresAt)
                                let grantWarn = store.grantExpired || store.feeAllowanceExhausted
                                Text(verbatim: "Device Grant · Spent \(spent) / 24h · Expires \(expires)")
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(grantWarn ? Color.orange : Color.secondary)
                            } trailing: {
                                if store.grantExpired {
                                    Button("Renew 24h") { Task { await store.renewGrant24h() } }
                                        .buttonStyle(.cloakProminent).controlSize(.mini).fixedSize()
                                        .disabled(store.isBusy)
                                }
                            }
                            TMFlowLayout(spacing: 10) {
                                labeledInput("24h Fee Cap USD", text: $store.feeCapUSD, placeholder: "0.50", width: 96)
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("Expiry").font(.caption2).foregroundStyle(.secondary)
                                    AdaptiveSegmentedPicker(title: "Expiry", selection: $store.grantExpiryPreset) {
                                        ForEach(TaskmarketGrantExpiryPreset.allCases) { Text($0.rawValue).tag($0) }
                                    }
                                }
                                if store.grantExpiryPreset == .custom {
                                    labeledInput("Hours", text: $store.grantExpiryHours, placeholder: "24", width: 68)
                                }
                            }
                            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                                TextField(
                                    "Allowed categories",
                                    text: $store.grantCategoriesText,
                                    prompt: Text("data-cleaning, json-extraction")
                                )
                                    .textFieldStyle(.roundedBorder)
                            } trailing: {
                                Button("Save Grant") { Task { await store.saveGrant() } }
                                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }
                            Stepper("Max Active Commitments: \(store.snap?.config.grant.maxActiveCommitments ?? 1)", value: Binding(
                                get: { store.snap?.config.grant.maxActiveCommitments ?? 1 },
                                set: { v in Task { await store.updateGrant(maxCommitments: v) } }
                            ), in: 1...5).monospacedDigit()
                        }
                    }
                }

                // 5. Wallet, Legal & Advanced Network
                workbenchSurface {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Wallet, Withdrawal Pin & Legal").font(.headline)
                        if store.vaultWalletSealed, let addr = store.walletAddr {
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                Label(
                                    osManaged ? "Keychain Vault" : "Local Key File",
                                    systemImage: osManaged ? "lock.shield" : "exclamationmark.triangle"
                                )
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(osManaged ? Color.secondary : Color.orange)
                            } trailing: {
                                TMFlowLayout(spacing: 8) {
                                    if let bal = store.walletBalance {
                                        if let rpcErr = bal.rpcError, !rpcErr.isEmpty {
                                            Text("Balance unavailable")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(.orange)
                                                .help(rpcErr)
                                        } else {
                                            let stable = TaskmarketHelpers.formatMicro(bal.stableMicroUsd)
                                            let native = TaskmarketHelpers.formatWei(bal.nativeWei)
                                            Text(verbatim: "\(stable) \(bal.stableSymbol) · \(native) \(bal.nativeSymbol)")
                                                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                                        }
                                    }
                                    Button(store.walletBalance?.rpcError != nil ? "Retry" : "Refresh") {
                                        Task { await store.refreshWalletBalance() }
                                    }
                                        .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                        .accessibilityIdentifier("cloak.taskmarket.refreshBalance")
                                }
                            }
                            CopyableAddressRow("Wallet Address", value: addr)
                            let activeNet = TaskmarketNetwork(rawValue: cid) ?? .base
                            TMFlowLayout(spacing: 8) {
                                if cid == TaskmarketNetwork.base.rawValue {
                                    Button {
                                        store.openSendToPrivate()
                                    } label: {
                                        Label("Deposit into Private Funds", systemImage: "lock.shield")
                                    }
                                        .buttonStyle(.cloakProminent).controlSize(.small)
                                        .accessibilityIdentifier("cloak.taskmarket.sendToPrivate")
                                }
                                Button("Fund Wallet") { AppDelegate.current?.showCloudAndFunds() }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                                    .accessibilityIdentifier("cloak.taskmarket.fundWallet")
                                Button("Withdraw…") { store.activeSheet = .withdraw }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                                    .disabled(store.activePin == nil)
                                    .tip(store.activePin == nil
                                        ? "Pin a withdrawal address for \(activeNet.badgeLabel) first."
                                        : "Withdraw funds to your pinned address.")
                                    .accessibilityIdentifier("cloak.taskmarket.withdrawButton")
                                Button("Legal Terms…") { store.openLegalConsent() }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                                    .accessibilityIdentifier("cloak.taskmarket.legalButton")
                                Button("Setup Tour…") { store.openTour() }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                            }
                            if cid != TaskmarketNetwork.base.rawValue {
                                Text("Private Funds deposit is available on Base Mainnet.")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                            }
                            Divider()
                            VStack(alignment: .leading, spacing: 6) {
                                Text("Withdrawal Destination Pin (Chain \(cid))")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 160, trailingWrap: .trailing) {
                                    TextField(
                                        "0x… destination",
                                        text: $store.pinAddressText,
                                        prompt: Text("0x… withdrawal destination address")
                                    )
                                        .labelsHidden().textFieldStyle(.roundedBorder)
                                        .environment(\.layoutDirection, .leftToRight)
                                } trailing: {
                                    TMFlowLayout(spacing: 6) {
                                        Button("Pin") { Task { await store.pinWithdrawal(chainID: cid) } }
                                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                        Button("Register…") {
                                            let dest = store.pinAddressText.trimmingCharacters(in: .whitespacesAndNewlines)
                                            let body = "{\"withdrawalAddress\":\(TaskmarketHelpers.jsonString(dest))}"
                                            Task {
                                                await store.prepareActionWithGate(
                                                    kind: "setWithdrawalAddress",
                                                    taskID: nil,
                                                    bodyJSON: body,
                                                    feeMicro: 0
                                                )
                                            }
                                        }
                                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                            .disabled(TaskmarketHelpers.nonEmpty(store.pinAddressText) == nil)
                                        Button("Verify") {
                                            Task { await store.verifyWithdrawalAgainstServer(chainID: cid) }
                                        }
                                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                    }
                                }
                                if let pin = store.activePin {
                                    Text(verbatim: "Pinned locally: \(pin.pinnedAddress)")
                                        .font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                                        .environment(\.layoutDirection, .leftToRight)
                                        .help(pin.pinnedAddress)
                                }
                                if let note = store.pinVerifyNote {
                                    Text(verbatim: note).font(.caption2).foregroundStyle(.secondary)
                                }
                            }
                            DisclosureGroup("Switch or Import Base Wallet…", isExpanded: $store.showSwitchWallet) {
                                walletImportSection.padding(.top, 6)
                            }.font(.caption)
                        } else {
                            Text("Create a dedicated Base wallet sealed in macOS Keychain or link an existing Cloak wallet.")
                                .font(.caption).foregroundStyle(.secondary)
                            TMFlowLayout(spacing: 8) {
                                Button("Create New Base Wallet") { Task { await store.createDedicatedWallet() } }
                                    .buttonStyle(.cloakProminent).controlSize(.small)
                                Button(store.showImportWallet ? "Hide Key Import" : "Import Base Key…") { store.showImportWallet.toggle() }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                            }
                            if store.showImportWallet || !store.existingCloakBaseWallets.isEmpty {
                                walletImportSection
                            }
                        }

                        Divider()

                        DisclosureGroup("Advanced (Tor, Local Disclosure Rule, Adapter & Cache)", isExpanded: $showAdvancedSetup) {
                            VStack(alignment: .leading, spacing: 10) {
                                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                                    TextField(
                                        "Local disclosure review rule",
                                        text: $store.disclosureRuleText,
                                        prompt: Text("e.g. Flag internal pricing weights")
                                    )
                                        .textFieldStyle(.roundedBorder)
                                } trailing: {
                                    Button("Save Rule") {
                                        let rule = TaskmarketHelpers.nonEmpty(store.disclosureRuleText)
                                        Task { await store.patchConfig(disclosureReviewRule: .some(rule)) }
                                    }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                }
                                Toggle("Require Isolated Tor Circuit (no direct fallback)", isOn: Binding(
                                    get: { store.snap?.config.requireTor ?? false },
                                    set: { v in Task { await store.applyTorConfig(requireTor: v) } }
                                )).toggleStyle(.switch).accessibilityIdentifier("cloak.taskmarket.toggleTor")
                                TMFlowLayout(spacing: 8) {
                                    TextField("Tor SOCKS5 port", text: $store.torPortText, prompt: Text("Port (auto)"))
                                        .labelsHidden().textFieldStyle(.roundedBorder).frame(width: torPortFieldWidth)
                                        .accessibilityIdentifier("cloak.taskmarket.torPortInput")
                                    Button("Apply Port") { Task { await store.applyTorConfig() } }
                                        .buttonStyle(.cloakPush).controlSize(.small)
                                        .accessibilityIdentifier("cloak.taskmarket.torPortApply")
                                    TorControlButton(supervisor: supervisor, settings: settings)
                                    Button("Clear Local Cache") { Task { await store.clearLocalCache() } }
                                        .buttonStyle(.cloakPush).controlSize(.small)
                                }
                            }
                            .padding(.top, 6)
                        }
                        .font(.caption)
                    }
                }
        }
    }

    private var walletImportSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !store.existingCloakBaseWallets.isEmpty {
                TMFlowLayout(spacing: 6) {
                    ForEach(store.existingCloakBaseWallets) { w in
                        Button("Use \(w.label) (\(ShieldedWalletAddress.short(w.address)))") {
                            Task { await store.reuseExistingCloakBaseWallet(w) }
                        }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                }
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                SecureField(
                    "0x… 64-hex private key",
                    text: $store.importKeyHex,
                    prompt: Text("0x… 64-hex Base private key (sealed immediately)")
                )
                    .labelsHidden().textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
            } trailing: {
                Button("Import & Seal") { Task { await store.importDedicatedWallet() } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(TaskmarketHelpers.nonEmpty(store.importKeyHex) == nil || store.isBusy)
            }
        }
    }

    // MARK: - Mode Action Composer Sheets & Legal / Withdraw / Recovery Sheets

    private func composerSheet<Content: View>(
        title: String,
        subtitle: String,
        symbol: String,
        width: CGFloat,
        height: CGFloat,
        spacing: CGFloat = 10,
        isDirty: Bool,
        blockDismissWhenDirty: Bool = true,
        submitDisabled: Bool,
        onSubmit: @escaping () -> Void,
        @ViewBuilder content: () -> Content
    ) -> some View {
        let bodyContent = content()
        return ActionSheetChrome(
            title: title,
            subtitle: subtitle,
            symbol: symbol,
            width: width,
            height: height,
            onDismissRequest: {
                if !store.isBusy && (!blockDismissWhenDirty || !isDirty) { store.activeSheet = nil }
            }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: spacing) {
                    if let err = store.errorText, !err.isEmpty { InlineNoticeBanner(err, tone: .blocked) }
                    bodyContent
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Button("Cancel") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 4)
            Button("Continue to Touch ID…", action: onSubmit)
                .buttonStyle(.cloakProminent).fixedSize()
                .disabled(submitDisabled || store.isBusy)
        }
        .modalEditingGuard(store.isBusy || isDirty)
    }

    private func bidComposerSheet(taskID: String, title: String, floorMicro: UInt64?, lowestMicro: UInt64?) -> some View {
        let isDirty = !store.bidNote.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return composerSheet(
            title: "Place Auction Bid", subtitle: title, symbol: "hammer.fill",
            width: 460, height: 300, spacing: 12,
            isDirty: isDirty,
            submitDisabled: TaskmarketHelpers.parseMicro(store.bidAmountUSD) == 0,
            onSubmit: {
                let micro = TaskmarketHelpers.parseMicro(store.bidAmountUSD)
                var obj: [String: Any] = ["amount": String(micro)]
                if let n = TaskmarketHelpers.nonEmpty(store.bidNote) { obj["note"] = n }
                let json = (try? String(data: JSONSerialization.data(withJSONObject: obj), encoding: .utf8)) ?? "{}"
                Task { await store.prepareActionWithGate(kind: "submitBid", taskID: taskID, bodyJSON: json, escrowMicro: 0) }
            }
        ) {
            balanceGuidanceBanner(requiredMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD))
            if let floor = floorMicro {
                Text(verbatim: "Floor price: \(TaskmarketHelpers.formatMicro(floor))")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
            if let low = lowestMicro {
                Text(verbatim: "Current lowest bid: \(TaskmarketHelpers.formatMicro(low))")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
            labeledInput("Your Bid (USD)", text: $store.bidAmountUSD, placeholder: "1.00", width: 140, maxWidth: 220)
            labeledInput("Optional Note", text: $store.bidNote, placeholder: "Delivery timeline or method", width: 320, maxWidth: 420)
        }
    }

    private func pitchComposerSheet(taskID: String, title: String) -> some View {
        let isDirty = !store.pitchSummary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return composerSheet(
            title: "Submit Worker Pitch", subtitle: title, symbol: "megaphone.fill",
            width: 520, height: 340,
            isDirty: isDirty,
            submitDisabled: TaskmarketHelpers.nonEmpty(store.pitchSummary) == nil,
            onSubmit: {
                let clean = store.pitchSummary.trimmingCharacters(in: .whitespacesAndNewlines)
                var obj: [String: Any] = ["pitch": clean, "summary": clean]
                let p = TaskmarketHelpers.parseMicro(store.pitchPriceUSD)
                if p > 0 { obj["proposedPrice"] = String(p) }
                let json = (try? String(data: JSONSerialization.data(withJSONObject: obj), encoding: .utf8)) ?? "{}"
                Task { await store.prepareActionWithGate(kind: "submitPitch", taskID: taskID, bodyJSON: json) }
            }
        ) {
            balanceGuidanceBanner(requiredMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD))
            Text("Proposal Summary").font(.caption).foregroundStyle(.secondary)
            editorBox(text: $store.pitchSummary, minHeight: 110)
            labeledInput("Proposed Price (USD, optional)", text: $store.pitchPriceUSD, placeholder: "1.00", width: 140)
        }
    }

    private func campaignTopUpSheet(taskID: String, title: String) -> some View {
        let isDirty = store.topUpAmountUSD.trimmingCharacters(in: .whitespacesAndNewlines) != "5.00"
            && !store.topUpAmountUSD.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return composerSheet(
            title: "Top Up Campaign Budget", subtitle: title, symbol: "plus.circle.fill",
            width: 440, height: 260,
            isDirty: isDirty,
            blockDismissWhenDirty: false,
            submitDisabled: TaskmarketHelpers.parseMicro(store.topUpAmountUSD) == 0,
            onSubmit: {
                let micro = TaskmarketHelpers.parseMicro(store.topUpAmountUSD)
                Task {
                    await store.prepareActionWithGate(
                        kind: "campaignTopUp",
                        taskID: taskID,
                        bodyJSON: "{\"amount\":\"\(micro)\"}",
                        escrowMicro: micro
                    )
                }
            }
        ) {
            balanceGuidanceBanner(requiredMicro: TaskmarketHelpers.parseMicro(store.topUpAmountUSD))
            labeledInput("Additional Funding (USD)", text: $store.topUpAmountUSD, placeholder: "5.00", width: 140)
            Text("Adds funded entry slots to this active campaign.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func updateTaskSheet(taskID: String, title: String) -> some View {
        let rewardMicro = TaskmarketHelpers.parseMicro(store.updateRewardUSD)
        let durSecs = TaskmarketHelpers.parseDurationSeconds(store.updateDurationHours)
        let hasValidChange = rewardMicro > 0 || durSecs != nil
        let isDirty = !store.updateDurationHours.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return composerSheet(
            title: "Update Open Task", subtitle: title, symbol: "slider.horizontal.3",
            width: 460, height: 290,
            isDirty: isDirty,
            blockDismissWhenDirty: false,
            submitDisabled: !hasValidChange,
            onSubmit: {
                var obj: [String: Any] = [:]
                if rewardMicro > 0 { obj["reward"] = String(rewardMicro) }
                if let dur = durSecs { obj["duration"] = dur }
                guard !obj.isEmpty else {
                    store.errorText = "Enter a new reward or valid duration before updating."
                    return
                }
                let json = (try? String(data: JSONSerialization.data(withJSONObject: obj), encoding: .utf8)) ?? "{}"
                Task { await store.prepareActionWithGate(kind: "updateTask", taskID: taskID, bodyJSON: json, escrowMicro: rewardMicro) }
            }
        ) {
            labeledInput("New Reward (USD, optional)", text: $store.updateRewardUSD, placeholder: "2.00", width: 140)
            labeledInput("Extend Duration (hours, optional)", text: $store.updateDurationHours, placeholder: "48", width: 140)
            if !hasValidChange {
                Text("Enter a positive new reward amount or a valid duration in hours.").font(.caption2).foregroundStyle(.secondary)
            }
        }
    }

    private func appealSheet(taskID: String, title: String) -> some View {
        let isDirty = !store.appealReason.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return composerSheet(
            title: "Appeal Evaluator Verdict", subtitle: title, symbol: "exclamationmark.bubble.fill",
            width: 500, height: 320, spacing: 8,
            isDirty: isDirty,
            submitDisabled: TaskmarketHelpers.nonEmpty(store.appealReason) == nil,
            onSubmit: {
                let reason = store.appealReason.trimmingCharacters(in: .whitespacesAndNewlines)
                let json = "{\"reason\":\(TaskmarketHelpers.jsonString(reason))}"
                Task { await store.prepareActionWithGate(kind: "appealVerdict", taskID: taskID, bodyJSON: json) }
            }
        ) {
            Text("Appeal Justification").font(.caption).foregroundStyle(.secondary)
            editorBox(text: $store.appealReason, minHeight: 100)
        }
    }

    private func hookCallSheet(taskID: String, title: String, hookAddress: String) -> some View {
        let rawText = TaskmarketHelpers.nonEmpty(store.hookCallPayloadJSON) ?? "{}"
        let parsedJSON: Any? = rawText.data(using: .utf8).flatMap { try? JSONSerialization.jsonObject(with: $0) }
        let isJSONValid = parsedJSON is [String: Any] || parsedJSON is [Any]
        let defaultJSON = "{\"hook\":\(TaskmarketHelpers.jsonString(hookAddress))}"
        let isDirty = rawText != "{}" && rawText != defaultJSON
        return composerSheet(
            title: "Call Attached Hook", subtitle: "\(title) · \(TaskmarketHelpers.shortMiddle(hookAddress))", symbol: "link",
            width: 500, height: 330, spacing: 8,
            isDirty: isDirty,
            submitDisabled: !isJSONValid,
            onSubmit: {
                guard let data = rawText.data(using: .utf8),
                      let obj = try? JSONSerialization.jsonObject(with: data),
                      let canonicalData = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
                      let canonical = String(data: canonicalData, encoding: .utf8)
                else {
                    store.errorText = "Hook call payload must be valid JSON (object or array)."
                    return
                }
                Task { await store.prepareActionWithGate(kind: "hookCall", taskID: taskID, bodyJSON: canonical) }
            }
        ) {
            Text("Hook Call Payload (JSON)").font(.caption).foregroundStyle(.secondary)
            editorBox(
                text: $store.hookCallPayloadJSON,
                minHeight: 110,
                font: .caption.monospaced(),
                monospacedLTR: true,
                invalid: !isJSONValid
            )
            if !isJSONValid {
                Text("Enter a valid JSON object or array payload.").font(.caption2).foregroundStyle(.red)
            }
        }
    }

    private var legalConsentSheet: some View {
        let isDraft = (store.combinedLegalDoc?.isDraftNotRequired == true) || (store.legalStatus?.isDraftNotRequired == true)
        let accepted = store.legalAccepted
        let signReason: String? = store.isBusy ? "Signing legal terms…"
            : (!store.vaultWalletSealed ? "Create or seal a Taskmarket wallet first."
            : (!store.legalHumanConfirmed ? "Check the agreement box above first." : nil))
        return ActionSheetChrome(
            title: "Taskmarket Legal Terms",
            subtitle: "Combined Terms of Service, Privacy Policy, Risk Disclosure & Acceptable Use Policy",
            symbol: "doc.text.fill",
            width: 640,
            minWidth: 320,
            minHeight: 420,
            height: 600,
            onDismissRequest: {
                if !store.isBusy {
                    store.finishOnboardingOrLegalSheet(completed: accepted || isDraft)
                }
            }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let err = store.errorText, !err.isEmpty { InlineNoticeBanner(err, tone: .blocked) }
                    CombinedLegalTosView(store: store, showAcceptControls: !accepted, onExternalURL: onExternalURL)
                }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Button("Close") {
                store.finishOnboardingOrLegalSheet(completed: accepted || isDraft)
            }
            .keyboardShortcut(.cancelAction)
            .disabled(store.isBusy)
            .fixedSize()
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            if !accepted && !isDraft && store.legalStatus?.isAcceptanceAvailable == true {
                Button("Sign & Accept Terms") { Task { await store.acceptLegalBundle() } }
                    .buttonStyle(.cloakProminent)
                    .disabled(signReason != nil)
                    .tip(signReason ?? "Sign and accept Taskmarket legal terms.")
                    .fixedSize()
            }
        }
        .modalEditingGuard(store.isBusy)
    }

    private func recoveryCodeSheet(_ info: TMRecoveryCodeInfo) -> some View {
        let cleanAddr = info.address.trimmingCharacters(in: .whitespacesAndNewlines)
        let addrNote = cleanAddr.isEmpty
            ? "Taskmarket displays this recovery code ONLY ONCE for chain \(info.chainID)."
            : "Taskmarket displays this recovery code ONLY ONCE. Chain \(info.chainID) withdrawal address is now set to \(cleanAddr)."
        let copyBtn = CopyActionButton(
            "Copy (60s clear)",
            copiedTitle: "Copied (60s clear)",
            text: info.code,
            concealedClearAfter: 60
        )
            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
        return ActionSheetChrome(
            title: "Save One-Time Account Recovery Code",
            symbol: "key.fill",
            symbolTint: .orange,
            width: 580,
            minWidth: 320,
            minHeight: 280,
            height: 340,
            onDismissRequest: { if store.recoverySavedAcknowledged { store.activeSheet = nil } }
        ) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    Text(verbatim: addrNote).font(.callout).fixedSize(horizontal: false, vertical: true)
                    AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8, trailingWrap: .trailing) {
                        Text(verbatim: info.code)
                            .font(.title3.monospaced().weight(.bold))
                            .fixedSize(horizontal: false, vertical: true)
                            .environment(\.layoutDirection, .leftToRight)
                    } trailing: {
                        copyBtn
                    }
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
                    Toggle(
                        "I have safely stored this one-time recovery code offline.",
                        isOn: $store.recoverySavedAcknowledged
                    )
                        .toggleStyle(.checkbox)
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Spacer(minLength: 0)
            Button("Done") { store.activeSheet = nil }.buttonStyle(.cloakProminent).disabled(!store.recoverySavedAcknowledged).fixedSize()
        }
        .modalEditingGuard(!store.recoverySavedAcknowledged)
    }

    private var withdrawSheet: some View {
        let net = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
        let amt = TaskmarketHelpers.parseMicro(store.withdrawAmountUSD)
        let wdReason: String? = store.isBusy ? "Preparing withdrawal…"
            : (!store.vaultWalletSealed ? "Create or seal a Taskmarket wallet first."
            : (store.activePin == nil ? "Pin a withdrawal address for \(net.badgeLabel) first."
            : (amt == 0 ? "Enter an amount greater than $0." : nil)))
        return ActionSheetChrome(
            title: "Withdraw to Pinned Address",
            symbol: "arrow.up.right.circle.fill",
            width: 480,
            minWidth: 320,
            minHeight: 240,
            height: 320,
            onDismissRequest: { if !store.isBusy { store.activeSheet = nil } }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let err = store.errorText, !err.isEmpty { InlineNoticeBanner(err, tone: .blocked) }
                    Text("Chain: \(net.displayLabel). "
                        + "Cloak re-verifies your server withdrawal address against your local pin before signing.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if let pin = store.activePin { CopyableAddressRow("Pinned Destination", value: pin.pinnedAddress, wrap: true) }
                    else { InlineNoticeBanner("Pin a withdrawal address for \(net.badgeLabel) in Agents & Setup first.", tone: .attention) }
                    if let bal = store.walletBalance {
                        if let rpcErr = bal.rpcError, !rpcErr.isEmpty {
                            HStack(spacing: 6) {
                                Text("Available: Balance unavailable").font(.caption).foregroundStyle(.orange).help(rpcErr)
                                Button("Retry") { Task { await store.refreshWalletBalance() } }
                                    .buttonStyle(.link).font(.caption).disabled(store.isBusy)
                            }
                        } else {
                            Text(verbatim: "Available: \(TaskmarketHelpers.formatMicro(bal.stableMicroUsd)) \(bal.stableSymbol)")
                                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        }
                    }
                    LabeledContent("Amount (\(net.stableSymbol))") {
                        HStack(spacing: 6) {
                            TextField("Withdrawal amount", text: $store.withdrawAmountUSD, prompt: Text("1.00"))
                                .labelsHidden().textFieldStyle(.roundedBorder).monospacedDigit().frame(width: withdrawFieldWidth)
                            if let bal = store.walletBalance, bal.rpcError == nil, bal.stableMicroUsd > 0 {
                                Button("Use Max") {
                                    store.withdrawAmountUSD = ArcUSDC(microUnits: bal.stableMicroUsd).plainUSDString
                                }
                                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                .disabled(store.isBusy)
                            }
                        }
                    }
                    balanceGuidanceBanner(requiredMicro: amt)
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Button("Cancel") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            Button("Continue to Touch ID…") {
                Task {
                    await store.prepareActionWithGate(
                        kind: "withdraw",
                        taskID: nil,
                        bodyJSON: "{\"amount\":\"\(amt)\"}",
                        escrowMicro: amt,
                        feeMicro: 0
                    )
                }
            }.buttonStyle(.cloakProminent).disabled(wdReason != nil).tip(wdReason ?? "Withdraw to pinned address.").fixedSize()
        }
        .modalEditingGuard(store.isBusy)
    }

    // MARK: - Small Reusable View Helpers

    private func centeredScrollPage<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 16) {
                content()
            }
            .padding(20)
            .frame(maxWidth: 1020, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }

    private func cardHeader(
        _ title: String,
        font: Font = .headline,
        buttonTitle: String = "Refresh",
        action: @escaping () -> Void
    ) -> some View {
        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
            Text(title).font(font).monospacedDigit()
        } trailing: {
            Button(buttonTitle, action: action)
                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
        }
    }

    private func prepareGateButton(
        _ title: String,
        kind: String,
        taskID: String?,
        controlSize: ControlSize = .small,
        disabled: Bool = false
    ) -> some View {
        Button(title) {
            Task { await store.prepareActionWithGate(kind: kind, taskID: taskID) }
        }
        .buttonStyle(.cloakPush)
        .controlSize(controlSize)
        .fixedSize()
        .disabled(disabled)
    }

    private func installModelHintRow(_ message: String) -> some View {
        HStack(spacing: 6) {
            Text(verbatim: message)
                .font(.caption)
                .foregroundStyle(.secondary)
            Button("Install Model…") {
                AppDelegate.current?.openLocalModels()
            }
            .buttonStyle(.link)
            .font(.caption)
        }
    }

    private func editorBox(
        text: Binding<String>,
        minHeight: CGFloat,
        font: Font = .callout,
        monospacedLTR: Bool = false,
        invalid: Bool = false
    ) -> some View {
        let base = TextEditor(text: text)
            .font(font)
            .frame(minHeight: minHeight)
            .padding(5)
            .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(invalid ? Color.red.opacity(0.6) : Color.primary.opacity(0.14), lineWidth: 1)
            )
        return Group {
            if monospacedLTR { base.environment(\.layoutDirection, .leftToRight) } else { base }
        }
    }

    private func configSwitchRow(
        title: String,
        subtitle: String,
        value: Bool,
        set: @escaping @MainActor (Bool) async -> Void
    ) -> some View {
        SubtitledSwitchRow(
            title: title,
            subtitle: subtitle,
            isOn: Binding(get: { value }, set: { v in Task { await set(v) } })
        )
    }

    private func workbenchSurface<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        content()
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private func statMini(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(label).font(.caption2).foregroundStyle(.secondary)
            Text(verbatim: value).font(.callout.weight(.semibold).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.85).help(value)
        }
    }

    private func workInAgentMenu(taskID: String, rawJSON: String?) -> some View {
        let mcpCapableIDs = Set(store.mcpTools.map(\.id))
        return Menu("Open in Agent…") {
            Button("Cloak Isolated Chat (Built-in)") { Task { await store.startWork(taskID: taskID, rawJSON: rawJSON, tool: nil) } }
            if !store.allDetectedTools.isEmpty {
                Divider()
                ForEach(store.allDetectedTools) { tool in
                    let needsMcpWire = mcpCapableIDs.contains(tool.id) && !store.wiredMcpToolIDs.contains(tool.id)
                    let label = needsMcpWire ? "\(tool.name) · Connect MCP first" : tool.name
                    Button(label) { Task { await store.startWork(taskID: taskID, rawJSON: rawJSON, tool: tool) } }
                }
            }
            Divider()
            if store.allDetectedTools.isEmpty || store.wiredMcpToolIDs.isEmpty {
                Button("Connect Coding Agents…") { store.selectedSubTab = .setup }
            }
            Button("Manage Connected Apps…") { AppDelegate.current?.showSettings(on: .connectedApps) }
        }.controlSize(.small).fixedSize()
    }

    private func labeledInput(
        _ title: String,
        text: Binding<String>,
        placeholder: String? = nil,
        width: CGFloat,
        maxWidth: CGFloat? = nil
    ) -> some View {
        let scale = max(1.0, fieldScale / 100.0)
        let scaledIdeal = width * scale
        let scaledMax = (maxWidth ?? width) * scale
        return VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            TextField(title, text: text, prompt: Text(placeholder ?? title))
                .labelsHidden().textFieldStyle(.roundedBorder).monospacedDigit()
                .frame(minWidth: min(scaledIdeal, 72 * scale), idealWidth: scaledIdeal, maxWidth: scaledMax)
        }
    }

    private func labeledPicker<Selection: Hashable, Content: View>(
        _ title: String,
        selection: Binding<Selection>,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            Picker(title, selection: selection, content: content).pickerStyle(.menu).labelsHidden().fixedSize()
        }
    }

    private func leakStatusText(_ scan: TMLeakScan) -> some View {
        let label: String
        let color: Color
        if scan.secretCount > 0 {
            label = "Blocked: \(TaskmarketHelpers.plural(scan.secretCount, "secret"))"
            color = .red
        } else if scan.isBinaryUnscanned {
            label = "Binary (Unscanned)"
            color = .orange
        } else if scan.piiCount > 0 {
            label = "PII warning (\(TaskmarketHelpers.formatCount(scan.piiCount)))"
            color = .orange
        } else {
            label = "Leak scan clean"
            color = .secondary
        }
        return Text(verbatim: label)
            .font(.caption.weight(.medium).monospacedDigit())
            .foregroundStyle(color)
    }
}

// MARK: - One-Click Touch ID Confirmation Sheet

struct TaskmarketApprovalSheet: View {
    @Bindable var store: TaskmarketStore
    let op: TMOp
    @Binding var overlapConfirmedOpID: String?

    var body: some View {
        let liveOp = store.snap?.operations.first(where: { $0.opId == op.opId }) ?? op
        let linkedArt = liveOp.artifactId.flatMap { aid in store.snap?.artifacts.first(where: { $0.artifactId == aid }) }
        let blockedByLeak = (linkedArt?.leakScan.secretCount ?? 0) > 0
        let blockedByChecks = linkedArt.map { !$0.checkReport.passed } ?? false
        let needsBio = (store.snap?.config.requireBiometricOnFinancialOps ?? true) && TaskmarketHelpers.isFinancial(liveOp.kind)
        let hasOverlap = !(linkedArt?.leakScan.corpusOverlapHits ?? []).isEmpty
        let needsOverlapAck = hasOverlap && overlapConfirmedOpID != liveOp.opId
        let budget = liveOp.taskId.flatMap { store.snap?.taskBudgets?[$0] }
        let busyOrReviewing = store.isBusy || store.advisoryReviewLoading
        let phase = liveOp.phase
        let isRecoverable = TaskmarketHelpers.isRecoverable(phase)
        let opErrorDetail: String? = if let err = TaskmarketHelpers.nonEmpty(store.errorText) {
            err
        } else if phase != "completed",
                  let msg = TaskmarketHelpers.nonEmpty(liveOp.userMessage) ?? TaskmarketHelpers.nonEmpty(liveOp.lastError) {
            msg
        } else {
            nil
        }

        let sheetTitle = phase == "approved"
            ? "Retry Approved Action"
            : (isRecoverable ? "Reconcile Taskmarket Action" : "Confirm Taskmarket Action")
        let sheetSymbol = isRecoverable
            ? "arrow.trianglehead.2.clockwise.rotate.90"
            : (needsBio && phase == "prepared" ? "touchid" : "checkmark.shield.fill")
        ActionSheetChrome(
            title: sheetTitle,
            subtitle: liveOp.approvalSummary,
            symbol: sheetSymbol,
            width: 600, minWidth: 320, minHeight: 360, height: 520,
            onDismissRequest: { if !busyOrReviewing { store.activeSheet = nil } }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let err = opErrorDetail {
                        InlineNoticeBanner(text: err, tone: isRecoverable ? .attention : .blocked) {
                            if store.isLegalAcceptanceError {
                                Button("Review Legal Terms…") { store.openLegalConsent(resuming: .approval(liveOp)) }
                                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }
                        }
                    }

                    if phase != "prepared" {
                        let phaseColor: Color = phase == "completed"
                            ? .green
                            : (phase == "failed" ? .red : (isRecoverable ? .orange : .secondary))
                        TMFlowLayout(spacing: 5) {
                            Text(verbatim: "Status: \(phase.capitalized)")
                                .font(.caption.weight(.medium))
                                .foregroundStyle(phaseColor)
                            if phase == "approved" {
                                Text("· Already approved — retry execution without a second Touch ID prompt.")
                                    .font(.caption).foregroundStyle(.secondary)
                            } else if isRecoverable {
                                Text("· Do not repay — reconcile intent with the server first.")
                                    .font(.caption).foregroundStyle(.orange)
                            }
                        }
                    }

                    Text(verbatim: liveOp.exactEffect).font(.headline).fixedSize(horizontal: false, vertical: true)
                    Divider()

                    if liveOp.kind == "createTask" {
                        VStack(alignment: .leading, spacing: 4) {
                            Label("Public Task — visible to anyone on Taskmarket", systemImage: "globe")
                                .font(.callout.weight(.semibold)).foregroundStyle(.orange)
                            if let desc = liveOp.createTaskDescriptionPreview {
                                Text(verbatim: desc).font(.caption).fixedSize(horizontal: false, vertical: true)
                                    .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                                    .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                            }
                        }
                        .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                    }

                    if let by = TaskmarketHelpers.nonEmpty(liveOp.proposedBy) { KeyValueRow("Proposed by", value: by) }
                    if let tid = TaskmarketHelpers.nonEmpty(liveOp.taskId) { KeyValueRow("Task ID", value: tid, monospaced: true) }
                    if let w = TaskmarketHelpers.nonEmpty(liveOp.workerAddress) { CopyableAddressRow("Worker", value: w, wrap: true) }
                    if let sid = TaskmarketHelpers.nonEmpty(liveOp.submissionId) {
                        KeyValueRow("Submission ID", value: sid, monospaced: true)
                    }
                    let escrowStr = TaskmarketHelpers.formatMicro(liveOp.escrowMicroUsd)
                    let feeStr = TaskmarketHelpers.formatMicro(liveOp.feeCeilingMicroUsd)
                    let maxStr = TaskmarketHelpers.formatMicro(liveOp.approvedMaxMicroUsd)
                    KeyValueRow("Escrow / Fee / Max", value: "\(escrowStr) · \(feeStr) · \(maxStr)", monospaced: true)

                    if liveOp.kind == "submitWork", let b = budget, (b.rewardMicroUsd > 0 || b.spentCloudMicroUsd > 0) {
                        let projNet = TaskmarketHelpers.netMicro(
                            reward: b.rewardMicroUsd,
                            cloud: b.spentCloudMicroUsd,
                            fee: liveOp.feeCeilingMicroUsd
                        )
                        let rewardStr = TaskmarketHelpers.formatMicro(b.rewardMicroUsd)
                        let cloudStr = TaskmarketHelpers.formatMicro(b.spentCloudMicroUsd)
                        let netStr = TaskmarketHelpers.formatSignedMicro(projNet)
                        KeyValueRow(
                            "Projected Net",
                            value: "\(rewardStr) − \(cloudStr) cloud − \(feeStr) fee = \(netStr)",
                            monospaced: true
                        )
                    }

                    if let art = linkedArt {
                        Divider()
                        CopyableAddressRow("Frozen SHA-256", value: art.frozenSha256, wrap: true)
                        let leakText = art.leakScan.secretCount > 0
                            ? "Secrets blocked"
                            : (art.leakScan.piiCount > 0 ? "PII warning" : "Leak scan clean")
                        let leakColor: Color = art.leakScan.secretCount > 0 ? .red : (art.leakScan.piiCount > 0 ? .orange : .secondary)
                        TMFlowLayout(spacing: 5) {
                            Text(art.checkReport.passed ? "Checks passed" : "Checks failed")
                                .font(.caption.weight(.medium))
                                .foregroundStyle(art.checkReport.passed ? Color.secondary : Color.red)
                            Text("·").font(.caption).foregroundStyle(.tertiary)
                            Text(leakText)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(leakColor)
                            if let ms = art.metadataScrubbed, ms.scrubbed {
                                Text("·").font(.caption).foregroundStyle(.tertiary)
                                Text("Metadata scrubbed")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(.secondary)
                            }
                        }
                        if blockedByLeak {
                            let findings = art.leakScan.findings.joined(separator: ", ")
                            InlineNoticeBanner("Blocked by Private Data Mask: \(findings)", tone: .blocked)
                        }
                        if let hits = art.leakScan.corpusOverlapHits, !hits.isEmpty {
                            let overlapDesc = hits
                                .map { "\($0.sourceLabel) (\(TaskmarketHelpers.plural($0.matchedWords, "word")))" }
                                .joined(separator: ", ")
                            InlineNoticeBanner("Overlap with local private docs: \(overlapDesc)", tone: .attention)
                            Toggle(
                                "I reviewed the private-doc overlap above and confirm this deliverable is safe to publish.",
                                isOn: Binding(
                                    get: { overlapConfirmedOpID == liveOp.opId },
                                    set: { overlapConfirmedOpID = $0 ? liveOp.opId : nil }
                                )
                            ).toggleStyle(.checkbox).font(.caption)
                        }
                    }

                    if liveOp.kind == "createTask" || linkedArt != nil {
                        TMFlowLayout(spacing: 8) {
                            Button(store.advisoryReviewLoading ? "Reviewing Locally…" : "Run $0 Local Disclosure Check") {
                                Task { await store.runAdvisoryDisclosureReview(for: liveOp, linkedArtifact: linkedArt) }
                            }
                            .buttonStyle(.cloakPush).controlSize(.small).disabled(busyOrReviewing)
                            Text("Loopback local model only").font(.caption2).foregroundStyle(.secondary)
                        }
                        if store.advisoryReviewOpID == liveOp.opId, let rev = store.advisoryReview {
                            InlineNoticeBanner(
                                rev.summary,
                                title: rev.flagged ? "Local Reviewer Flagged Concerns" : "Local Reviewer Clean",
                                tone: rev.flagged ? .attention : .ready
                            )
                        }
                    }
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            let closeBtn = Button(phase == "completed" ? "Done" : "Close") { store.activeSheet = nil }
                .buttonStyle(.cloakPush).keyboardShortcut(.cancelAction).disabled(busyOrReviewing).fixedSize()
            let cancelOpBtn = Group {
                if phase != "prepared" && TaskmarketHelpers.isCancelable(phase) {
                    Button("Cancel Action") {
                        Task {
                            await store.cancelOp(liveOp.opId)
                            store.activeSheet = nil
                        }
                    }
                        .buttonStyle(.cloakPush).disabled(busyOrReviewing).fixedSize()
                }
            }
            let confirmDisabledReason: String? = store.isBusy ? "Working…"
                : (!store.vaultWalletSealed ? "Create or seal a Taskmarket wallet first."
                : (blockedByLeak ? "Blocked by Private Data Mask — remove detected secrets and re-stage."
                : (blockedByChecks ? "Fix failing acceptance checks and re-stage before submitting."
                : (needsOverlapAck ? "Confirm the private-doc overlap checkbox above first." : nil))))
            let primaryBtn = Group {
                if phase == "prepared" {
                    let defaultConfirmTip = needsBio
                        ? "Verify with Touch ID and execute this action."
                        : "Confirm and execute this action."
                    Button {
                        Task { _ = await store.approveOp(liveOp, executeAfter: true) }
                    } label: {
                        Label(
                            needsBio ? "Confirm with Touch ID" : "Confirm & Execute",
                            systemImage: needsBio ? "touchid" : "checkmark.circle.fill"
                        )
                    }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(confirmDisabledReason != nil)
                    .tip(confirmDisabledReason ?? defaultConfirmTip)
                    .fixedSize()
                    .accessibilityIdentifier("cloak.taskmarket.approval.approveExecute")
                } else if phase == "approved" {
                    let retryDisabledReason: String? = store.isBusy ? "Working…"
                        : (!store.vaultWalletSealed ? "Create or seal a Taskmarket wallet first."
                        : (blockedByLeak ? "Blocked by Private Data Mask."
                        : (blockedByChecks ? "Staged deliverable failed acceptance checks." : nil)))
                    Button {
                        Task { await store.executeOp(liveOp.opId) }
                    } label: {
                        Label("Retry Execution", systemImage: "arrow.clockwise.circle.fill")
                    }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(retryDisabledReason != nil)
                    .tip(retryDisabledReason ?? "Retry executing this already-approved action.")
                    .fixedSize()
                    .accessibilityIdentifier("cloak.taskmarket.approval.retryExecute")
                } else if isRecoverable {
                    Button {
                        Task { await store.retryOp(liveOp.opId) }
                    } label: {
                        Label("Reconcile Intent", systemImage: "arrow.trianglehead.2.clockwise.rotate.90")
                    }
                    .buttonStyle(.cloakProminent)
                    .tint(.orange)
                    .keyboardShortcut(.defaultAction)
                    .disabled(store.isBusy)
                    .fixedSize()
                    .accessibilityIdentifier("cloak.taskmarket.approval.reconcile")
                }
            }
            let leadingFooter = Group {
                closeBtn
                cancelOpBtn
                if busyOrReviewing { ProgressView().controlSize(.small) }
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    leadingFooter
                    Spacer(minLength: 4)
                    primaryBtn
                }
                TMFlowLayout(spacing: 8) {
                    leadingFooter
                    primaryBtn
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .modalEditingGuard(busyOrReviewing)
    }
}

// MARK: - Rich In-App Deliverable Review Studio Sheet

struct TaskmarketReviewStudioSheet: View {
    @Bindable var store: TaskmarketStore
    var evaluatorAddress: String? = nil
    @State private var submissionsQuery = ""
    @ScaledMetric(relativeTo: .body) private var escrowWidth: CGFloat = 92
    @ScaledMetric(relativeTo: .body) private var feeWidth: CGFloat = 82

    init(store: TaskmarketStore, evaluatorAddress: String? = nil) {
        self.store = store
        self.evaluatorAddress = evaluatorAddress
    }

    /// Compatibility initializer for BreakUI snapshots.
    init(store: TaskmarketStore, pageLimits _: Binding<[String: Int]>, evaluatorAddress: String? = nil) {
        self.store = store
        self.evaluatorAddress = evaluatorAddress
    }

    var body: some View {
        let hasFeedback = !store.reviewFeedback.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let busyOrHoldouts = store.isBusy || store.runningSandboxHoldouts
        return ActionSheetChrome(
            title: "Deliverable Review Studio",
            subtitle: TaskmarketHelpers.nonEmpty(store.reviewTaskID).map { "Task \($0)" },
            symbol: "checkmark.rectangle.stack",
            width: 860, minWidth: 340, minHeight: 460, height: 640,
            onDismissRequest: { if !busyOrHoldouts && !hasFeedback { store.activeSheet = nil } }
        ) {
            VStack(alignment: .leading, spacing: 10) {
                if let err = store.errorText, !err.isEmpty { InlineNoticeBanner(err, tone: .blocked) }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                    TextField("Task ID", text: $store.reviewTaskID, prompt: Text("Task ID")).labelsHidden().textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                        .disabled(busyOrHoldouts)
                } trailing: {
                    Button("Load Submissions") { Task { await store.loadSubmissions() } }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(TaskmarketHelpers.nonEmpty(store.reviewTaskID) == nil || busyOrHoldouts)
                }

                if store.reviewList?.submissions.isEmpty != false {
                    if store.isBusy {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Loading submissions…")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        Text(store.reviewList != nil ? "No submissions for this task yet." : "Enter a Task ID and click Load Submissions.")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                } else if let list = store.reviewList {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 12) {
                            // Submissions Selector Strip
                            TaskmarketFilterableList(
                                list.submissions, noun: "submissions", prompt: "Filter submissions by ID, worker, or status",
                                query: $submissionsQuery, spacing: 6, boundedHeight: 220,
                                search: { "\($0.submissionId ?? "") \($0.workerAddress ?? "") \($0.status ?? "")" }
                            ) { sub in
                                let sel = store.selectedSubmission?.id == sub.id
                                let sid = TaskmarketHelpers.nonEmpty(sub.submissionId)
                                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        TMFlowLayout(spacing: 5) {
                                            Text(verbatim: sid ?? "Submission")
                                                .font(.callout.weight(.semibold))
                                                .lineLimit(1)
                                                .truncationMode(.middle)
                                                .environment(\.layoutDirection, .leftToRight)
                                                .help(sid ?? "Submission")
                                            if sub.rejected {
                                                Text("·").font(.caption).foregroundStyle(.tertiary)
                                                Text("Rejected").font(.caption.weight(.medium)).foregroundStyle(.red)
                                            } else if let st = TaskmarketHelpers.nonEmpty(sub.status) {
                                                Text("·").font(.caption).foregroundStyle(.tertiary)
                                                Text(verbatim: st.capitalized).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                                            }
                                        }
                                        let workerShort = TaskmarketHelpers.shortMiddle(sub.workerAddress ?? "(unknown)", head: 8, tail: 6)
                                        let filesText = TaskmarketHelpers.plural(sub.artifactCount ?? 0, "file")
                                        Text(verbatim: "Worker \(workerShort) · \(filesText)")
                                            .font(.caption.monospaced()).foregroundStyle(.secondary)
                                            .environment(\.layoutDirection, .leftToRight)
                                    }
                                } trailing: {
                                    Button(sel ? "Selected" : "Inspect") {
                                        store.selectedSubmission = sub
                                        if let sid {
                                            Task {
                                                await store.loadSubmissionManifest(taskID: list.taskId, submissionID: sid)
                                                await store.loadSandboxHoldoutVerdicts(taskID: list.taskId, submissionID: sid)
                                            }
                                        }
                                    }
                                    .buttonStyle(sel ? .cloakProminent : .cloakPush).controlSize(.small).fixedSize()
                                    .disabled(store.runningSandboxHoldouts)
                                }
                                .padding(8)
                                .background(
                                    sel ? Color.accentColor.opacity(0.09) : Color.primary.opacity(0.03),
                                    in: RoundedRectangle(cornerRadius: 8)
                                )
                            }

                            if let sub = store.selectedSubmission, let sid = TaskmarketHelpers.nonEmpty(sub.submissionId) {
                                Divider()
                                // Manifest Artifacts + In-App Rich Previewer
                                if let man = store.reviewedManifest, man.submissionId == sid {
                                    VStack(alignment: .leading, spacing: 8) {
                                        TMFlowLayout(spacing: 5) {
                                            if man.commitmentVerified == true {
                                                Text("Chain commitment verified")
                                                    .font(.caption.weight(.medium))
                                                    .foregroundStyle(.secondary)
                                                Text("·").font(.caption).foregroundStyle(.tertiary)
                                            }
                                            Text(man.allArtifactsHaveSha256 ? "All SHA-256 present" : "Missing SHA-256")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(man.allArtifactsHaveSha256 ? Color.secondary : Color.orange)
                                        }
                                        Text("Select a file to preview in-app:")
                                            .font(.caption.weight(.semibold))
                                            .foregroundStyle(.secondary)
                                        TMFlowLayout(spacing: 6) {
                                            ForEach(tmUniqueRows(man.artifacts)) { entry in
                                                let art = entry.item
                                                let aid = art.previewArtifactID ?? art.id
                                                let isSel = store.selectedPreviewArtifactID == aid
                                                Button {
                                                    Task {
                                                        await store.fetchArtifactPreview(
                                                            taskID: list.taskId,
                                                            submissionID: sid,
                                                            artifactID: aid,
                                                            fileName: art.fileName,
                                                            mimeType: art.mimeType,
                                                            expectedSha256: art.sha256
                                                        )
                                                    }
                                                } label: {
                                                    HStack(spacing: 4) {
                                                        Image(systemName: "doc.text")
                                                        Text(verbatim: art.fileName ?? aid).lineLimit(1).truncationMode(.middle)
                                                        if let sz = art.sizeBytes {
                                                            Text(verbatim: "(\(CloakByteFormat.string(sz)))")
                                                                .font(.caption2.monospacedDigit())
                                                                .foregroundStyle(.secondary)
                                                        }
                                                    }
                                                }
                                                .buttonStyle(isSel ? .cloakProminent : .cloakPush).controlSize(.small)
                                            }
                                        }

                                        if store.loadingPreviewArtifactID != nil {
                                            HStack(spacing: 8) {
                                                ProgressView().controlSize(.small)
                                                Text("Loading safe artifact preview…").font(.caption).foregroundStyle(.secondary)
                                            }
                                        } else if let perr = store.previewError {
                                            InlineNoticeBanner(perr, tone: .attention)
                                        } else if let selID = store.selectedPreviewArtifactID,
                                                  let preview = store.artifactPreview(
                                                      taskID: list.taskId,
                                                      submissionID: sid,
                                                      artifactID: selID
                                                  ) {
                                            ArtifactRichPreviewCard(preview: preview)
                                        }
                                    }
                                }

                                // Hidden Auto-Grading Tests & Pi Sandbox Holdout Runner
                                TMFlowLayout(spacing: 8) {
                                    Button("Inspect & Run Hidden Auto-Grading") {
                                        Task { await store.inspectSubmissionQuarantined(taskID: list.taskId, submissionID: sid) }
                                    }
                                    .buttonStyle(.cloakPush).controlSize(.small).disabled(busyOrHoldouts)

                                    let holdoutResults = store.quarantinedReport?.holdoutReport?.results ?? []
                                    let sandboxCmdChecks: [(id: String, command: String)] = holdoutResults
                                        .filter { $0.status == "unsupported" }
                                        .compactMap { chk in
                                            guard let cmd = TaskmarketHelpers.nonEmpty(chk.command) else { return nil }
                                            return (chk.id, cmd)
                                        }
                                    if !sandboxCmdChecks.isEmpty {
                                        if store.runningSandboxHoldouts {
                                            Button("Stop Hidden Tests") { store.cancelSandboxHoldouts() }
                                                .buttonStyle(.cloakPush).tint(.orange).controlSize(.small)
                                        } else {
                                            Button("Run Hidden Tests in Pi Sandbox") {
                                                Task {
                                                    await store.runSandboxHoldoutsInPi(
                                                        taskID: list.taskId,
                                                        submissionID: sid,
                                                        checks: sandboxCmdChecks
                                                    )
                                                }
                                            }
                                            .buttonStyle(.cloakProminent).controlSize(.small)
                                            .disabled(store.isBusy)
                                        }
                                    }

                                    let cleanRooms = store.snap?.cleanRooms ?? []
                                    let hasCleanRoom = cleanRooms.contains {
                                        $0.taskId == list.taskId || $0.cleanRoomId == list.taskId
                                    }
                                    if hasCleanRoom {
                                        Button("Pick Project Folder…") {
                                            Task { await store.pickReintegrationProjectFolder() }
                                        }
                                            .buttonStyle(.cloakPush).controlSize(.small).disabled(busyOrHoldouts)
                                        Button("Restore Redacted Terms & Diff") {
                                            Task { await store.deabstractReviewedSubmission(taskID: list.taskId, submissionID: sid) }
                                        }
                                            .buttonStyle(.cloakPush).controlSize(.small).disabled(busyOrHoldouts)
                                    }
                                }

                                if let q = store.quarantinedReport, q.submissionId == sid {
                                    VStack(alignment: .leading, spacing: 6) {
                                        let riskLower = q.safetyRiskLevel.lowercased()
                                        let isHighRisk = riskLower == "high" || riskLower == "critical"
                                        let safetyColor: Color = riskLower == "low" ? .secondary : (isHighRisk ? .red : .orange)
                                        TMFlowLayout(spacing: 5) {
                                            if let hr = q.holdoutReport {
                                                let passed = TaskmarketHelpers.formatCount(hr.passedCount)
                                                let total = TaskmarketHelpers.formatCount(hr.totalCount)
                                                let pct = TaskmarketHelpers.formatPct(hr.scorePct)
                                                Text(verbatim: "Hidden tests: \(passed)/\(total) (\(pct))")
                                                    .font(.caption.weight(.medium).monospacedDigit())
                                                    .foregroundStyle(hr.passed ? Color.green : Color.red)
                                                Text("·").font(.caption).foregroundStyle(.tertiary)
                                            }
                                            Text(verbatim: "Safety: \(q.safetyRiskLevel.capitalized)")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(safetyColor)
                                        }
                                        if let hr = q.holdoutReport {
                                            ForEach(tmUniqueRows(hr.results)) { entry in
                                                let r = entry.item
                                                let detailText = r.status == "unsupported"
                                                    ? "Requires the isolated Pi MicroVM sandbox to evaluate (never runs on your Mac host)."
                                                    : r.detail
                                                let statusColor: Color = r.status == "passed"
                                                    ? .green
                                                    : (r.status == "unsupported" ? .orange : .red)
                                                Text(verbatim: "• [\(r.status.uppercased())] \(r.label): \(detailText)")
                                                    .font(.caption2)
                                                    .foregroundStyle(statusColor)
                                                    .fixedSize(horizontal: false, vertical: true)
                                            }
                                        }
                                    }
                                    .tmItemCard(padding: 10, radius: 8)
                                }

                                if !store.sandboxHoldoutVerdicts.isEmpty {
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text("Pi MicroVM Holdout Verdicts").font(.caption.weight(.semibold))
                                        ForEach(tmUniqueRows(store.sandboxHoldoutVerdicts)) { entry in
                                            let v = entry.item
                                            AdaptiveSplitRow(spacing: 6, trailingWrap: .trailing) {
                                                TMFlowLayout(spacing: 5) {
                                                    Text(verbatim: v.passed ? "Pass (exit 0)" : "Fail (exit \(v.exitStatus))")
                                                        .font(.caption.weight(.medium).monospacedDigit())
                                                        .foregroundStyle(v.passed ? Color.green : Color.red)
                                                    Text("·").font(.caption).foregroundStyle(.tertiary)
                                                    Text(verbatim: v.command).font(.caption.monospaced()).lineLimit(1).truncationMode(.tail)
                                                        .environment(\.layoutDirection, .leftToRight).help(v.command)
                                                }
                                            } trailing: {
                                                Text(verbatim: "sha256 \(v.outputSha256.prefix(10))…")
                                                    .font(.caption2.monospaced())
                                                    .foregroundStyle(.secondary)
                                                    .environment(\.layoutDirection, .leftToRight).help(v.outputSha256)
                                            }
                                        }
                                    }
                                    .tmItemCard(padding: 10, radius: 8)
                                }

                                if let deabs = store.deabstractResult {
                                    VStack(alignment: .leading, spacing: 6) {
                                        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                            Text(verbatim: "\(TaskmarketHelpers.plural(deabs.totalRestored, "term")) restored")
                                                .font(.caption.weight(.medium).monospacedDigit())
                                                .foregroundStyle(.secondary)
                                        } trailing: {
                                            if deabs.stagedDiffManifest != nil {
                                                Button(store.reintegrationOutcome != nil ? "Applied" : "Apply Diff to Project") {
                                                    Task { await store.applyCleanRoomReintegration() }
                                                }.tmPrimaryButton().disabled(busyOrHoldouts || store.reintegrationOutcome != nil)
                                            }
                                        }
                                        if let applied = store.reintegrationOutcome {
                                            let appliedList = applied.appliedPaths.joined(separator: ", ")
                                            Text(verbatim: "Applied cleanly: \(appliedList)")
                                                .font(.caption2)
                                                .foregroundStyle(.green)
                                        }
                                    }
                                    .padding(10)
                                    .background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 8))
                                }

                                Divider()
                                // Requester Decision Controls
                                let bundleEval = store.selectedTaskBundle?.id == list.taskId
                                    ? TaskmarketHelpers.nonEmpty(store.selectedTaskBundle?.detail.summary.settlement.evaluator)
                                    : nil
                                let resolvedEvaluator = TaskmarketHelpers.nonEmpty(evaluatorAddress) ?? bundleEval
                                VStack(alignment: .leading, spacing: 8) {
                                    if let evalAddr = resolvedEvaluator {
                                        let shortEval = TaskmarketHelpers.shortMiddle(evalAddr, head: 8, tail: 6)
                                        InlineNoticeBanner(
                                            text: "Settled automatically by assigned evaluator (\(shortEval)) — "
                                                + "direct Accept & Pay is disabled.",
                                            tone: .attention,
                                            symbol: "person.badge.shield.checkmark"
                                        ) {
                                            Button("Appeal Verdict…") {
                                                store.appealReason = ""
                                                let shortTID = TaskmarketHelpers.shortMiddle(list.taskId, head: 10, tail: 6)
                                                store.activeSheet = .appealComposer(taskID: list.taskId, title: "Task \(shortTID)")
                                            }.tmPushButton()
                                        }
                                    }
                                    TMFlowLayout(spacing: 8) {
                                        reviewField("Escrow USD", "1.00", text: $store.reviewEscrowUSD).frame(width: escrowWidth)
                                        reviewField("Fee USD", "0.05", text: $store.reviewFeeUSD).frame(width: feeWidth)
                                        reviewField(
                                            "Structured Feedback / Rejection Reason",
                                            "What should be revised or why rejected?",
                                            text: $store.reviewFeedback
                                        )
                                            .frame(minWidth: 160, maxWidth: 380)
                                    }
                                    TMFlowLayout(spacing: 8) {
                                        let w = sub.workerAddress ?? ""
                                        let acceptDisabledReason: String? = busyOrHoldouts ? "Working…"
                                            : (resolvedEvaluator != nil ? "Settled automatically by assigned evaluator."
                                            : (sub.rejected ? "This submission was already rejected."
                                            : (w.isEmpty ? "Worker address is missing on this submission." : nil)))
                                        Button("Accept & Pay Worker (Touch ID)") {
                                            let wJSON = TaskmarketHelpers.jsonString(w)
                                            let sidJSON = TaskmarketHelpers.jsonString(sid)
                                            Task {
                                                await store.prepareActionWithGate(
                                                    kind: "acceptSubmission", taskID: list.taskId, worker: w, submissionID: sid,
                                                    bodyJSON: "{\"worker\":\(wJSON),\"submissionId\":\(sidJSON)}",
                                                    escrowMicro: TaskmarketHelpers.parseMicro(store.reviewEscrowUSD),
                                                    feeMicro: TaskmarketHelpers.parseMicro(store.reviewFeeUSD)
                                                )
                                            }
                                        }
                                        .buttonStyle(.cloakProminent)
                                        .disabled(acceptDisabledReason != nil)
                                        .tip(acceptDisabledReason ?? "Accept this submission and release escrowed payout with Touch ID.")

                                        reviewDecisionButton(
                                            "Request Revision", kind: "requestRevision", taskID: list.taskId, worker: w, submissionID: sid,
                                            bodyJSON: "{\"feedback\":\(TaskmarketHelpers.jsonString(store.reviewFeedback))}",
                                            disabled: sub.rejected || busyOrHoldouts
                                        )
                                        reviewDecisionButton(
                                            "Reject Delivery (Claim)",
                                            kind: "rejectDelivery", taskID: list.taskId, worker: w, submissionID: sid,
                                            bodyJSON: "{\"reason\":\(TaskmarketHelpers.jsonString(store.reviewFeedback))}",
                                            tint: .red, disabled: sub.rejected || busyOrHoldouts
                                        )
                                        let rejectEntryBody = "{\"worker\":\(TaskmarketHelpers.jsonString(w)),"
                                            + "\"reason\":\(TaskmarketHelpers.jsonString(store.reviewFeedback))}"
                                        reviewDecisionButton(
                                            "Reject Entry (Bounty)",
                                            kind: "rejectSubmission", taskID: list.taskId, worker: w, submissionID: sid,
                                            bodyJSON: rejectEntryBody,
                                            tint: .red, disabled: w.isEmpty || sub.rejected || busyOrHoldouts
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
            .padding(18)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } footer: {
            if busyOrHoldouts { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            Button("Close") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(busyOrHoldouts).fixedSize()
        }
        .modalEditingGuard(busyOrHoldouts || hasFeedback)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("cloak.taskmarket.reviewSubmissions")
    }

    private func reviewField(_ title: String, _ placeholder: String, text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            TextField(placeholder, text: text).labelsHidden().textFieldStyle(.roundedBorder)
        }
    }

    private func reviewDecisionButton(
        _ title: String, kind: String, taskID: String, worker: String, submissionID: String,
        bodyJSON: String, tint: Color? = nil, disabled: Bool
    ) -> some View {
        Button(title) {
            Task {
                await store.prepareActionWithGate(
                    kind: kind, taskID: taskID, worker: worker, submissionID: submissionID,
                    bodyJSON: bodyJSON, feeMicro: TaskmarketHelpers.parseMicro(store.reviewFeeUSD)
                )
            }
        }
        .buttonStyle(.cloakPush)
        .tint(tint)
        .disabled(disabled)
    }
}

// MARK: - Rich In-App Artifact Renderer (Markdown, Diff, Code/JSON, CSV Grid, Raster Image)

struct ArtifactRichPreviewCard: View {
    let preview: TMArtifactPreview
    @State private var decodedImage: NSImage?
    @Environment(\.colorScheme) private var colorScheme

    private var shaMeta: (label: String, color: Color) {
        if !preview.truncated && preview.hashMatched == true {
            return ("SHA-256 verified · \(preview.sha256.prefix(10))…", .secondary)
        }
        if !preview.truncated && preview.hashMatched == false {
            return ("SHA-256 mismatch", .red)
        }
        if preview.truncated {
            return ("Truncated — SHA-256 unverified · \(preview.sha256.prefix(10))…", .orange)
        }
        return ("Preview SHA-256 · \(preview.sha256.prefix(10))…", .secondary)
    }

    var body: some View {
        let sha = shaMeta
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                VStack(alignment: .leading, spacing: 2) {
                    TMFlowLayout(spacing: 5) {
                        Text(verbatim: preview.fileName)
                            .font(.callout.weight(.semibold))
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(preview.fileName)
                        Text("·").font(.caption).foregroundStyle(.tertiary)
                        Text(verbatim: "\(CloakByteFormat.string(preview.sizeBytes)) · \(preview.renderKind.uppercased())")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                    Text(verbatim: sha.label)
                        .font(.caption.weight(.medium).monospaced())
                        .foregroundStyle(sha.color)
                        .environment(\.layoutDirection, .leftToRight)
                        .help(preview.sha256)
                }
            } trailing: {
                if let text = preview.textPreview, !text.isEmpty {
                    CopyActionButton("Copy", text: text).controlSize(.mini).fixedSize()
                }
            }

            if preview.safety.flagged {
                let risk = preview.safety.riskLevel.uppercased()
                let reasons = preview.safety.reasons.joined(separator: " · ")
                InlineNoticeBanner(
                    "Untrusted submission warning (\(risk)): \(reasons)",
                    tone: .blocked,
                    symbol: "exclamationmark.shield.fill"
                )
            } else {
                Text(verbatim: preview.untrustedDataWarning).font(.caption2).foregroundStyle(.secondary)
            }

            switch preview.renderKind.lowercased() {
            case "csv":
                csvGridView
            case "diff":
                diffPreviewView
            case "image":
                imagePreviewView
            case "markdown":
                markdownPreviewView
            case "code", "json", "text":
                codePreviewView
            default:
                let note = (!preview.truncated && preview.hashMatched == true)
                    ? "Binary artifact (\(CloakByteFormat.string(preview.sizeBytes))). SHA-256 digest verified against manifest."
                    : "Binary artifact (\(CloakByteFormat.string(preview.sizeBytes))). Preview SHA-256 digest computed locally."
                Text(verbatim: note)
                    .font(.caption).foregroundStyle(.secondary).padding(10)
            }

            if preview.truncated {
                Text(verbatim: "Preview truncated for safety (\(CloakByteFormat.string(preview.sizeBytes)) total).")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(12)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
        .task(id: preview.imageDataUrl) {
            guard preview.renderKind.lowercased() == "image" else {
                decodedImage = nil
                return
            }
            decodedImage = TaskmarketHelpers.decodeRasterImage(fromDataURL: preview.imageDataUrl)
        }
    }

    private var csvGridView: some View {
        let totalRows = preview.csvRows.count
        let visibleRows = Array(preview.csvRows.prefix(100))
        let colCount = max(preview.csvHeaders.count, visibleRows.map(\.count).max() ?? 0)
        return VStack(alignment: .leading, spacing: 4) {
            ScrollView([.horizontal, .vertical]) {
                Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
                    if !preview.csvHeaders.isEmpty {
                        GridRow {
                            ForEach(0..<colCount, id: \.self) { cIdx in
                                csvCell(cIdx < preview.csvHeaders.count ? preview.csvHeaders[cIdx] : "", header: true)
                            }
                        }
                        .background(Color.primary.opacity(0.07))
                        Divider().gridCellUnsizedAxes(.horizontal)
                    }
                    ForEach(Array(visibleRows.enumerated()), id: \.offset) { rIdx, row in
                        GridRow {
                            ForEach(0..<colCount, id: \.self) { cIdx in
                                csvCell(cIdx < row.count ? row[cIdx] : "", header: false)
                            }
                        }
                        .background(rIdx.isMultiple(of: 2) ? Color.clear : Color.primary.opacity(0.025))
                    }
                }
            }
            .tmPreviewBox(maxHeight: 240)
            if totalRows > 100 {
                Text(verbatim: "Showing 100 of \(TaskmarketHelpers.formatCount(totalRows)) rows.")
                    .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
        }
    }

    private func csvCell(_ text: String, header: Bool) -> some View {
        Text(verbatim: text)
            .font(header ? .caption.weight(.semibold) : .caption.monospacedDigit())
            .lineLimit(1).truncationMode(.tail)
            .frame(minWidth: 96, maxWidth: 260, alignment: .leading)
            .padding(.horizontal, 8).padding(.vertical, header ? 6 : 5)
            .help(text)
    }

    private var diffPreviewView: some View {
        let lines = (preview.textPreview ?? "").components(separatedBy: .newlines)
        return ScrollView([.horizontal, .vertical]) {
            LazyVStack(alignment: .leading, spacing: 1) {
                ForEach(Array(lines.prefix(300).enumerated()), id: \.offset) { _, line in
                    let bg: Color = if line.hasPrefix("+") && !line.hasPrefix("+++") { Color.green.opacity(0.14) }
                        else if line.hasPrefix("-") && !line.hasPrefix("---") { Color.red.opacity(0.14) }
                        else if line.hasPrefix("@@") { Color.accentColor.opacity(0.12) }
                        else { .clear }
                    let fg: Color = if line.hasPrefix("+") && !line.hasPrefix("+++") { .green }
                        else if line.hasPrefix("-") && !line.hasPrefix("---") { .red }
                        else if line.hasPrefix("@@") { Color.accentColor }
                        else { .primary }
                    Text(verbatim: line.isEmpty ? " " : line)
                        .font(.caption.monospaced())
                        .foregroundStyle(fg)
                        .padding(.horizontal, 6).padding(.vertical, 1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(bg)
                }
            }
            .environment(\.layoutDirection, .leftToRight)
        }
        .tmPreviewBox(maxHeight: 260)
    }

    private var markdownPreviewView: some View {
        let raw = preview.textPreview ?? ""
        let sanitized = TaskmarketHelpers.sanitizedUntrustedMarkdown(raw)
        return VStack(alignment: .leading, spacing: 4) {
            ScrollView {
                Text(sanitized)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
            }
            .environment(\.openURL, OpenURLAction { _ in .discarded })
            .tmPreviewBox(maxHeight: 240)
            Text("Links are disabled in untrusted Markdown previews.")
                .font(.caption2).foregroundStyle(.secondary)
        }
    }

    private var codePreviewView: some View {
        ScrollView([.horizontal, .vertical]) {
            Text(verbatim: preview.textPreview ?? "")
                .font(.caption.monospaced())
                .environment(\.layoutDirection, .leftToRight)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(10)
        }
        .tmPreviewBox(maxHeight: 240)
    }

    @ViewBuilder
    private var imagePreviewView: some View {
        if let nsImage = decodedImage {
            Image(nsImage: nsImage)
                .resizable()
                .aspectRatio(contentMode: .fit)
                .frame(maxWidth: .infinity, maxHeight: 260)
                .padding(8)
                .background(
                    Color.white.opacity(colorScheme == .dark ? 0.92 : 1.0),
                    in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                )
                .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(.separator))
        } else {
            Text("Raster image preview unavailable (only PNG, JPEG, WebP, and GIF are rendered; SVG is blocked).")
                .font(.caption).foregroundStyle(.secondary).padding(8)
        }
    }
}

// MARK: - Activity & Audit Sheet (Durable Journal, Events, Playbook/LoRA, Dead-Ends, Manual Ops)

struct TaskmarketActivityAuditSheet: View {
    enum AuditTab: String, CaseIterable, Identifiable {
        case ops = "Operations", events = "Events", playbook = "Playbook & LoRA", deadEnds = "Dead-Ends", manual = "Manual Ops"
        var id: String { rawValue }
    }

    @Bindable var store: TaskmarketStore
    @State private var tab: AuditTab = .ops
    @State private var filterQueries: [String: String] = [:]
    @ScaledMetric(relativeTo: .body) private var taskFieldWidth: CGFloat = 170
    @ScaledMetric(relativeTo: .body) private var workerFieldWidth: CGFloat = 170
    @ScaledMetric(relativeTo: .body) private var noteFieldWidth: CGFloat = 160
    @ScaledMetric(relativeTo: .body) private var feeFieldWidth: CGFloat = 74

    init(store: TaskmarketStore) {
        self.store = store
    }

    /// Compatibility initializer for BreakUI snapshots.
    init(store: TaskmarketStore, pageLimits _: Binding<[String: Int]>) {
        self.store = store
    }

    private func filterBinding(_ key: String) -> Binding<String> {
        Binding(get: { filterQueries[key] ?? "" }, set: { filterQueries[key] = $0 })
    }

    private var hasUnsavedDraft: Bool {
        !store.deadEndTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !store.deadEndRule.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !store.actionNote.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        ActionSheetChrome(
            title: "Activity, Audit & Recovery",
            subtitle: "Durable operation journal, market events, local model P&L, and dead-end memory",
            symbol: "clock.arrow.trianglehead.counterclockwise.rotate.90",
            width: 780, minWidth: 340, minHeight: 440, height: 600,
            onDismissRequest: { if !store.isBusy && !hasUnsavedDraft { store.activeSheet = nil } }
        ) {
            VStack(spacing: 0) {
                AdaptiveSegmentedPicker(title: "Audit Section", selection: $tab) {
                    ForEach(AuditTab.allCases) { Text($0.rawValue).tag($0) }
                }
                .padding(.horizontal, 18).padding(.vertical, 10)
                Divider()
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        if let err = store.errorText, !err.isEmpty {
                            InlineNoticeBanner(text: err, tone: .blocked, onDismiss: { store.errorText = nil }) {
                                if store.isLegalAcceptanceError {
                                    Button("Review Legal Terms…") { store.openLegalConsent() }
                                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                }
                            }
                        }
                        switch tab {
                        case .ops: opsSection
                        case .events: eventsSection
                        case .playbook: playbookSection
                        case .deadEnds: deadEndsSection
                        case .manual: manualSection
                        }
                    }
                    .padding(18)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        } footer: {
            if store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 4)
            Button("Done") { store.activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(store.isBusy).fixedSize()
        }
        .modalEditingGuard(store.isBusy || hasUnsavedDraft)
    }

    @ViewBuilder
    private var opsSection: some View {
        let ops = store.snap?.operations ?? []
        if ops.isEmpty {
            Text("No persisted Taskmarket operations yet.").font(.callout).foregroundStyle(.secondary)
        } else {
            TaskmarketFilterableList(
                ops, noun: "operations", prompt: "Filter operations by summary, phase, task ID, or agent",
                query: filterBinding("auditOps"),
                search: { "\($0.approvalSummary) \($0.exactEffect) \($0.phase) \($0.taskId ?? "") \($0.proposedBy ?? "")" }
            ) { op in
                VStack(alignment: .leading, spacing: 6) {
                    let isRecoverable = TaskmarketHelpers.isRecoverable(op.phase)
                    let phaseColor: Color = op.phase == "failed" ? .red : (isRecoverable ? .orange : .secondary)
                    let metaSuffix = [
                        op.biometricVerified ? "Touch ID" : nil,
                        TaskmarketHelpers.nonEmpty(op.proposedBy).map { "Agent: \($0)" },
                    ].compactMap { $0 }.joined(separator: " · ")
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, trailingWrap: .trailing) {
                        Text(verbatim: op.approvalSummary).font(.callout.weight(.semibold))
                    } trailing: {
                        TMFlowLayout(spacing: 5) {
                            Text(verbatim: op.phase.capitalized)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(phaseColor)
                            if !metaSuffix.isEmpty {
                                Text(verbatim: "· \(metaSuffix)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    Text(verbatim: "\(op.exactEffect) · max \(TaskmarketHelpers.formatMicro(op.approvedMaxMicroUsd))")
                        .font(.caption).foregroundStyle(.secondary)
                    TMFlowLayout(spacing: 6) {
                        if TaskmarketHelpers.isRecoverable(op.phase) {
                            Button("Resume / Reconcile") { Task { await store.retryOp(op.opId) } }
                                .buttonStyle(.cloakProminent).tint(.orange).controlSize(.small).disabled(store.isBusy)
                        } else if op.phase == "prepared" {
                            Button("Confirm with Touch ID…") { store.activeSheet = .approval(op) }
                                .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                        } else if op.phase == "approved" {
                            Button("Retry Execution") { Task { await store.executeOp(op.opId) } }
                                .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                        }
                        if TaskmarketHelpers.isCancelable(op.phase) {
                            Button("Cancel") { Task { await store.cancelOp(op.opId) } }
                                .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                        }
                    }
                    if let err = op.lastError {
                        Text(verbatim: err)
                            .font(.caption2)
                            .foregroundStyle(.red)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .tmItemCard(padding: 10, radius: 8)
            }
        }
    }

    @ViewBuilder
    private var eventsSection: some View {
        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
            Text("Market Events (\(TaskmarketHelpers.formatCount(store.snap?.events.count ?? 0)))").font(.headline).monospacedDigit()
        } trailing: {
            TMFlowLayout(spacing: 6) {
                if store.unreadEventCount > 0 {
                    Button("Mark All Seen") { Task { await store.markLatestEventsSeen() } }
                        .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                }
                Button("Poll Now") { Task { await store.pollEvents() } }
                    .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy).fixedSize()
                    .accessibilityIdentifier("cloak.taskmarket.pollEvents")
            }
        }
        let events = Array((store.snap?.events ?? []).reversed())
        if events.isEmpty {
            Text("No market events recorded yet.").font(.callout).foregroundStyle(.secondary)
        } else {
            TaskmarketFilterableList(
                events, noun: "market events", prompt: "Filter market events by kind or task ID",
                query: filterBinding("auditEvents"), spacing: 4,
                search: { "\($0.kind) \($0.taskId ?? "") \($0.id)" }
            ) { ev in
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    TMFlowLayout(spacing: 6) {
                        Text(verbatim: ev.kind).font(.callout.weight(.medium))
                        if let tid = ev.taskId {
                            Text(verbatim: tid).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                                .environment(\.layoutDirection, .leftToRight).help(tid)
                        }
                    }
                } trailing: {
                    Text(verbatim: TaskmarketHelpers.formatIsoShort(ev.createdAt))
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 3)
            }
        }
    }

    @ViewBuilder
    private var playbookSection: some View {
        AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
            Text("Local Model P&L & Specialist LoRA Flywheel").font(.headline)
        } trailing: {
            Button("Export LoRA JSONL…") { Task { await store.exportLoraJSONL() } }
                .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                .accessibilityIdentifier("cloak.taskmarket.playbook.exportLora")
        }
        if let rows = store.snap?.modelLeaderboard, !rows.isEmpty {
            TaskmarketFilterableList(
                rows, noun: "model records", prompt: "Filter models by model ID or category",
                query: filterBinding("auditLeaderboard"), spacing: 6,
                search: { "\($0.modelId) \($0.category) \($0.harnessId ?? "") \($0.adapterId ?? "")" }
            ) { r in
                let title = "\(r.modelId) · \(r.category)"
                let pct = TaskmarketHelpers.formatPct(r.acceptRatePct)
                let acc = TaskmarketHelpers.formatCount(r.accepted)
                let att = TaskmarketHelpers.formatCount(r.attempts)
                let avg = TaskmarketHelpers.formatRating(r.avgRating)
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: title).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(title)
                        Text(verbatim: "Accept \(pct) (\(acc)/\(att)) · Avg ★\(avg)")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                } trailing: {
                    VStack(alignment: .trailing) {
                        Text(verbatim: TaskmarketHelpers.formatSignedMicro(r.totalNetProfitMicroUsd))
                            .font(.callout.weight(.semibold).monospacedDigit())
                            .foregroundStyle(r.totalNetProfitMicroUsd >= 0 ? .green : .red)
                            .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1)
                        Text(verbatim: TaskmarketHelpers.formatSignedUsdPerHour(r.netUsdPerHour))
                            .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
                .tmItemCard()
            }
        } else {
            Text("No completed task outcomes recorded yet.").font(.caption).foregroundStyle(.secondary)
        }

        if let candidates = store.snap?.loraCandidates, !candidates.isEmpty {
            Divider()
            Text("Category LoRA Candidates (Blocks Quality Regressions)").font(.callout.weight(.semibold))
            TaskmarketFilterableList(
                candidates, noun: "LoRA candidates", prompt: "Filter LoRA candidates by category or base model",
                query: filterBinding("auditLora"), spacing: 6,
                search: { "\($0.category) \($0.headline) \($0.topBaseModel)" }
            ) { cand in
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: cand.category).font(.callout.weight(.semibold))
                        Text(verbatim: cand.headline)
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        if cand.readyToTrain {
                            Button("Prepare Dataset") {
                                Task {
                                    await store.prepareLoraFlywheel(
                                        category: cand.category,
                                        baseModel: cand.topBaseModel
                                    )
                                }
                            }
                                .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy).fixedSize()
                        }
                        if cand.promotedAdapter != nil {
                            Button("Roll Back") { Task { await store.rollbackSpecialistAdapter(category: cand.category) } }
                                .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy).fixedSize()
                        }
                    }
                }
                .tmItemCard()
            }
        }
    }

    @ViewBuilder
    private var deadEndsSection: some View {
        let des = store.snap?.deadEnds ?? []
        Text("Cross-Harness Dead-End Memory (\(TaskmarketHelpers.formatCount(des.count)))").font(.headline).monospacedDigit()
        if des.isEmpty {
            Text("When any agent records a dead-end, Cloak scrubs secrets and injects the avoidance rule "
                + "into future isolated task workspaces.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            TaskmarketFilterableList(
                des, noun: "dead-ends", prompt: "Filter dead-ends by title, scope, or rule",
                query: filterBinding("auditDeadEnds"), spacing: 6,
                search: { "\($0.title) \($0.scope) \($0.avoidanceRule)" }
            ) { de in
                VStack(alignment: .leading, spacing: 3) {
                    TMFlowLayout(spacing: 5) {
                        Text(verbatim: de.title).font(.callout.weight(.semibold))
                        if let scope = TaskmarketHelpers.nonEmpty(de.scope) {
                            Text("·").font(.caption).foregroundStyle(.tertiary)
                            Text(verbatim: scope)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(.secondary)
                        }
                    }
                    Text(verbatim: "Avoid: \(de.avoidanceRule)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .tmItemCard()
            }
        }
        Divider()
        VStack(alignment: .leading, spacing: 6) {
            Text("Record Dead-End Rule").font(.caption.weight(.semibold))
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 120, trailingWrap: .leading) {
                TextField("Scope", text: $store.deadEndScope, prompt: Text("rust-audit")).textFieldStyle(.roundedBorder)
            } trailing: {
                TextField("Title", text: $store.deadEndTitle, prompt: Text("Avoid approach X")).textFieldStyle(.roundedBorder)
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                TextField("Avoidance rule", text: $store.deadEndRule, prompt: Text("Always do Y instead")).textFieldStyle(.roundedBorder)
            } trailing: {
                Button("Record") { Task { await store.recordDeadEnd() } }
                    .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy).fixedSize()
            }
        }
    }

    @ViewBuilder
    private var manualSection: some View {
        Text("Prepare Manual Protocol Operation").font(.headline)
        TMFlowLayout(spacing: 8) {
            Picker("Action", selection: $store.manualAction) {
                ForEach(TaskmarketManualAction.allCases) { Text($0.label).tag($0) }
            }.pickerStyle(.menu).fixedSize()
            TextField("Task ID", text: $store.actionTaskID, prompt: Text("0x… Task ID"))
                .textFieldStyle(.roundedBorder).frame(width: taskFieldWidth).environment(\.layoutDirection, .leftToRight)
            TextField("Worker 0x…", text: $store.actionWorker, prompt: Text("Worker 0x…"))
                .textFieldStyle(.roundedBorder).frame(width: workerFieldWidth).environment(\.layoutDirection, .leftToRight)
            TextField("Note / Amount", text: $store.actionNote, prompt: Text("Optional note"))
                .textFieldStyle(.roundedBorder).frame(width: noteFieldWidth)
            TextField("Fee USD", text: $store.actionFeeUSD, prompt: Text("0.05"))
                .textFieldStyle(.roundedBorder).frame(width: feeFieldWidth)
            Button("Prepare & Confirm…") {
                let body = store.manualAction.requestBodyJSON(worker: store.actionWorker, note: store.actionNote)
                Task {
                    await store.prepareActionWithGate(
                        kind: store.manualAction.rawValue,
                        taskID: TaskmarketHelpers.nonEmpty(store.actionTaskID),
                        worker: TaskmarketHelpers.nonEmpty(store.actionWorker),
                        artifactID: TaskmarketHelpers.nonEmpty(store.actionArtifactID),
                        bodyJSON: body,
                        escrowMicro: TaskmarketHelpers.parseMicro(store.actionEscrowUSD),
                        feeMicro: TaskmarketHelpers.parseMicro(store.actionFeeUSD)
                    )
                }
            }
            .buttonStyle(.cloakProminent).controlSize(.small)
            .disabled(TaskmarketHelpers.nonEmpty(store.actionTaskID) == nil || store.isBusy)
        }
    }
}

// MARK: - Shared Virtualized List & Filter Helpers

private struct TMUniqueRow<Item>: Identifiable {
    let id: String
    let item: Item
}

private func tmUniqueRows<Item: Identifiable>(_ items: [Item]) -> [TMUniqueRow<Item>] {
    var seen: [String: Int] = [:]
    seen.reserveCapacity(items.count)
    return items.map { item in
        let base = String(describing: item.id)
        let count = seen[base, default: 0]
        seen[base] = count + 1
        return TMUniqueRow(id: count == 0 ? base : "\(base)#\(count)", item: item)
    }
}

struct TaskmarketInlineFilterBar: View {
    let prompt: String
    @Binding var query: String
    let shownCount: Int
    let totalCount: Int

    var body: some View {
        let active = !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if totalCount > 5 || active {
            AdaptiveSplitRow(spacing: 8, minSpacer: nil) {
                TextField(prompt, text: $query)
                    .textFieldStyle(.roundedBorder)
                    .controlSize(.small)
            } trailing: {
                if active {
                    HStack(spacing: 6) {
                        Text("\(shownCount.formatted()) of \(totalCount.formatted())")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                        Button("Clear") { query = "" }
                            .controlSize(.small)
                            .fixedSize()
                    }
                }
            }
        }
    }
}

struct TaskmarketEmptyFilterRow: View {
    let message: String
    let onClear: () -> Void

    var body: some View {
        AdaptiveSplitRow(spacing: 8, minSpacer: nil) {
            Text(message)
                .font(.caption)
                .foregroundStyle(.secondary)
        } trailing: {
            Button("Clear Filter", action: onClear)
                .controlSize(.small)
                .fixedSize()
        }
    }
}

struct TaskmarketFilterableList<Item: Identifiable, RowContent: View>: View {
    let items: [Item]
    let noun: String
    let prompt: String
    @Binding var query: String
    var spacing: CGFloat
    var boundedHeight: CGFloat?
    let search: (Item) -> String
    @ViewBuilder let row: (Item) -> RowContent

    init(
        _ items: [Item],
        noun: String,
        prompt: String,
        query: Binding<String>,
        spacing: CGFloat = 8,
        boundedHeight: CGFloat? = nil,
        search: @escaping (Item) -> String,
        @ViewBuilder row: @escaping (Item) -> RowContent
    ) {
        self.items = items
        self.noun = noun
        self.prompt = prompt
        self._query = query
        self.spacing = spacing
        self.boundedHeight = boundedHeight
        self.search = search
        self.row = row
    }

    var body: some View {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let filtered = q.isEmpty ? items : items.filter { search($0).lowercased().contains(q) }
        let uniqueRows = tmUniqueRows(filtered)
        VStack(alignment: .leading, spacing: spacing) {
            TaskmarketInlineFilterBar(prompt: prompt, query: $query, shownCount: filtered.count, totalCount: items.count)
            if filtered.isEmpty && !items.isEmpty {
                TaskmarketEmptyFilterRow(message: "No \(noun) match this filter.") { query = "" }
            } else if let height = boundedHeight, uniqueRows.count > 5 {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: spacing) {
                        ForEach(uniqueRows) { row($0.item) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: height)
            } else {
                LazyVStack(alignment: .leading, spacing: spacing) {
                    ForEach(uniqueRows) { row($0.item) }
                }
            }
        }
    }
}

private extension View {
    func tmPrimaryButton(size: ControlSize = .small) -> some View {
        self.buttonStyle(.cloakProminent).controlSize(size).fixedSize()
    }

    func tmPushButton(size: ControlSize = .small) -> some View {
        self.buttonStyle(.cloakPush).controlSize(size).fixedSize()
    }

    func tmItemCard(padding: CGFloat = 8, radius: CGFloat = 7, opacity: Double = 0.03) -> some View {
        self.padding(padding)
            .background(Color.primary.opacity(opacity), in: RoundedRectangle(cornerRadius: radius, style: .continuous))
    }

    func tmPreviewBox(maxHeight: CGFloat = 240) -> some View {
        self.frame(maxHeight: maxHeight)
            .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(.separator))
    }
}
