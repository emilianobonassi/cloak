import AppKit
import CloakChat
import SwiftUI
import UniformTypeIdentifiers

struct VisaTab: View {
    let settings: AppSettings
    @Bindable var workspace: VisaWorkspace
    let isVisible: Bool
    let compose: ((String) -> Void)?
    let previews: [TMTaskListing]
    let openTaskmarket: () -> Void
    let onExternalURL: (URL) -> Void

    @State private var terms = false
    @State private var disclosure = false
    @State private var disconnect = false
    @State private var publish = false
    @State private var filter = ""
    @State private var resultsFilter = ""
    @State private var previewFilter = ""
    @State private var activityFilter = ""
    @State private var restore = false
    @State private var importing = false
    @State private var importingTask: VisaBrief?
    @State private var removeFiles = false
    @State private var showFingerprint = false
    @State private var showInstallGuide = false
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme

    private static let guideURL = "https://app.visacli.sh/docs/client-integrations"
    private static let agentsURL = "https://app.visacli.sh/agents"
    private static let walletURL = "https://app.visacli.sh/wallet"
    private static let installCmd =
        "npm install -g --prefix \"$HOME/.local/share/cloak/visa-cli\" --ignore-scripts @visa/cli@5.0.1"
    private static let agentPrompt =
        "Use Cloak's local Visa MCP tools (cloak_visa_status, cloak_visa_list_tasks, cloak_visa_draft_save, "
        + "cloak_visa_review_draft, cloak_visa_propose_submission) to draft and stage a free 0 OUSD bounty "
        + "submission for my review. Never bypass Cloak's disclosure checks or spend funds."

