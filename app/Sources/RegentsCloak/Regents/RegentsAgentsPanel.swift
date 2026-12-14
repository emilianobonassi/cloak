import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import SwiftUI

struct RegentsAgentsButton: View {
    var prominent = false
    var agentID: String?
    var body: some View {
        let label = prominent ? "Pair agent" : "Agents"
        Button { AppDelegate.current?.mainSelection.activeSheet = .agents(agentID) } label: {
            ViewThatFits(in: .horizontal) {
                Label(label, systemImage: "person.crop.circle.badge.plus").fixedSize()
                Image(systemName: "person.crop.circle.badge.plus")
            }
        }.buttonStyle(CloakPushButtonStyle(prominent: prominent)).controlSize(.small)
            .accessibilityLabel(label).accessibilityIdentifier("cloak.agents.open").tip("Pair a Regents agent, approve typed access grants, or inspect SIWA activity")
    }
}

/// Native owner-only SIWA lifecycle, pairing, grant approval, and signing activity panel.
/// Pairing codes only ever enter this owner sheet — never product lookups or chat.
struct RegentsAgentsPanel: View {
    private enum DetailTab: String, CaseIterable, Identifiable {
        case overview = "Overview"
        case permissions = "Permissions"
        case activity = "Activity"
        var id: String { rawValue }
    }

    private enum SubSheet: Identifiable {
        case pairingWeb
        case approveGrant(SiwaAgentRecordDTO)
        case runAction(SiwaAgentRecordDTO, SiwaActionGrantDTO)

        var id: String {
            switch self {
            case .pairingWeb: "pairingWeb"
            case .approveGrant(let a): "approve:\(a.agentId)"
            case .runAction(let a, let g): "run:\(a.agentId):\(g.grantId)"
            }
        }
    }

    let settings: AppSettings, selection: MainWindowSelection
    let initialID: String?

    @State private var snapshot: SiwaSnapshotDTO?
    @State private var selected = ""
    @State private var tab: DetailTab = .overview
    @State private var activityFilter: SiwaActivityFilter = .all
    @State private var showInactiveGrants = false
    @State private var name = ""
    @State private var code = ""
    @State private var progress: String?
    @State private var notice: String?
    @State private var problem: String?
    @State private var subSheet: SubSheet?
    @State private var confirmRevokeAgent: SiwaAgentRecordDTO?

    private var busy: Bool { progress != nil }
    private var online: Bool { settings.regentsOnline }
    private var torNeeded: Bool { settings.regentsTorNeeded }
    private var dataDir: String { Launch.layout.support.path }

    private var agents: [SiwaAgentRecordDTO] { snapshot?.agents ?? [] }
    private var selectedAgent: SiwaAgentRecordDTO? { agents.first(where: { $0.agentId == selected }) }

