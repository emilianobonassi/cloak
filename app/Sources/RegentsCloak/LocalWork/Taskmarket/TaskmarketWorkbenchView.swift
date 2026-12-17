import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import SwiftUI

/// Native macOS Master-Detail Taskmarket Workbench root shell.
struct TaskmarketWorkbenchView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    @Bindable var store: TaskmarketStore
    let isVisible: Bool
    var onExternalURL: (URL) -> Void
    var openVisa: ((TMRichTaskSummary?) -> Void)?

    init(
        settings: AppSettings, supervisor: Supervisor, store: TaskmarketStore,
        isVisible: Bool = true, onExternalURL: @escaping (URL) -> Void = { _ in },
        openVisa: ((TMRichTaskSummary?) -> Void)? = nil
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.store = store
        self.isVisible = isVisible
        self.onExternalURL = onExternalURL
        self.openVisa = openVisa
    }

    @State private var overlapConfirmedOpID: String?
    @State private var inspectorExternalURL: URL?
    @State private var narrowShowingDetail = false
    @ScaledMetric(relativeTo: .caption) private var profileLinkMaxWidth: CGFloat = 180

    var body: some View {
        VStack(spacing: 0) {
            workbenchHeader
            Divider()
            priorityAlertRail
            tabContent.frame(maxWidth: .infinity, maxHeight: .infinity)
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
        .onChange(of: isVisible, initial: true) { _, visible in store.setWorkbenchVisible(visible) }
        .onDisappear { store.setWorkbenchVisible(false) }
        .onChange(of: store.detailOpenNonce) { _, _ in narrowShowingDetail = true }
        .onChange(of: store.selectedTaskID) { _, next in if next == nil { narrowShowingDetail = false } }
        .onChange(of: store.selectedSubTab) { _, next in
            store.cancelBrief()
            guard store.snap?.networkGate.allowed == true else { return }
            if next == .myWork || next == .request {
                if store.myWorkOverview == nil { Task { await store.loadMyWorkOverview(background: true) } }
            } else if next == .setup {
                if store.agentProfile == nil && store.walletAddr != nil { Task { await store.loadAgentProfile(background: true) } }
                if store.sponsoredVaults == nil { Task { await store.loadSponsoredVaults(background: true) } }
                if store.wakeupFilters.isEmpty { Task { await store.loadWakeupFilters(background: true) } }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .cloakTaskmarketProposalQueued)) { _ in
            Task { await store.syncProfileAndLoad(background: true) }
        }
        .sheet(item: $store.activeSheet) { sheet in
            TaskmarketSheetRouter(store: store, sheet: sheet, overlapConfirmedOpID: $overlapConfirmedOpID, onExternalURL: onExternalURL)
                .applyBreakUILayoutDirection()
        }
        .cloakExternalBrowserSheet($inspectorExternalURL)
    }

    // MARK: - Header, Instant Link Inspect Bar & 4-Tab Bar

    private var workbenchHeader: some View {
        let activeNet = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
        let displayName = TaskmarketHelpers.nonEmpty(store.agentProfile?.displayName)
        let totalActivityCount = store.auditBadgeCount + store.unreadEventCount
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, trailingWrap: .trailing) {
                TMFlowLayout(spacing: 8) {
                    networkPickerMenu(activeNet)
                    walletBalanceChip
                    if let profile = store.agentProfile {
                        Button { store.selectedSubTab = .setup } label: {
                            HStack(spacing: 4) {
                                Image(systemName: profile.erc8004Registered ? "checkmark.seal" : "person.crop.circle")
                                    .font(.caption).foregroundStyle(.secondary)
                                Text(verbatim: displayName ?? "Agent Profile")
                                    .font(.caption.weight(.medium)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                            }
                            .padding(.horizontal, 4).padding(.vertical, 3).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain).frame(maxWidth: profileLinkMaxWidth, alignment: .leading)
                        .help(displayName ?? (profile.erc8004Registered ? "ERC-8004 Registered Agent" : "Configure Agent Storefront"))
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    if store.isBusy { ProgressView().controlSize(.small) }
                    HStack(spacing: 5) {
                        Circle().fill(store.isWatcherActive ? Color.green : Color.secondary.opacity(0.4)).frame(width: 6, height: 6)
                        Text(store.isWatcherActive ? "Syncing" : "Sync paused").font(.caption).foregroundStyle(.secondary)
                    }
                    .help(store.isWatcherActive ? "Live market sync active" : "Background market sync is paused")
                    Button { store.activeSheet = .activityAudit } label: {
                        let title = totalActivityCount > 0
                            ? "Activity (\(TaskmarketHelpers.formatCompactCount(UInt64(totalActivityCount))))" : "Activity"
                        HStack(spacing: 5) {
                            Image(systemName: "clock.arrow.trianglehead.counterclockwise.rotate.90").font(.caption)
                            Text(verbatim: title).font(.caption.weight(.medium).monospacedDigit())
                        }
                    }
                    .tmPushButton().tip("Open Activity, Operations & Market Events")
                    .accessibilityIdentifier("cloak.taskmarket.activityAudit")
                    Button { Task { await store.syncProfileAndLoad(refresh: true) } } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .tmPushButton().accessibilityLabel("Refresh Taskmarket").tip("Refresh Taskmarket")
                    .accessibilityIdentifier("cloak.taskmarket.refresh")
                }
            }
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, leadingMinWidth: 220, trailingWrap: .trailing) {
                AdaptiveSegmentedPicker(title: "Section", selection: $store.selectedSubTab) {
                    ForEach(TaskmarketSubTab.allCases) { Text(tabLabel($0)).monospacedDigit().tag($0) }
                }
                .accessibilityIdentifier("cloak.taskmarket.subTabs")
            } trailing: { instantLinkInspectBar }
        }
        .padding(.horizontal, 16).padding(.vertical, 10).background(.bar.opacity(0.72))
    }

    private var instantLinkInspectBar: some View {
        HStack(spacing: 5) {
            TextField("Paste taskmarket.dev link or Task ID", text: $store.quickInspectInput,
                      prompt: Text("Paste taskmarket.dev/tasks/… or ID"))
                .labelsHidden().textFieldStyle(.roundedBorder).controlSize(.small)
                .frame(minWidth: 150, idealWidth: 220, maxWidth: 260)
                .environment(\.layoutDirection, .leftToRight)
                .onSubmit { Task { await store.inspectQuickInput() } }
            Button("Inspect") { Task { await store.inspectQuickInput() } }
                .tmPushButton()
                .disabled(TaskmarketHelpers.nonEmpty(store.quickInspectInput) == nil || store.isBusy)
                .tip("Open any taskmarket.dev task link or Task ID directly in the Inspector.")
        }
        .accessibilityIdentifier("cloak.taskmarket.quickInspectBar")
    }

    private func networkPickerMenu(_ activeNet: TaskmarketNetwork) -> some View {
        Menu {
            ForEach(TaskmarketNetwork.allCases) { net in
                Button { Task { await store.switchNetwork(to: net) } } label: {
                    if net.rawValue == store.activeChainID { Label(net.displayLabel, systemImage: "checkmark") }
                    else { Text(net.displayLabel) }
                }
            }
        } label: {
            HStack(spacing: 5) {
                Circle().fill(activeNet.isTestnet ? Color.orange : Color.green).frame(width: 6, height: 6)
                Text(activeNet.badgeLabel).font(.callout.weight(.medium)).lineLimit(1)
                Image(systemName: "chevron.down").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 9).padding(.vertical, 4)
            .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
        .menuStyle(.borderlessButton).lineLimit(1).minimumScaleFactor(0.85).help("Switch Taskmarket network")
    }

    @ViewBuilder
    private var walletBalanceChip: some View {
        if store.vaultWalletSealed {
            if let bal = store.walletBalance, let rpcErr = bal.rpcError, !rpcErr.isEmpty {
                HStack(spacing: 5) {
                    Image(systemName: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange)
                    Text("Balance unavailable").font(.caption.weight(.medium)).foregroundStyle(.orange).lineLimit(1)
                    Button("Retry") { Task { await store.refreshWalletBalance() } }
                        .buttonStyle(.link).font(.caption).disabled(store.isBusy)
                }
                .padding(.horizontal, 8).padding(.vertical, 4)
                .background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 6, style: .continuous)).help(rpcErr)
            } else {
                Button { store.selectedSubTab = .setup } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "wallet.bifold").font(.caption).foregroundStyle(.secondary)
                        if let bal = store.walletBalance {
                            Text(verbatim: "\(TaskmarketHelpers.formatMicro(bal.stableMicroUsd)) \(bal.stableSymbol)")
                                .font(.callout.weight(.semibold).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.85)
                        } else {
                            Text(verbatim: TaskmarketHelpers.shortMiddle(store.walletAddr ?? "Wallet", head: 6, tail: 4))
                                .font(.caption.monospaced()).environment(\.layoutDirection, .leftToRight)
                        }
                    }
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .buttonStyle(.plain).help(store.walletAddr ?? "Manage Taskmarket wallet")
                if store.activeChainID == TaskmarketNetwork.base.rawValue,
                   let bal = store.walletBalance, bal.rpcError == nil, bal.stableMicroUsd >= 500_000 {
                    Button { store.openSendToPrivate() } label: {
                        Label("Deposit Private", systemImage: "lock.shield").font(.caption.weight(.medium))
                    }
                    .tmPushButton()
                    .tip("Deposit Taskmarket USDC on Base Mainnet into Private Funds (2-step transfer + pool shield over Tor).")
                }
            }
        } else {
            Button("Set Up Wallet…") { store.openTour() }
                .tmPrimaryButton().accessibilityIdentifier("cloak.taskmarket.createWallet")
        }
    }

    private func tabLabel(_ tab: TaskmarketSubTab) -> String {
        let count: Int = switch tab {
        case .explore: store.browseResult?.tasks.count ?? 0
        case .myWork: store.activeCommitments.count
        case .request: store.myWorkOverview?.myPostedTasks.count ?? 0
        case .setup: 0
        }
        return count > 0 ? "\(tab.rawValue) (\(TaskmarketHelpers.formatCompactCount(UInt64(count))))" : tab.rawValue
    }

    // MARK: - Priority Alert & Action-Graph Readiness Rail

    private var topReadinessBlockers: [TMActionBlocker] {
        let excluded: Set<String> = [
            "CLOAK_OFFLINE_SESSION_ACTIVE", "CLOAK_NETWORK_GATE_BLOCKED", "CLOAK_TOR_NOT_RUNNING",
            "CLOAK_SPEND_LEDGER_CORRUPT", "TM_PAUSED", "TM_WORKER_PAUSED",
        ]
        if let ag = store.actionGraph {
            let filtered = ag.blockers.filter { !excluded.contains($0.code) }
            if !filtered.isEmpty { return filtered }
        }
        var out: [TMActionBlocker] = []
        func add(_ c: String, _ s: TMActionBlockerSeverity, _ t: String, _ d: String, _ cta: String, _ act: String) {
            out.append(TMActionBlocker(code: c, severity: s, title: t, detail: d, nextStepLabel: cta, recoveryAction: act))
        }
        if !store.vaultWalletSealed {
            add("TM_WALLET_NOT_CONFIGURED", .blocking, "No Taskmarket wallet set up",
                "Create a vault wallet or reuse a Cloak Base wallet to claim, submit, or post.",
                "Set Up Wallet…", "OPEN_CLOAK_TASKMARKET_SETUP_WALLET")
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
            add("TM_COMMITMENT_LIMIT_REACHED", .blocking,
                "Commitment limit reached (\(store.activeCommitmentCount) of \(store.maxActiveCommitments) active)",
                "Complete or release an active task, or raise your limit.",
                "View Active Work", "COMPLETE_OR_FORFEIT_ACTIVE_TASK_OR_RAISE_CAP")
        }
        if let err = TaskmarketHelpers.nonEmpty(store.walletBalance?.rpcError) {
            add("TM_WALLET_BALANCE_UNAVAILABLE", .advisory, "Balance could not be verified", err, "Retry Balance", "RETRY_WALLET_BALANCE")
        } else if store.vaultWalletSealed, let bal = store.walletBalance, bal.stableMicroUsd == 0 {
            let net = TaskmarketNetwork(rawValue: bal.chainId) ?? .base
            add("TM_WALLET_UNFUNDED", .advisory, "Wallet has $0.00 \(bal.stableSymbol) on \(net.name)",
                "Paid actions require \(bal.stableSymbol) on \(net.name).", "Copy Address", "FUND_TASKMARKET_WALLET")
        }
        if store.installedModelIDs.isEmpty {
            add("CLOAK_NO_LOCAL_MODEL_INSTALLED", .advisory, "No local model installed",
                "Install a free local model to solve tasks at $0 compute cost.",
                "Install Model…", "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER")
        }
        return out
    }

    @ViewBuilder
    private var priorityAlertRail: some View {
        let isOffline = store.isOfflineSessionActive
        let isProfileBlocked = !isOffline && settings.effectiveSecurityProfile != .privateCloud
        let isTorBlocked = !isOffline && !isProfileBlocked && store.snap != nil && store.snap?.networkGate.allowed != true
        let readinessList = topReadinessBlockers
        let primaryReadiness = readinessList.first
        let hasAny = isOffline || isProfileBlocked || isTorBlocked || store.hasCorruptSpendLedger
            || !store.interruptedOps.isEmpty || !store.pendingApprovals.isEmpty || store.isPaused || store.isWorkerPaused
            || store.legalUpdateNotice != nil || primaryReadiness != nil || store.notice != nil || store.errorText != nil
        if hasAny {
            let banners = VStack(alignment: .leading, spacing: 6) {
                if isOffline {
                    InlineNoticeBanner(
                        text: "Offline Session is active — network tasks and market sync are paused.",
                        tone: .attention, symbol: "wifi.slash"
                    ) {
                        Button("End Offline Session") { Task { await store.endOfflineSessionAndSync() } }
                            .tmPrimaryButton().accessibilityIdentifier("cloak.taskmarket.endOfflineSession")
                    }
                } else if isProfileBlocked {
                    let profileMsg = "Taskmarket requires All modes (currently \(settings.effectiveSecurityProfile.title)). "
                        + "Local drafts and keys stay private."
                    InlineNoticeBanner(text: profileMsg, tone: .attention, symbol: "network.slash") {
                        TMFlowLayout(spacing: 6) {
                            Button("Open Settings…") { AppDelegate.current?.showSettings(on: .general) }.tmPrimaryButton()
                            Button("Setup Tour…") { store.openTour() }.tmPushButton()
                        }
                    }
                } else if isTorBlocked, let reason = store.snap?.networkGate.reason {
                    InlineNoticeBanner(text: reason, tone: .attention) {
                        if store.snap?.config.requireTor == true && supervisor.torSocket == nil {
                            TorControlButton(supervisor: supervisor, settings: settings)
                        }
                    }
                }
                if store.hasCorruptSpendLedger {
                    InlineNoticeBanner(
                        text: "Spend ledger paused after a storage error — review and reset to continue.",
                        tone: .blocked, symbol: "xmark.octagon.fill"
                    ) {
                        Button("Acknowledge & Reset") { Task { await store.resetCorruptSpendLedger() } }
                            .tmPrimaryButton().tint(.red).accessibilityIdentifier("cloak.taskmarket.resetSpendLedger")
                    }
                }
                if let firstRec = store.interruptedOps.first {
                    let count = store.interruptedOps.count
                    let verb = count == 1 ? "action needs" : "actions need"
                    InlineNoticeBanner(
                        text: "\(TMH.formatCount(count)) interrupted \(verb) reconciliation before retrying.",
                        tone: .attention, symbol: "exclamationmark.triangle.fill"
                    ) {
                        TMFlowLayout(spacing: 6) {
                            Button("Reconcile Now") { Task { await store.retryOp(firstRec.opId) } }.tmPrimaryButton().tint(.orange)
                            Button("Inspect All…") { store.activeSheet = .activityAudit }.tmPushButton()
                        }
                    }
                    .accessibilityIdentifier("cloak.taskmarket.recoveryBanner")
                }
                if let first = store.pendingApprovals.first {
                    let extra = store.pendingApprovals.count - 1
                    let byNote = TaskmarketHelpers.nonEmpty(first.proposedBy).map { " from \($0)" } ?? ""
                    let isApproved = first.phase == "approved"
                    let lead = isApproved ? "Approved — ready to execute" : "Pending confirmation"
                    let moreNote = extra > 0 ? " (+\(TMH.formatCount(extra)) more)" : ""
                    InlineNoticeBanner(
                        text: "\(lead)\(byNote): \(first.approvalSummary)\(moreNote)",
                        tone: isApproved ? .attention : .working,
                        symbol: isApproved ? "arrow.clockwise.circle.fill" : "touchid"
                    ) {
                        TMFlowLayout(spacing: 6) {
                            Button(isApproved ? "Retry Execution…" : "Review & Confirm…") {
                                store.activeSheet = .approval(first)
                            }
                            .tmPrimaryButton()
                            Button("Cancel") { Task { await store.cancelOp(first.opId) } }.tmPushButton()
                        }
                    }
                    .accessibilityIdentifier("cloak.taskmarket.pendingApprovalsBanner")
                }
                if store.isPaused || store.isWorkerPaused {
                    let isAll = store.isPaused
                    let msg = isAll ? "Taskmarket earning is paused — new claims, bids, pitches, and task postings are paused."
                        : "Worker earning is paused — new claims, bids, pitches, and campaign entries are paused."
                    InlineNoticeBanner(text: msg, tone: .attention, symbol: "pause.circle") {
                        Button(isAll ? "Resume Earning" : "Resume Worker Earning") {
                            Task { _ = await store.patchConfig(paused: isAll ? false : nil, workerPaused: isAll ? nil : false) }
                        }
                        .tmPrimaryButton()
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
            .padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading)
            ViewThatFits(in: .vertical) {
                banners
                ScrollView { banners }.frame(maxHeight: 200)
            }
            .background(Color.primary.opacity(0.02))
            Divider()
        }
    }

    private func actionGraphReadinessStrip(_ blocker: TMActionBlocker, remainingCount: Int) -> some View {
        let warnCodes: Set<String> = [
            "TM_LEGAL_ACCEPTANCE_REQUIRED", "TM_LEGAL_VERSION_CHANGED",
            "TM_WALLET_BALANCE_UNAVAILABLE", "TM_FEE_ALLOWANCE_EXPIRED",
        ]
        return AdaptiveSplitRow(alignment: .center, spacing: 10, verticalSpacing: 6, trailingWrap: .trailing) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Image(systemName: blocker.severity == .blocking ? "exclamationmark.circle" : "info.circle")
                    .font(.caption).foregroundStyle(warnCodes.contains(blocker.code) ? Color.orange : Color.secondary)
                TMFlowLayout(spacing: 5) {
                    Text(verbatim: blocker.title).font(.caption.weight(.medium)).foregroundStyle(.primary)
                    TMDotSep()
                    Text(verbatim: blocker.detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if remainingCount > 0 {
                        Text(verbatim: "· +\(TaskmarketHelpers.formatCount(remainingCount)) more")
                            .font(.caption2.monospacedDigit()).foregroundStyle(.tertiary)
                    }
                }
            }
        } trailing: {
            TMFlowLayout(spacing: 6) {
                if blocker.code == "TM_COMMITMENT_LIMIT_REACHED" && store.maxActiveCommitments < 5 {
                    Button("Raise Limit") {
                        Task { await store.updateGrant(maxCommitments: min(5, store.maxActiveCommitments + 1)) }
                    }
                    .tmPushButton().disabled(store.isBusy)
                }
                if blocker.code == "TM_WALLET_UNFUNDED" {
                    Button("Fund Wallet…") { AppDelegate.current?.showCloudAndFunds() }.tmPushButton()
                }
                Button(blocker.nextStepLabel) { store.executeRecoveryAction(blocker) }.tmPushButton().disabled(store.isBusy)
            }
        }
        .padding(.horizontal, 10).padding(.vertical, 7).frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
        .accessibilityIdentifier("cloak.taskmarket.readinessStrip")
    }

    @ViewBuilder
    private var tabContent: some View {
        switch store.selectedSubTab {
        case .explore:
            TaskmarketExploreTab(
                settings: settings, store: store,
                narrowShowingDetail: $narrowShowingDetail, inspectorExternalURL: $inspectorExternalURL,
                openVisa: openVisa
            )
        case .myWork: TaskmarketMyWorkTab(store: store)
        case .request: TaskmarketRequestTab(store: store)
        case .setup: TaskmarketSetupTab(settings: settings, supervisor: supervisor, store: store)
        }
    }
}