    private var online: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if workspace.previewing { return false }
        #endif
        return settings.effectiveSecurityProfile == .privateCloud
            && !settings.offlineSessionEnforced
    }

    private var connected: Bool {
        online
            && settings.walletTermsAccepted
            && workspace.data?.enabled == true
            && workspace.data?.disclosure == 1
            && workspace.data?.account != nil
    }

    private var tempoPreviews: [TMRichTaskSummary] {
        var seen = Set<String>()
        return previews.map(\.summary).filter {
            $0.network == .tempo && seen.insert($0.id).inserted
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            SettingsSubTabBar(
                tabs: VisaWorkspace.Page.allCases,
                selection: $workspace.page,
                title: \.rawValue,
                showsTrafficSigil: false
            )
            Form {
                if !online {
                    Section {
                        WorkBlockedBanner(
                            offline: settings.offlineSessionEnforced,
                            disallowed: settings.effectiveSecurityProfile != .privateCloud,
                            message: "Local records only. Visa connects directly and needs All modes with Strict Offline Session off."
                        )
                    }
                }
                if let failure = workspace.failure {
                    Section {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .trailing) {
                            Label {
                                Text(verbatim: failure).fixedSize(horizontal: false, vertical: true)
                            } icon: {
                                Image(systemName: "exclamationmark.triangle.fill")
                                    .foregroundStyle(.red)
                            }
                        } trailing: {
                            Button("Reload local records") { send(.state) }
                                .buttonStyle(.cloakPush)
                                .controlSize(.small)
                        }
                    }
                }
                if let notice = workspace.notice {
                    Section {
                        Label {
                            Text(verbatim: notice).fixedSize(horizontal: false, vertical: true)
                        } icon: {
                            Image(systemName: "info.circle").foregroundStyle(.secondary)
                        }
                    }
                }
                if let busy = workspace.busy {
                    Section {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .trailing) {
                            ProgressView(
                                busy == .inspect ? "Checking installation…" : "Updating Visa…"
                            )
                            .controlSize(.small)
                        } trailing: {
                            if [.connect, .refresh, .find, .includeAll, .submit, .check]
                                .contains(busy)
                            {
                                Button("Stop") {
                                    let pending = busy == .submit || busy == .check
                                    workspace.stop()
                                    if pending {
                                        workspace.page = .activity
                                        send(.state)
                                    }
                                }
                                .buttonStyle(.cloakPush)
                                .controlSize(.small)
                            }
                        }
                    }
                }
                if workspace.project == settings.activeProjectProfileID, workspace.data != nil {
                    pageContent
                } else if workspace.busy == nil && workspace.failure == nil {
                    Section {
                        Button("Load local records") { send(.state) }
                            .buttonStyle(.cloakPush)
                    }
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .textSelection(.enabled)
        }
        .accessibilityIdentifier("cloak.work.visa")
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "visa.surface.workspace",
                tier: .surface,
                title: "Visa CLI Work",
                summary: "Direct-cloud Visa CLI stdio integration for screened Tempo (chain 4217) free bounties, local drafts, and ApprovalBindingV3 proposals.",
                fields: [
                    CloakAgentField("FFI Op", "visa.work / visa.epoch / visa.stop", monospaced: true),
                    CloakAgentField("Fee Limit", "0 OUSD (free submissions only)"),
                    CloakAgentField("Policy Epoch", "\(workspace.data?.policyEpoch ?? 0)", monospaced: true),
                ],
                mcpTools: [
                    "cloak_visa_status",
                    "cloak_visa_list_tasks",
                    "cloak_visa_draft_save",
                    "cloak_visa_review_draft",
                    "cloak_visa_propose_submission",
                ]
            ),
            settings: settings
        )
        .onChange(of: isVisible, initial: true) { _, visible in
            if visible {
                workspace.selectProject(settings.activeProjectProfileID)
                workspace.retainProjects(Set(settings.projectProfiles.map(\.id)))
                send(.state)
            } else {
                suspend()
            }
        }
        .onChange(of: settings.activeProjectProfileID) { _, project in
            suspend()
            workspace.selectProject(project)
            workspace.retainProjects(Set(settings.projectProfiles.map(\.id)))
            if isVisible {
                send(.state)
            }
        }
        .confirmationDialog("Replace your edits with the saved draft?", isPresented: $restore) {
            Button("Restore saved draft", role: .destructive) { workspace.restoreSavedDraft() }
        }
        .onDisappear { suspend() }
        .sheet(item: $workspace.handoff) { item in
            VStack(alignment: .leading, spacing: 16) {
                Text(item.agent == nil ? "Connect Cloak to Visa" : "Review submission in Visa")
                    .font(.headline)
                Text("Open app.visacli.sh in your browser. Check the agent and decline any request for payment.")
                    .fixedSize(horizontal: false, vertical: true)
                Text("After approving, return to Cloak to continue.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Button("Cancel") { workspace.handoff = nil }
                        .keyboardShortcut(.cancelAction)
                    Spacer()
                    Button("Open Visa") { openHandoff(item) }
                        .buttonStyle(.cloakProminent)
                        .keyboardShortcut(.defaultAction)
                }
            }
            .padding(24)
            .frame(minWidth: 300, idealWidth: 420)
            .textSelection(.enabled)
        }
        .fileImporter(
            isPresented: $importing,
            allowedContentTypes: [.data],
            allowsMultipleSelection: true
        ) { result in
            defer { importingTask = nil }
            guard let importingTask,
                  importingTask == workspace.selected,
                  workspace.project == settings.activeProjectProfileID,
                  workspace.page == .tasks
            else { return }
            switch result {
            case .success(let urls):
                if !urls.isEmpty {
                    workspace.send(.stage, settings: settings, urls: urls)
                }
            case .failure:
                workspace.failure = "Couldn’t read the selection. Choose your files again."
            }
        }
        .confirmationDialog(
            "Remove the saved copies from this draft?",
            isPresented: $removeFiles
        ) {
            Button("Remove copies", role: .destructive) { send(.clearFiles) }
        }
        .onChange(of: online) { _, _ in
            suspend()
            if isVisible { send(.state) }
        }
        .onChange(of: settings.walletTermsAccepted) { _, accepted in
            terms = false
            if !accepted {
                suspend()
                if isVisible { send(.state) }
            }
        }
        .onChange(of: scenePhase) { previous, phase in
            if phase == .background { suspend() }
            if previous == .background && isVisible { send(.state) }
        }
        .onReceive(
            NSWorkspace.shared.notificationCenter.publisher(
                for: NSWorkspace.willSleepNotification
            )
        ) { _ in suspend() }
        .onReceive(
            NSWorkspace.shared.notificationCenter.publisher(
                for: NSWorkspace.didWakeNotification
            )
        ) { _ in
            if isVisible { send(.state) }
        }
        .onReceive(
            NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)
        ) { _ in suspend() }
        .onChange(of: workspace.selected) { _, _ in leaveReview() }
        .onChange(of: workspace.page) { _, _ in leaveReview() }
        .onChange(of: workspace.mine) { _, _ in
            filter = ""
            resultsFilter = ""
            previewFilter = ""
        }
        .sheet(isPresented: $terms) {
            WalletTermsGateView(settings: settings, onCancel: { terms = false })
                .frame(minWidth: 320, idealWidth: 600, minHeight: 440)
        }
        .confirmationDialog("Disconnect Visa on this device?", isPresented: $disconnect) {
            Button("Disconnect", role: .destructive) {
                disclosure = false
                send(.disconnect)
            }
        } message: {
            Text("Local drafts and unresolved records stay here. Disconnecting won’t revoke access in Visa or cancel a pending action.")
        }
    }

    @ViewBuilder private var pageContent: some View {
        switch workspace.page {
        case .overview: overview
        case .tasks: tasks
        case .wallet: wallet
        case .activity: activity
        }
    }

    private func openAllowedExternal(_ raw: String, requiresEnabled: Bool) {
        guard online,
              (!requiresEnabled || workspace.data?.enabled == true),
              let url = URL(string: raw)
        else { return }
        onExternalURL(url)
    }

    private func openHandoff(_ item: VisaWorkspace.Handoff) {
        defer { workspace.handoff = nil }
        let url = item.url
        guard workspace.handoff?.id == item.id,
              item.expires > .now,
              online,
              item.project == settings.activeProjectProfileID,
              item.agent == workspace.data?.account?.agent,
              settings.walletTermsAccepted,
              workspace.data?.enabled == true,
              url.scheme == "https",
              url.host() == "app.visacli.sh",
              url.user == nil,
              url.password == nil,
              url.port == nil,
              let path = url.pathComponents.dropFirst().first,
              ["connect", "setup", "approve", "approvals", "agents"].contains(path)
                || (item.agent == nil && url.path == "/protected-agent")
        else {
            workspace.failure = "Couldn’t open the Visa request. Check its status before continuing."
            return
        }
        onExternalURL(url)
    }

    private func leaveReview() {
        filter = ""
        resultsFilter = ""
        previewFilter = ""
        activityFilter = ""
        publish = false
        importing = false
        importingTask = nil
        removeFiles = false
        restore = false
        workspace.notice = nil
        workspace.reviewClean = nil
        if let action = workspace.busy,
           [.compose, .review, .submit, .check, .connect, .refresh, .find, .includeAll]
            .contains(action)
        {
            workspace.stop()
            if action == .submit || action == .check {
                send(.state)
            }
        }
    }

    private func suspend() {
        workspace.stop()
        leaveReview()
        terms = false
        disconnect = false
        disclosure = false
    }

    private func send(_ action: VisaWorkspace.Action) {
        workspace.send(action, settings: settings)
    }

    @ViewBuilder private var overview: some View {
        Section {
            AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8, trailingWrap: .trailing) {
                HStack(alignment: .center, spacing: 10) {
                    BrandLogoView(asset: .visa, size: 22)
                        .frame(width: 32, height: 32)
                        .background(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .fill(Color.primary.opacity(colorScheme == .dark ? 0.06 : 0.04))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .strokeBorder(Color.primary.opacity(0.1), lineWidth: 1)
                        )
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Visa CLI")
                            .font(.title3.weight(.semibold))
                        Text("Find screened Tempo tasks, save local drafts, and review free submissions. Purchases are off.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } trailing: {
                Button {
                    openAllowedExternal(Self.guideURL, requiresEnabled: false)
                } label: {
                    HStack(spacing: 3) {
                        Text("Read the docs")
                        Image(systemName: "arrow.up.right").font(.caption2)
                    }
                    .font(.callout)
                    .foregroundStyle(Color.accentColor)
                }
                .buttonStyle(.plain)
                .disabled(!online)
            }
            if workspace.inspection?.ready != true {
                Text(
                    workspace.data?.account == nil
                        ? "Check Visa CLI to connect a dedicated agent."
                        : "Check Visa CLI to refresh the saved connection."
                )
                .font(.callout)
                .foregroundStyle(.secondary)
            }
            if let account = workspace.data?.account {
                accountDetails(account)
            }
            if !workspace.pendingProposals.isEmpty {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .trailing) {
                    Text(
                        workspace.pendingProposals.count == 1
                            ? "1 agent submission proposal awaiting your review"
                            : "\(workspace.pendingProposals.count.formatted()) agent submission proposals awaiting your review"
                    )
                    .font(.callout)
                    .foregroundStyle(.orange)
                } trailing: {
                    Button("Review proposals") { workspace.page = .activity }
                        .buttonStyle(.cloakPush)
                        .controlSize(.small)
                }
            }
            Button(connected && workspace.data?.account != nil ? "Find work" : "Open tasks and drafts") {
                workspace.selected = nil
                workspace.mine = false
                workspace.page = .tasks
            }
            .buttonStyle(.cloakProminent)
        }

        Section("Connection") {
            Text("Visa requires an eligible US owner and a supported US personal Visa card.")
            Text("Visa CLI connects directly without Tor. Only enter card details and bank codes in Visa.")
            Text("The card verifies you. Earnings go to Visa’s OUSD wallet on Tempo. No deposit is needed for free submissions.")
                .foregroundStyle(.secondary)
            if let report = workspace.inspection {
                Text(
                    verbatim: report.ready && workspace.data?.account != nil
                        ? "Installation files match."
                        : report.detail
                )
                .fixedSize(horizontal: false, vertical: true)
                if let version = report.version {
                    detail("Visa CLI", version)
                }
                if let digest = report.fingerprint {
                    DisclosureHeader("Installation fingerprint", isExpanded: $showFingerprint, secondaryTitle: true)
                    if showFingerprint {
                        Text(verbatim: digest)
                            .font(.caption.monospaced())
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } else {
                Text("Check Visa CLI 5.0.1 and Node.js on this Mac. The check reads files without running them.")
                    .foregroundStyle(.secondary)
            }
            Button(workspace.inspection == nil ? "Check installation" : "Check again") {
                send(.inspect)
            }
            .buttonStyle(.cloakPush)
            .disabled(workspace.busy != nil)

            DisclosureHeader("Install Visa CLI on Apple silicon", isExpanded: $showInstallGuide)
            if showInstallGuide {
                installTerminalWell
            }

            if workspace.inspection?.ready == true && online {
                if !settings.walletTermsAccepted {
                    Button("Review wallet terms…") { terms = true }
                        .buttonStyle(.cloakPush)
                } else if workspace.data?.enabled != true || workspace.data?.disclosure != 1 {
                    Text("Visa receives your agent details and search terms. Marketplace submissions can be public.")
                    Text("OUSD transfers on Tempo are public. Local authentication and Visa signing are separate.")
                        .foregroundStyle(.secondary)
                    Toggle("I understand how Visa connects and handles my data.", isOn: $disclosure)
                    Button("Enable Visa") { send(.enable) }
                        .buttonStyle(.cloakProminent)
                        .disabled(!disclosure || workspace.busy != nil)
                } else if workspace.data?.account == nil {
                    Text("Use the browser to approve Cloak. Never approve a payment to start working.")
                    Button(
                        workspace.data?.settingUp == true ? "Continue setup" : "Connect Visa"
                    ) { send(.connect) }
                        .buttonStyle(.cloakProminent)
                        .disabled(workspace.busy != nil)
                } else {
                    Button("Refresh status") { send(.refresh) }
                        .buttonStyle(.cloakPush)
                        .disabled(workspace.busy != nil)
                }
            }
        }
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "visa.connection.setup",
                tier: .group,
                title: "Visa CLI Verification & Connection",
                summary: "Hashes @visa/cli@5.0.1 tree and reviewed Apple Silicon Node.js binary before spawning a confined stdio MCP child.",
                fields: [
                    CloakAgentField("Pinned Package", "@visa/cli@5.0.1", monospaced: true),
                    CloakAgentField("Auth Origin", "https://auth.visacli.sh", monospaced: true),
                ],
                mcpTools: ["cloak_visa_status"]
            ),
            settings: settings
        )

        if let saved = workspace.data, saved.enabled || saved.account != nil || saved.settingUp {
            Section("Access") {
                if saved.enabled {
                    Button {
                        openAllowedExternal(Self.agentsURL, requiresEnabled: true)
                    } label: {
                        HStack(spacing: 4) {
                            Text("Manage agents in Visa")
                            Image(systemName: "arrow.up.right").font(.caption2)
                        }
                    }
                    .buttonStyle(.cloakPush)
                    .disabled(!online)
                    Button("Disable in Cloak") {
                        disclosure = false
                        send(.disable)
                    }
                    .buttonStyle(.cloakPush)
                    .disabled(workspace.busy == .disable || workspace.busy == .disconnect)
                }
                Button("Disconnect…", role: .destructive) { disconnect = true }
                Text("Disable stops local calls. Pause or revoke the agent in Visa to change its permissions.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var installTerminalWell: some View {
        let wellBg = colorScheme == .dark
            ? Color(red: 0.04, green: 0.043, blue: 0.063)
            : Color(red: 0.118, green: 0.106, blue: 0.196)
        let chromeBg = colorScheme == .dark
            ? Color(red: 0.078, green: 0.082, blue: 0.125)
            : Color(red: 0.149, green: 0.133, blue: 0.239)
        return VStack(alignment: .leading, spacing: 10) {
            Text("Use Node.js 26.8.1 or Homebrew Node.js 25.8.0. Install Visa CLI in Terminal without lifecycle scripts, then check installation above.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Text("MACOS TERMINAL")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(Color.white.opacity(0.6))
                    Spacer()
                    CopyActionButton("Copy", copiedTitle: "Copied", text: Self.installCmd)
                        .controlSize(.small)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(chromeBg)
                VStack(alignment: .leading, spacing: 4) {
                    Text("# 1. Install pinned @visa/cli@5.0.1 with scripts disabled")
                        .font(.caption.monospaced())
                        .foregroundStyle(Color.white.opacity(0.55))
                    HStack(alignment: .top, spacing: 6) {
                        Text("$")
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(Color(red: 0.36, green: 0.88, blue: 0.68))
                        Text(verbatim: Self.installCmd)
                            .font(.caption.monospaced())
                            .foregroundStyle(Color.white.opacity(0.95))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(12)
            }
            .background(wellBg)
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(Color.white.opacity(0.1), lineWidth: 1)
            )

            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .trailing) {
                Text("Using a coding agent?")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } trailing: {
                CopyActionButton("Copy agent prompt", copiedTitle: "Copied prompt", text: Self.agentPrompt)
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
            }
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder private var tasks: some View {
        if let task = workspace.selected {
            draft(task)
        } else {
            Section {
                Picker("Tasks", selection: $workspace.mine) {
                    Text("Earn").tag(false)
                    Text("My work").tag(true)
                }
                .pickerStyle(.segmented)
            }
            if workspace.mine {
                Section("Local drafts") {
                    let drafts = workspace.localTasks
                    if drafts.isEmpty {
                        Text("Choose a task in Earn or open a Tempo preview from Taskmarket to start a draft.")
                        Button("Open Taskmarket", action: openTaskmarket)
                            .buttonStyle(.cloakPush)
                    }
                    if drafts.count > 5 {
                        inlineFilterField("Filter drafts by title or ID", text: $filter, total: drafts.count)
                    }
                    let matches = drafts.filter { matchesQuery(filter, $0.title, $0.id) }
                    if matches.isEmpty && !drafts.isEmpty {
                        Text("No matching drafts.")
                            .foregroundStyle(.secondary)
                    }
                    LazyVStack(alignment: .leading, spacing: 12) {
                        ForEach(matches) { task in
                            taskButton(task)
                        }
                    }
                }
            } else {
                Section("Find work") {
                    if connected {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 160, trailingWrap: .trailing) {
                            TextField("Search screened tasks", text: $workspace.query)
                                .textFieldStyle(.roundedBorder)
                                .onSubmit {
                                    if workspace.busy == nil { send(.find) }
                                }
                        } trailing: {
                            Button("Find work") { send(.find) }
                                .buttonStyle(.cloakProminent)
                                .disabled(workspace.busy != nil)
                        }
                    } else {
                        Text("Visa screening requires a connected agent. Open a Tempo listing in Taskmarket for a local preview.")
                            .fixedSize(horizontal: false, vertical: true)
                        Button("Browse Taskmarket", action: openTaskmarket)
                            .buttonStyle(.cloakPush)
                    }
                }
                .cloakAgentDetails(
                    CloakAgentDetailSpec(
                        elementID: "visa.tasks.earn",
                        tier: .group,
                        title: "Screened Tempo Bounties",
                        summary: "Queries Visa-screened Taskmarket bounties on Tempo (chain 4217). Only 0-deposit, 0-fee open bounties are eligible for submission.",
                        mcpTools: ["cloak_visa_list_tasks", "cloak_visa_draft_save", "cloak_visa_review_draft"]
                    ),
                    settings: settings
                )
                if !connected && !tempoPreviews.isEmpty {
                    Section("Taskmarket previews · Tempo") {
                        Text("Previously loaded listings. Visa screening and deadlines are unverified.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        if tempoPreviews.count > 5 {
                            inlineFilterField(
                                "Filter Tempo previews",
                                text: $previewFilter,
                                total: tempoPreviews.count
                            )
                        }
                        let matchedPreviews = tempoPreviews.filter {
                            matchesQuery(previewFilter, $0.displayTitle, $0.id)
                        }
                        if matchedPreviews.isEmpty {
                            Text("No matching Tempo previews.")
                                .foregroundStyle(.secondary)
                        }
                        LazyVStack(alignment: .leading, spacing: 10) {
                            ForEach(matchedPreviews) { brief in
                                Button {
                                    workspace.selected = VisaBrief(brief)
                                } label: {
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(verbatim: brief.displayTitle)
                                            .fixedSize(horizontal: false, vertical: true)
                                        Text(verbatim: amount(brief.rewardMicroUsd))
                                            .font(.callout.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .buttonStyle(.plain)
                                .accessibilityHint("Open a local preview and draft")
                            }
                        }
                    }
                }
                if let saved = workspace.data?.workspace, let time = saved.searched {
                    Section(
                        saved.unrestricted
                            ? "Last Visa search · All tasks"
                            : "Last Visa search · Verified workers"
                    ) {
                        stamp(time)
                        Text(verbatim: saved.query.isEmpty ? "All search terms" : saved.query)
                        if saved.query != workspace.query.trimmingCharacters(in: .whitespacesAndNewlines) {
                            Text("These results are for your previous search.")
                                .foregroundStyle(.secondary)
                        }
                        if saved.partial {
                            Text("Only part of this search was available. Search again for current results.")
                                .foregroundStyle(.orange)
                        } else if saved.results.isEmpty {
                            Text("No matching tasks in this search.")
                                .foregroundStyle(.secondary)
                        }
                        if saved.alternative
                            && connected
                            && saved.query == workspace.query.trimmingCharacters(in: .whitespacesAndNewlines)
                        {
                            Button("Include unrestricted tasks") { send(.includeAll) }
                                .buttonStyle(.cloakPush)
                                .disabled(workspace.busy != nil)
                        }
                        if saved.results.count > 5 {
                            inlineFilterField(
                                "Filter search results",
                                text: $resultsFilter,
                                total: saved.results.count
                            )
                        }
                        let matchedResults = saved.results.filter {
                            matchesQuery(resultsFilter, $0.task.title, $0.task.id)
                        }
                        if matchedResults.isEmpty && !saved.results.isEmpty {
                            Text("No matching search results.")
                                .foregroundStyle(.secondary)
                        }
                        LazyVStack(alignment: .leading, spacing: 12) {
                            ForEach(matchedResults, id: \.task.id) { item in
                                VStack(alignment: .leading, spacing: 4) {
                                    taskButton(item.task)
                                    Text(verbatim: amount(item.task.reward))
                                        .font(.callout.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func inlineFilterField(
        _ prompt: String,
        text: Binding<String>,
        total: Int
    ) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, leadingMinWidth: 160, trailingWrap: .trailing) {
            TextField(prompt, text: text)
                .textFieldStyle(.roundedBorder)
        } trailing: {
            HStack(spacing: 6) {
                Text("\(total.formatted()) total")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                if !text.wrappedValue.isEmpty {
                    Button("Clear") { text.wrappedValue = "" }
                        .buttonStyle(.cloakPush)
                        .controlSize(.small)
                }
            }
        }
    }

    private func matchesQuery(_ query: String, _ title: String, _ id: String) -> Bool {
        query.isEmpty
            || title.localizedStandardContains(query)
            || id.localizedStandardContains(query)
    }

    private func taskButton(_ task: VisaBrief) -> some View {
        Button {
            workspace.selected = task
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: task.title.isEmpty ? task.id : task.title)
                Text(verbatim: task.id)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
        }
        .buttonStyle(.link)
    }

    @ViewBuilder private func draft(_ task: VisaBrief) -> some View {
        let listing = workspace.data?.workspace.results.first { $0.task == task }
        let prior = submission(for: task)
        Section {
            Button("All tasks") {
                workspace.selected = nil
                workspace.notice = nil
                workspace.reviewClean = nil
            }
            .buttonStyle(.cloakPush)
            .controlSize(.small)
            Text(verbatim: task.title)
                .font(.headline)
                .fixedSize(horizontal: false, vertical: true)
            Text(verbatim: task.id)
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)
            Text("Visa · OUSD on Tempo")
                .font(.callout)
                .foregroundStyle(.secondary)
            if let proposalID = workspace.activeProposalID {
                Text("Reviewing agent-staged proposal \(proposalID.prefix(8))…")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
            if task.flagged {
                Label(
                    "Taskmarket flagged this brief. Review it manually and keep it out of Chat.",
                    systemImage: "exclamationmark.triangle"
                )
                .foregroundStyle(.orange)
            }
            Text(verbatim: task.description)
                .fixedSize(horizontal: false, vertical: true)
            if listing == nil,
               let current = workspace.data?.workspace.results.first(where: { $0.task.id == task.id })
            {
                Button("Open the Visa listing") { workspace.selected = current.task }
                    .buttonStyle(.cloakPush)
            }
            if let saved = workspace.data?.workspace.drafts[task.id], saved.task != task {
                Text("This listing differs from the saved brief. Saving a draft will also save this version of the brief.")
                    .foregroundStyle(.orange)
                TMFlowLayout(spacing: 8) {
                    Button("View saved brief") { workspace.selected = saved.task }
                        .buttonStyle(.cloakPush)
                    if listing != nil && prior == nil {
                        Button("Save draft with this brief") { send(.save) }
                            .buttonStyle(.cloakProminent)
                            .disabled(workspace.busy != nil)
                    }
                }
            }
            detail("Listed reward", amount(task.reward))
            detail("Deposit", amount(listing?.deposit))
            detail("Submission fee limit", amount(listing?.feeCap))
            detail("Visibility", listing?.visibility ?? "Unverified")
            if let listing {
                detail("Worker verification", listing.verifiedWorker ? "Required" : "Unverified")
            }
            if let due = task.due {
                LabeledContent("Due") { stamp(due) }
            } else {
                LabeledContent("Due", value: "Unverified")
            }
            if let seconds = task.reviewSeconds {
                let formatted = seconds < 31_536_000
                    ? Duration.seconds(Double(seconds)).formatted()
                    : "\(seconds.formatted()) seconds"
                detail("Review window", formatted)
            }
            if listing != nil {
                Text("Visa checks the task again before submission. Only free, no-deposit bounties are supported.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else if task.source != nil {
                Text("Saved Visa brief. Find this task again to check the current terms.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                Text("Taskmarket preview. Visa hasn’t screened this copy. No task has been claimed through Visa.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        if let compose, !task.flagged {
            Section {
                Button("Draft in local Chat") {
                    workspace.send(.compose, settings: settings, compose: compose)
                }
                .buttonStyle(.cloakPush)
                .disabled(workspace.busy != nil)
                Text("Opens the brief in a separate draft with the agent off. Choose a local model and review before sending.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        if let prior {
            Section {
                Text(prior.outcome.label)
                Button("View activity") { workspace.page = .activity }
                    .buttonStyle(.cloakPush)
            }
        }
        let committed = prior != nil
        if let saved = workspace.data?.workspace.drafts[task.id], !saved.files.isEmpty {
            Section("Saved files") {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(saved.files, id: \.name) { file in
                        VStack(alignment: .leading, spacing: 4) {
                            Text(verbatim: file.name).font(.headline)
                            Text(verbatim: file.mime).font(.callout).foregroundStyle(.secondary)
                            Text(ByteCountFormatter.string(fromByteCount: file.size, countStyle: .binary))
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                            if file.flagged {
                                Text("Review this file manually for sensitive information.")
                                    .foregroundStyle(.orange)
                            }
                            if file.scrubbed {
                                Text("Metadata removed from the saved copy.")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Text(verbatim: file.digest)
                                .font(.caption.monospaced())
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityLabel("SHA-256 digest. \(file.digest)")
                        }
                    }
                }
                if workspace.reviewClean != nil {
                    submissionReview(task)
                    Button("Back to files") { workspace.reviewClean = nil }
                        .buttonStyle(.cloakPush)
                } else {
                    Button("Review saved files") { send(.review) }
                        .buttonStyle(.cloakProminent)
                        .disabled(workspace.busy != nil)
                }
                Button("Remove copies…", role: .destructive) { removeFiles = true }
                    .disabled(committed || workspace.busy != nil)
                stamp(saved.updated)
            }
        } else {
            textDraft(task, committed: committed)
        }
    }

    @ViewBuilder private func textDraft(_ task: VisaBrief, committed: Bool) -> some View {
        Section("Local draft") {
            if workspace.reviewClean != nil {
                Text(verbatim: workspace.text)
                    .fixedSize(horizontal: false, vertical: true)
                submissionReview(task)
                Button("Edit draft") {
                    workspace.notice = nil
                    workspace.reviewClean = nil
                }
                .buttonStyle(.cloakPush)
            } else {
                TextEditor(text: $workspace.text)
                    .frame(minHeight: 144)
                    .accessibilityLabel("Draft submission")
                    .disabled(
                        committed
                            || workspace.data == nil
                            || workspace.busy == .stage
                            || workspace.busy == .submit
                    )
                if workspace.text.isEmpty && !committed {
                    Button("Choose and save files…") {
                        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                        if workspace.previewing { return }
                        #endif
                        importingTask = task
                        importing = true
                    }
                    .buttonStyle(.cloakPush)
                    .disabled(workspace.busy != nil || workspace.data == nil)
                    Text("Save text or up to 8 MB of files. Include notes as a file. Only checked text files can be submitted.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if workspace.unsaved && workspace.data?.workspace.drafts[task.id] != nil {
                    Button("Restore saved draft…") { restore = true }
                        .buttonStyle(.cloakPush)
                }
                if let saved = workspace.data?.workspace.drafts[task.id] {
                    stamp(saved.updated)
                }
                if workspace.unsaved {
                    Text("Unsaved changes")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                TMFlowLayout(spacing: 8) {
                    Button("Save draft") { send(.save) }
                        .buttonStyle(.cloakProminent)
                        .disabled(committed || !workspace.unsaved || workspace.busy != nil)
                    Button("Review draft") { send(.review) }
                        .buttonStyle(.cloakPush)
                        .disabled(workspace.text.isEmpty || workspace.busy != nil)
                }
            }
            Text("Saving keeps this text locally. Reviewing checks the text locally. Neither action sends your work.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func submission(for task: VisaBrief) -> VisaSnapshot.Submission? {
        workspace.data?.submissions.last { $0.task == task.id && $0.outcome != .declined }
    }

    @ViewBuilder private func submissionReview(_ task: VisaBrief) -> some View {
        let prior = submission(for: task)
        let listing = workspace.data?.workspace.results.first { $0.task == task }
        if workspace.reviewClean != true {
            Text("Resolve the review findings before sharing.")
                .foregroundStyle(.orange)
        } else if connected
            && listing?.eligible == true
            && (prior == nil || prior?.outcome == .waiting)
        {
            if let account = workspace.data?.account {
                detail("Submitting as", account.name)
                Text(verbatim: account.agent)
                    .font(.caption.monospaced())
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: account.wallet.isEmpty ? "Wallet unverified" : account.wallet)
                    .font(.caption.monospaced())
            }
            if workspace.unsaved || workspace.data?.workspace.drafts[task.id]?.task != task {
                Text("Save this version of the draft before submitting.")
                    .foregroundStyle(.orange)
            } else if let account = workspace.data?.account,
                      !account.wallet.isEmpty,
                      ["production", "https://agenticdirectory.visa.com"].contains(account.directory),
                      let due = task.due
            {
                let deadline = Date(timeIntervalSince1970: Double(due))
                TimelineView(.explicit([Date.now, deadline].sorted())) { clock in
                    if clock.date >= deadline {
                        Text("This deadline has passed. Search again for current tasks.")
                            .foregroundStyle(.orange)
                    } else {
                        submitButton(prior?.id)
                    }
                }
            } else {
                Text("Visa needs to confirm the production directory, Tempo wallet and deadline before you can submit. Check Wallet and refresh the listing.")
                    .foregroundStyle(.orange)
            }
        } else if prior == nil {
            Text("For free submission, select a screened bounty with no stake and a verified deadline in Earn.")
                .foregroundStyle(.secondary)
        }
    }

    @ViewBuilder private func submitButton(_ operation: UUID?) -> some View {
        Text("Visa and Taskmarket will receive the draft above. It may become public. The fee limit is 0 OUSD.")
            .font(.callout)
        Button(operation == nil ? "Submit for free…" : "Continue submission…") { publish = true }
            .buttonStyle(.cloakProminent)
            .disabled(workspace.busy != nil || workspace.failure != nil)
            .confirmationDialog(
                "Publish this draft with a zero fee limit?",
                isPresented: $publish
            ) {
                Button("Approve submission") {
                    workspace.send(.submit, settings: settings, operation: operation)
                }
            }
    }

    @ViewBuilder private var wallet: some View {
        if let account = workspace.data?.account {
            Section("Visa wallet") {
                accountDetails(account)
                detail("Last known balance", amount(account.balance))
                detail("Last known agent allowance", amount(account.allowance))
                Text("This wallet can be shared by several Visa agents.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if connected {
                    TMFlowLayout(spacing: 8) {
                        Button("Refresh") { send(.refresh) }
                            .buttonStyle(.cloakPush)
                            .disabled(workspace.busy != nil)
                        Button {
                            openAllowedExternal(Self.walletURL, requiresEnabled: true)
                        } label: {
                            HStack(spacing: 4) {
                                Text("Add or withdraw OUSD in Visa")
                                Image(systemName: "arrow.up.right").font(.caption2)
                            }
                        }
                        .buttonStyle(.cloakPush)
                    }
                }
            }
        } else {
            Section("Visa wallet") {
                Text("Visa manages OUSD on Tempo. Balance and spending allowance are unavailable without a verified connection.")
                    .fixedSize(horizontal: false, vertical: true)
                Button("Review setup") { workspace.page = .overview }
                    .buttonStyle(.cloakPush)
            }
        }
    }

    @ViewBuilder private func accountDetails(_ account: VisaSnapshot.Account) -> some View {
        Text(connected ? "Last checked" : "Saved account · Not connected")
            .font(.subheadline)
        stamp(account.refreshed)
        detail("Agent", account.name)
        Text(verbatim: account.agent)
            .font(.caption.monospaced())
            .fixedSize(horizontal: false, vertical: true)
        detail("Directory", account.directory)
        Text("OUSD on Tempo")
            .font(.caption)
            .foregroundStyle(.secondary)
        Text(verbatim: account.wallet.isEmpty ? "Wallet unverified" : account.wallet)
            .font(.caption.monospaced())
    }

    @ViewBuilder private var activity: some View {
        if let data = workspace.data {
            let pending = workspace.pendingProposals
            if pending.isEmpty && data.submissions.isEmpty && data.activity.isEmpty {
                Section {
                    Text("Saved drafts, agent proposals, and Visa activity for this project will appear here.")
                        .foregroundStyle(.secondary)
                }
            }
            if !pending.isEmpty {
                Section("Agent Proposals") {
                    LazyVStack(alignment: .leading, spacing: 14) {
                        ForEach(pending) { prop in
                            VStack(alignment: .leading, spacing: 6) {
                                Text(verbatim: prop.taskTitle)
                                    .font(.headline)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(verbatim: prop.exactEffect)
                                    .font(.callout)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(verbatim: "Proposed by \(prop.proposedBy) · rev \(prop.draftRevision) · 0 OUSD max")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                if !prop.rationale.isEmpty {
                                    Text(verbatim: prop.rationale)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                TMFlowLayout(spacing: 8) {
                                    Button("Review in Draft") {
                                        workspace.openProposal(prop)
                                    }
                                    .buttonStyle(.cloakProminent)
                                    .controlSize(.small)
                                    Button("Dismiss", role: .destructive) {
                                        workspace.send(
                                            .dismissProposal,
                                            settings: settings,
                                            proposalID: prop.id
                                        )
                                    }
                                    .buttonStyle(.cloakPush)
                                    .controlSize(.small)
                                    .disabled(workspace.busy != nil)
                                }
                            }
                            .padding(.vertical, 2)
                        }
                    }
                }
                .cloakAgentDetails(
                    CloakAgentDetailSpec(
                        elementID: "visa.proposals.inbox",
                        tier: .group,
                        title: "Agent Proposals (ApprovalBindingV3)",
                        summary: "Pending 0-OUSD submission proposals staged via cloak_visa_propose_submission, bound to exact draft + terms JCS digests and live PolicyEpochStore.",
                        mcpTools: ["cloak_visa_propose_submission"]
                    ),
                    settings: settings
                )
            }
            if !data.submissions.isEmpty {
                Section("Submissions") {
                    if data.submissions.count > 5 {
                        inlineFilterField(
                            "Filter submissions by title or task ID",
                            text: $filter,
                            total: data.submissions.count
                        )
                    }
                    let matches = data.submissions.filter {
                        matchesQuery(filter, $0.title, $0.task)
                    }
                    if matches.isEmpty {
                        Text("No matching submissions.")
                            .foregroundStyle(.secondary)
                    }
                    LazyVStack(alignment: .leading, spacing: 14) {
                        ForEach(matches) { record in
                            VStack(alignment: .leading, spacing: 6) {
                                Text(verbatim: record.title)
                                    .font(.headline)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(verbatim: record.task)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                Text(record.outcome.label)
                                    .font(.callout)
                                stamp(record.updated)
                                TMFlowLayout(spacing: 8) {
                                    if connected
                                        && (record.outcome == .unknown || record.outcome == .waiting)
                                    {
                                        Button("Check status") {
                                            workspace.send(
                                                .check,
                                                settings: settings,
                                                operation: record.id
                                            )
                                        }
                                        .buttonStyle(.cloakPush)
                                        .controlSize(.small)
                                        .disabled(workspace.busy != nil)
                                    }
                                    if record.outcome != .declined,
                                       let draft = data.workspace.drafts[record.task]
                                    {
                                        Button("Review draft") {
                                            workspace.selected = draft.task
                                            workspace.page = .tasks
                                        }
                                        .buttonStyle(.cloakPush)
                                        .controlSize(.small)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !data.activity.isEmpty {
                Section("Local activity") {
                    if data.activity.count > 5 {
                        inlineFilterField(
                            "Filter local activity",
                            text: $activityFilter,
                            total: data.activity.count
                        )
                    }
                    let events = data.activity.enumerated().filter {
                        activityFilter.isEmpty
                            || $0.element.title.localizedStandardContains(activityFilter)
                    }
                    if events.isEmpty {
                        Text("No matching activity.")
                            .foregroundStyle(.secondary)
                    }
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(events, id: \.offset) { _, event in
                            VStack(alignment: .leading, spacing: 3) {
                                Text(verbatim: event.title)
                                stamp(event.time)
                            }
                        }
                    }
                }
            }
        }
    }

    private func detail(_ label: LocalizedStringKey, _ value: String) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, trailingWrap: .leading) {
            Text(label).foregroundStyle(.secondary)
        } trailing: {
            Text(verbatim: value)
                .monospacedDigit()
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func stamp(_ seconds: Int64) -> some View {
        Text(
            Date(timeIntervalSince1970: Double(seconds)),
            format: .dateTime.month().day().year().hour().minute()
        )
        .font(.caption)
        .foregroundStyle(.secondary)
    }

    private func amount(_ value: UInt64?) -> String {
        guard let value else { return "Unverified" }
        let fraction = String(format: "%06llu", value % 1_000_000)
        let sep = Locale.current.decimalSeparator ?? "."
        return "\((value / 1_000_000).formatted())\(sep)\(fraction) OUSD"
    }
}