    var body: some View {
        ActionSheetChrome(
            title: "Agents",
            subtitle: "Manage local SIWA identities, approve typed Regents actions, and review signing activity.",
            symbol: "person.2",
            width: 640,
            minWidth: 440,
            minHeight: 460,
            height: 600,
            onDismissRequest: close
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if snapshot != nil {
                        if !agents.isEmpty {
                            Picker("Agent", selection: Binding(
                                get: { selected },
                                set: { code = ""; problem = nil; notice = nil; selected = $0 }
                            )) {
                                ForEach(agents) { agent in
                                    Text("\(agent.name) · \(agent.statusDisplayLabel)").tag(agent.agentId)
                                }
                                Text("Create another agent…").tag("")
                            }
                            .accessibilityIdentifier("cloak.agents.identity")
                        }

                        if let agent = selectedAgent {
                            Picker("Section", selection: $tab) {
                                ForEach(DetailTab.allCases) { t in
                                    Text(t.rawValue).tag(t)
                                }
                            }
                            .pickerStyle(.segmented)
                            .accessibilityIdentifier("cloak.agents.tab")

                            switch tab {
                            case .overview: overviewTab(agent)
                            case .permissions: permissionsTab(agent)
                            case .activity: activityTab(agent)
                            }
                        } else {
                            creationView
                        }
                    } else if !busy {
                        Button("Reload agents", action: refresh)
                    }

                    if !online {
                        InlineNoticeBanner("Pairing and online actions require All modes with Offline Session off. Local identities, grants, pause, revoke, and audit logs work offline.", tone: .off)
                    } else if torNeeded {
                        InlineNoticeBanner("Tor routing is on, but Tor isn’t running. Start Tor before pairing or running online actions on Regents.", tone: .off)
                    }
                    if let notice {
                        InlineNoticeBanner(notice, tone: .ready, onDismiss: { self.notice = nil })
                    }
                    if let problem {
                        InlineNoticeBanner(problem, tone: .attention, onDismiss: { self.problem = nil })
                    }
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
                .disabled(busy)
            }
        } footer: {
            Button("Open Cloak Incognito") {
                close()
                let origin = selection.sphere
                selection.connectedAppsTab = .apps
                if origin != .connectedApps {
                    selection.navigate(to: .connectedApps, returnTo: .init(sphere: origin, label: origin.fullTitle))
                }
            }
            .disabled(busy)
            .accessibilityIdentifier("cloak.agents.incognito")
            Spacer()
            if let progress { ProgressView(progress).controlSize(.small) }
            Button("Done", action: close).keyboardShortcut(.cancelAction).disabled(busy)
        }
        .modalEditingGuard(busy)
        .onAppear(perform: refresh)
        .onChange(of: online) { code = ""; if case .pairingWeb = subSheet { subSheet = nil } }
        .onChange(of: settings.activeProjectProfileID) { code = ""; subSheet = nil; selection.activeSheet = nil }
        .onDisappear { code = "" }
        .sheet(item: $subSheet) { item in
            switch item {
            case .pairingWeb:
                let url = URL(string: "https://regents.sh/account/agents")!
                ExternalBrowserConfirmSheet(url: url, onConfirm: {
                    if online && !NSWorkspace.shared.open(url) { problem = "The browser couldn’t open the Agents page." }
                }, onClose: { subSheet = nil })
            case .approveGrant(let agent):
                SiwaGrantApprovalSheet(
                    agent: agent,
                    catalog: snapshot?.actionCatalog ?? [],
                    defaultOrigin: snapshot?.defaultOrigin ?? "https://regents.sh",
                    dataDir: dataDir,
                    onApproved: { grant in
                        subSheet = nil
                        tab = .permissions
                        notice = "Approved access grant (\(grant.allowedActions.count) typed action\(grant.allowedActions.count == 1 ? "" : "s"), max \(grant.maxCalls) calls)."
                        refresh(keepSelection: agent.agentId)
                    },
                    onCancel: { subSheet = nil }
                )
            case .runAction(let agent, let grant):
                SiwaActionRunnerSheet(
                    agent: agent,
                    grant: grant,
                    catalog: snapshot?.actionCatalog ?? [],
                    settings: settings,
                    dataDir: dataDir,
                    onExecuted: { refresh(keepSelection: agent.agentId) },
                    onClose: { subSheet = nil }
                )
            }
        }
        .alert(
            "Revoke \(confirmRevokeAgent?.name ?? "Agent") Permanently?",
            isPresented: Binding(get: { confirmRevokeAgent != nil }, set: { if !$0 { confirmRevokeAgent = nil } }),
            presenting: confirmRevokeAgent
        ) { agent in
            Button("Cancel", role: .cancel) { confirmRevokeAgent = nil }
            Button("Revoke Permanently", role: .destructive) {
                confirmRevokeAgent = nil
                revokeIdentity(agent)
            }
        } message: { _ in
            Text(SiwaHonestyCopy.revokeExplanation)
        }
    }

    // MARK: - Create identity

    @ViewBuilder private var creationView: some View {
        let label = name.trimmingCharacters(in: .whitespacesAndNewlines)
        SectionGroup("Create a local SIWA agent", symbol: "key.fill") {
            Text("Create a dedicated signing identity sealed on this Mac. No wallet balance or onchain registration is required.")
                .fixedSize(horizontal: false, vertical: true)
            TextField("Agent name", text: $name)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("cloak.agents.name")
            if label.unicodeScalars.count > 80 { Text("Use up to 80 characters.").font(.caption).foregroundStyle(.secondary) }
            Button("Create local agent") { createIdentity(label) }
                .buttonStyle(.cloakProminent)
                .disabled(!(1...80).contains(label.unicodeScalars.count))
                .accessibilityIdentifier("cloak.agents.create")
        }
    }

    // MARK: - Overview tab

    @ViewBuilder private func overviewTab(_ agent: SiwaAgentRecordDTO) -> some View {
        let statusTone: Tone = agent.isActive ? .ready : agent.isPaused ? .attention : .blocked
        SectionGroup("Identity & Custody", symbol: "person.badge.key") {
            HStack(spacing: 8) {
                Text(agent.name).font(.title3.weight(.semibold)).textSelection(.enabled)
                StatusPill(agent.statusDisplayLabel, statusTone)
                if agent.isPairedOnRegents {
                    StatusPill(SiwaHonestyCopy.pairedBadge, .working, symbol: "link")
                }
            }
            CopyableAddressRow("Address", value: agent.address, copyTitle: "Copy address", labelWidth: 68)
            CopyableAddressRow("Subject", value: agent.subject, copyTitle: "Copy subject", labelWidth: 68)
            KeyValueRow("Custody", value: agent.custodyLabel, labelWidth: 68)
            KeyValueRow("Created", value: SiwaDateParser.shortDisplay(agent.createdAt), labelWidth: 68)
        }

        Divider()

        SectionGroup("Regents Account Pairing", symbol: "link.badge.plus") {
            if let pairing = agent.regentsPairing {
                Text(SiwaHonestyCopy.pairingNonConsentNote)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                KeyValueRow("Origin", value: pairing.serviceOrigin, monospaced: true, labelWidth: 68)
                KeyValueRow("Paired", value: SiwaDateParser.shortDisplay(pairing.pairedAt), labelWidth: 68)
            } else if agent.isActive {
                let length = code.trimmingCharacters(in: .whitespacesAndNewlines).utf8.count
                Text("Get a one-time code from Pair New Agent on regents.sh. Pairing links this identity to your Regents account.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    SecureField("One-time pairing code", text: $code)
                        .textFieldStyle(.roundedBorder)
                        .privacySensitive()
                        .accessibilityIdentifier("cloak.agents.code")
                    Button("Pair agent") { pairAgent(agent) }
                        .buttonStyle(.cloakProminent)
                        .disabled(!online || !(1...128).contains(length) || torNeeded)
                        .accessibilityIdentifier("cloak.agents.pair")
                }
                if length > 128 { Text("Use a code of up to 128 characters.").font(.caption).foregroundStyle(.secondary) }
            } else {
                Text(agent.isPaused ? "Resume this agent before pairing or checking status on Regents." : "Revoked identities cannot be paired.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            if !agent.isRevoked {
                TMFlowLayout(spacing: 8) {
                    Button {
                        code = ""
                        subSheet = .pairingWeb
                    } label: {
                        Label(agent.isPairedOnRegents ? "Manage on Regents" : "Get pairing code", systemImage: "arrow.up.right")
                    }
                    .disabled(!online)
                    .accessibilityIdentifier("cloak.agents.web")

                    if agent.isActive {
                        Button("Check pairing on Regents") { checkStatus(agent) }
                            .disabled(!online || torNeeded)
                            .accessibilityIdentifier("cloak.agents.status")
                    }
                }
            }
        }

        Divider()

        SectionGroup("Local Signing Lifecycle", symbol: "hand.raised.fill") {
            if agent.isRevoked {
                InlineNoticeBanner(SiwaHonestyCopy.revokeExplanation, tone: .blocked)
            } else {
                Text(SiwaHonestyCopy.pauseExplanation)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                TMFlowLayout(spacing: 8) {
                    Button {
                        subSheet = .approveGrant(agent)
                    } label: {
                        Label("Approve Typed Access…", systemImage: "checkmark.shield")
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(!agent.isActive)
                    .accessibilityIdentifier("cloak.agents.grant")

                    if agent.isActive {
                        Button("Pause signing") { pauseIdentity(agent) }
                            .accessibilityIdentifier("cloak.agents.pause")
                    } else if agent.isPaused {
                        Button("Resume signing") { resumeIdentity(agent) }
                            .buttonStyle(.cloakProminent)
                            .accessibilityIdentifier("cloak.agents.resume")
                    }

                    Button("Revoke permanently…", role: .destructive) {
                        confirmRevokeAgent = agent
                    }
                    .accessibilityIdentifier("cloak.agents.revoke")
                }
            }
        }
    }

    // MARK: - Permissions tab

    @ViewBuilder private func permissionsTab(_ agent: SiwaAgentRecordDTO) -> some View {
        let allGrants = snapshot?.grants(for: agent.agentId) ?? []
        let now = Date.now
        let activeGrants = allGrants.filter { $0.isActive(now: now) }
        let inactiveGrants = allGrants.filter { !$0.isActive(now: now) }

        SectionGroup("Scoped Action Grants", symbol: "checkmark.shield") {
            if !agent.isRevoked {
                Button {
                    subSheet = .approveGrant(agent)
                } label: {
                    Label("New Access Grant…", systemImage: "plus")
                }
                .buttonStyle(.cloakProminent)
                .disabled(!agent.isActive)
                .accessibilityIdentifier("cloak.agents.newGrant")
            }
        } content: {
            if agent.isPaused {
                InlineNoticeBanner("Local signing is paused. Existing grants remain blocked until you resume this agent.", tone: .attention)
            }
            if activeGrants.isEmpty {
                Text("No active action grants. Approve a scoped grant to allow typed Regents, Techtree, Keyfleet, or Patchbay requests.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(activeGrants) { grant in
                    grantCard(agent: agent, grant: grant, active: true, now: now)
                }
            }

            if !inactiveGrants.isEmpty {
                DisclosureGroup("Past & revoked grants (\(inactiveGrants.count))", isExpanded: $showInactiveGrants) {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(inactiveGrants) { grant in
                            grantCard(agent: agent, grant: grant, active: false, now: now)
                        }
                    }
                    .padding(.top, 6)
                }
                .font(.caption.weight(.medium))
            }
        }
    }

    private func grantCard(agent: SiwaAgentRecordDTO, grant: SiwaActionGrantDTO, active: Bool, now: Date) -> some View {
        let infos = grant.allowedActions.compactMap { snapshot?.actionInfo(for: $0) }
        let hasWrite = infos.contains(where: \.consequential)
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(grant.taskLabel ?? "Scoped action grant")
                    .font(.callout.weight(.semibold))
                    .textSelection(.enabled)
                StatusPill(grant.statusLabel(now: now), active ? .ready : .off)
                if hasWrite {
                    StatusPill("Includes writes", .attention, symbol: "exclamationmark.shield")
                }
                Spacer(minLength: 4)
                Text("\(grant.remainingCalls)/\(grant.maxCalls) left · \(SiwaDateParser.remainingDisplay(until: grant.expiresAt, now: now))")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }

            TMFlowLayout(spacing: 6) {
                ForEach(grant.allowedActions, id: \.self) { code in
                    let info = snapshot?.actionInfo(for: code)
                    let label = info.map { "\($0.productTitle): \($0.title)" } ?? code
                    StatusPill(label, (info?.consequential == true) ? .attention : .working)
                }
            }

            KeyValueRow("Caller", value: grant.authenticatedCaller.displayLabel, labelWidth: 54)
            KeyValueRow("Origin", value: grant.allowedOrigins.joined(separator: ", "), monospaced: true, labelWidth: 54)

            if active {
                TMFlowLayout(spacing: 8) {
                    Button {
                        subSheet = .runAction(agent, grant)
                    } label: {
                        Label("Run / Test Action…", systemImage: "play.fill")
                    }
                    .disabled(!agent.isActive)
                    .accessibilityIdentifier("cloak.agents.runGrant.\(grant.grantId)")

                    Button("Revoke grant", role: .destructive) {
                        revokeGrant(grant, agentId: agent.agentId)
                    }
                    .accessibilityIdentifier("cloak.agents.revokeGrant.\(grant.grantId)")
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .cloakSurfaceCard(cornerRadius: 10)
    }

    // MARK: - Activity tab

    @ViewBuilder private func activityTab(_ agent: SiwaAgentRecordDTO) -> some View {
        let rows = snapshot?.activityRows(for: agent.agentId, filter: activityFilter) ?? []
        SectionGroup("Signing & Lifecycle Activity", symbol: "list.bullet.rectangle") {
            Button("Refresh", action: { refresh(keepSelection: agent.agentId) })
                .controlSize(.small)
        } content: {
            Picker("Filter", selection: $activityFilter) {
                ForEach(SiwaActivityFilter.allCases) { filter in
                    Text(filter.rawValue).tag(filter)
                }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("cloak.agents.activityFilter")

            if rows.isEmpty {
                Text("No matching secret-free activity entries yet.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(rows) { row in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 8) {
                                Text(row.title).font(.callout.weight(.medium)).textSelection(.enabled)
                                StatusPill(row.badge, row.category == .signing ? .ready : row.category == .refusal ? .blocked : .off)
                                Spacer(minLength: 4)
                                Text(SiwaDateParser.shortDisplay(row.recordedAt))
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                            Text(row.summary)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                                .textSelection(.enabled)
                            HStack(spacing: 8) {
                                Text(row.subtitle)
                                    .font(.system(.caption2, design: .monospaced))
                                    .foregroundStyle(.tertiary)
                                    .textSelection(.enabled)
                                if let code = row.refusalCode {
                                    Text("code: \(code)")
                                        .font(.system(.caption2, design: .monospaced))
                                        .foregroundStyle(.red)
                                        .textSelection(.enabled)
                                }
                            }
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .cloakSurfaceCard(cornerRadius: 8)
                    }
                }
            }
        }
    }

    // MARK: - Actions

    private func close() {
        if !busy {
            code = ""
            selection.activeSheet = nil
        }
    }

    private func refresh() {
        refresh(keepSelection: nil)
    }

    private func refresh(keepSelection: String?) {
        progress = "Reading agents…"
        problem = nil
        let dir = dataDir
        Task {
            defer { progress = nil }
            do {
                let snap = try await SiwaIdentityBridge.snapshot(dataDir: dir, auditLimit: 100)
                snapshot = snap
                let desired = keepSelection ?? (selected.isEmpty ? initialID : selected)
                if let desired, snap.agents.contains(where: { $0.agentId == desired }) {
                    selected = desired
                } else {
                    selected = snap.agents.first?.agentId ?? ""
                }
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func createIdentity(_ label: String) {
        guard !busy else { return }
        problem = nil
        notice = nil
        progress = "Creating identity…"
        let dir = dataDir
        Task {
            defer { progress = nil }
            do {
                let created = try await SiwaIdentityBridge.createIdentity(dataDir: dir, name: label)
                name = ""
                notice = "Created local SIWA identity '\(created.name)'."
                AccessibilityNotification.Announcement("Created \(created.name)").post()
                refresh(keepSelection: created.agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func pairAgent(_ agent: SiwaAgentRecordDTO) {
        guard !busy, online, !torNeeded else { return }
        let trimmed = code.trimmingCharacters(in: .whitespacesAndNewlines)
        code = ""
        problem = nil
        notice = nil
        progress = "Pairing with Regents…"
        let dir = dataDir
        let profile = settings.effectiveSecurityProfile.rawValue
        let offline = settings.offlineSessionEnforced
        let viaTor = settings.tokenTor
        let torProxy = Launch.supervisor.torSocket
        Task {
            defer { progress = nil }
            do {
                let updated = try await SiwaIdentityBridge.pairWithRegents(
                    dataDir: dir, agentId: agent.agentId, code: trimmed,
                    securityProfile: profile, offlineSessionEnforced: offline,
                    viaTor: viaTor, torSocksProxy: torProxy
                )
                notice = "\(updated.name) is now paired with your Regents account."
                AccessibilityNotification.Announcement("Paired").post()
                refresh(keepSelection: updated.agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func checkStatus(_ agent: SiwaAgentRecordDTO) {
        guard !busy, online, !torNeeded else { return }
        problem = nil
        notice = nil
        progress = "Checking pairing status…"
        let dir = dataDir
        let profile = settings.effectiveSecurityProfile.rawValue
        let offline = settings.offlineSessionEnforced
        let viaTor = settings.tokenTor
        let torProxy = Launch.supervisor.torSocket
        Task {
            defer { progress = nil }
            do {
                let result = try await SiwaIdentityBridge.regentsStatus(
                    dataDir: dir, agentId: agent.agentId,
                    securityProfile: profile, offlineSessionEnforced: offline,
                    viaTor: viaTor, torSocksProxy: torProxy
                )
                notice = "Regents status: \(result.status)."
                refresh(keepSelection: result.agent.agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func pauseIdentity(_ agent: SiwaAgentRecordDTO) {
        guard !busy else { return }
        problem = nil
        notice = nil
        progress = "Pausing…"
        let dir = dataDir
        Task {
            defer { progress = nil }
            do {
                _ = try await SiwaIdentityBridge.pauseIdentity(dataDir: dir, agentId: agent.agentId)
                notice = "Paused local signing for \(agent.name) and cleared cached receipts."
                refresh(keepSelection: agent.agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func resumeIdentity(_ agent: SiwaAgentRecordDTO) {
        guard !busy else { return }
        problem = nil
        notice = nil
        progress = "Resuming…"
        let dir = dataDir
        Task {
            defer { progress = nil }
            do {
                _ = try await SiwaIdentityBridge.resumeIdentity(dataDir: dir, agentId: agent.agentId)
                notice = "Resumed local signing for \(agent.name)."
                refresh(keepSelection: agent.agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func revokeIdentity(_ agent: SiwaAgentRecordDTO) {
        guard !busy else { return }
        problem = nil
        notice = nil
        progress = "Revoking…"
        let dir = dataDir
        Task {
            defer { progress = nil }
            do {
                _ = try await SiwaIdentityBridge.revokeIdentity(dataDir: dir, agentId: agent.agentId)
                notice = "Permanently revoked \(agent.name) and erased its local signing key."
                refresh(keepSelection: agent.agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }

    private func revokeGrant(_ grant: SiwaActionGrantDTO, agentId: String) {
        guard !busy else { return }
        problem = nil
        notice = nil
        progress = "Revoking grant…"
        let dir = dataDir
        Task {
            defer { progress = nil }
            do {
                _ = try await SiwaIdentityBridge.revokeGrant(dataDir: dir, grantId: grant.grantId)
                notice = "Revoked access grant immediately on this Mac."
                refresh(keepSelection: agentId)
            } catch {
                problem = error.localizedDescription
            }
        }
    }
}
