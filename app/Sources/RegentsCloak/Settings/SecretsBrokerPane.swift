// Native macOS UI for Cloak Secrets & SSH Broker.
// Built on nearai/op-broker (MIT License) — https://github.com/nearai/op-broker.

import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct SecretsBrokerPane: View {
    @Bindable var settings: AppSettings
    @Bindable var service: SecretsBrokerService

    private enum Tab: String, CaseIterable, Identifiable {
        case broker = "Broker"
        case pqcAudit = "Post-Quantum Audit"
        var id: Self { self }
    }

    @State private var activeTab: Tab = .broker
    @State private var newVault = ""
    @State private var newSSHKey = ""
    @State private var hostAlias = ""
    @State private var hostAddress = ""
    @State private var hostPort = ""
    @State private var hostReplace = false
    @State private var copiedSnippet = false
    @State private var showSockets = false
    @State private var hostLabelDraft = ""
    @State private var confirmExternalURL: URL?
    @State private var sshKeysLimit = 20
    @State private var knownHostsLimit = 20
    @State private var approvalsLimit = 20
    @FocusState private var hostLabelFocused: Bool

    private var remoteAllowed: Bool { settings.effectiveSecurityProfile.allowsCloudIntegrations }

    private var remoteBlockedReason: String {
        settings.offlineSessionEnforced
            ? "Disabled while Offline Session is enabled."
            : "Requires \(SecurityProfile.privateCloud.title) in Settings → General."
    }

    var body: some View {
        Form {
            Section {
                AdaptiveSegmentedPicker(title: "Secrets & SSH view", selection: $activeTab) {
                    ForEach(Tab.allCases) { tab in
                        Text(tab.rawValue).tag(tab)
                    }
                }
            }
            if activeTab == .pqcAudit {
                PqcAuditSection(settings: settings)
            } else {
                statusSection
                targetsSection
                policySection
                knownHostsSection
                approvalsSection
                auditSection
            }
        }
        .onAppear {
            service.refresh()
            hostLabelDraft = service.policy.hostLabel
        }
        .onReturn {
            service.refresh()
            if !hostLabelFocused { hostLabelDraft = service.policy.hostLabel }
        }
        .onChange(of: service.policy.hostLabel) { _, next in
            if !hostLabelFocused { hostLabelDraft = next }
        }
        .onChange(of: hostLabelFocused) { _, focused in
            if !focused { commitHostLabel() }
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
    }

    private var statusSection: some View {
        Section {
            let titleBlock = HStack(alignment: .top, spacing: 10) {
                Image(systemName: "key.viewfinder")
                    .font(.title3).foregroundStyle(.tint)
                    .frame(width: 32, height: 32)
                    .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    TMFlowLayout(spacing: 6) {
                        Text("Secrets & SSH Broker").font(.headline).fixedSize(horizontal: false, vertical: true)
                        CalmStatusLabel(service.isRunning ? "Running" : "Stopped", service.isRunning ? .ready : .off).fixedSize()
                        if service.policy.error != nil { CalmStatusLabel("Policy error", .attention).fixedSize() }
                    }
                    Text("Touch ID approval on this Mac for 1Password secrets, hostbound SSH keys, and Git signing — zero plaintext credentials stored on agents or remote VMs.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            let statusActions = TMFlowLayout(spacing: 6) {
                if service.isRunning {
                    Button("Stop") { service.stopBroker() }.controlSize(.small).fixedSize()
                    Button("Revoke Approvals") { service.revokeAllApprovals() }
                        .controlSize(.small).fixedSize().disabled(service.activeApprovals.isEmpty)
                        .tip("Immediately clears all in-memory timed SSH and cached approvals.")
                } else {
                    Button("Start Broker") { service.startBroker() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                }
                Button { service.refresh() } label: { Image(systemName: "arrow.clockwise").font(.caption) }
                    .controlSize(.small).fixedSize().accessibilityLabel("Refresh broker status").tip("Refresh prerequisites, policy, and audit trail.")
            }
            AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8, minSpacer: 8, leadingMinWidth: 180, trailingWrap: .trailing) {
                titleBlock
            } trailing: {
                statusActions
            }
            .padding(.vertical, 2)

            TMFlowLayout(spacing: 6) {
                prereqPill("1Password CLI", ok: service.opCLIPath != nil, note: service.opCLIPath ?? "Install `op` (`brew install 1password-cli`) and enable 1Password Desktop CLI integration.")
                prereqPill("1Password SSH Agent", ok: service.onePasswordAgentAvailable, note: service.onePasswordAgentAvailable ? service.broker.upstreamAgentPath : "Enable Settings → Developer → Use the SSH agent in 1Password Desktop.")
                prereqPill(service.biometricsLabel, ok: service.biometricsLabel != "Unavailable", note: "Used for per-request approval via macOS LocalAuthentication.")
                prereqPill("Local CLI", ok: service.localCLIInstalled, note: "~/.local/bin/op-remote & git-ssh-sign")
            }

            if service.opCLIPath == nil && !service.onePasswordAgentAvailable {
                Label("Neither 1Password CLI (`op`) nor the 1Password SSH Agent was detected. Install 1Password CLI or enable the SSH Agent in 1Password Desktop before starting the broker.", systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let err = service.policy.error {
                Label { Text(verbatim: "Access blocked (0 vaults / 0 keys): \(err)") } icon: { Image(systemName: "exclamationmark.triangle.fill") }
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let busy = service.busyMessage {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text(verbatim: busy).font(.caption).foregroundStyle(.secondary) }
            }
            if let msg = service.statusMessage {
                Text(verbatim: msg).font(.caption).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true)
            }
            if let err = service.errorMessage {
                Text(verbatim: err).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }

            DisclosureHeader("Local Socket Paths & Directory", isExpanded: $showSockets, secondaryTitle: true)
            if showSockets {
                LabeledContent("Secrets socket") { Copyable(text: service.broker.secretsSocketURL.path) }
                LabeledContent("SSH agent socket") { Copyable(text: service.broker.agentSocketURL.path) }
                LabeledContent("Broker dir") { Copyable(text: service.broker.baseDir.path) }
            }
        } header: {
            Text("Overview")
        } footer: {
            HStack(spacing: 4) {
                Text("Built on the design and wire protocol of")
                Button("nearai/op-broker ↗") { confirmExternalURL = URL(string: "https://github.com/nearai/op-broker") }.buttonStyle(.link)
                Text("(MIT License).")
            }
        }
    }

    private var targetsSection: some View {
        Section {
            AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8, minSpacer: 8, leadingMinWidth: 180, trailingWrap: .trailing) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Local Agents on This Mac").font(.callout.weight(.medium))
                    Text("Installs `op-remote` and `git-ssh-sign` into `~/.local/bin` and links `~/.op-broker` sockets. Works offline in Local-only mode.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    Button(service.localCLIInstalled ? "Reinstall Local CLI" : "Install Local CLI") { service.installLocalCLI() }.controlSize(.small).fixedSize()
                    Button(copiedSnippet ? "Copied" : "Copy Agent Prompt") {
                        Clipboard.copy(SecretsBrokerService.agentInstructionsSnippet)
                        copiedSnippet = true
                        Task { try? await Task.sleep(for: .seconds(1.5)); copiedSnippet = false }
                    }.controlSize(.small).fixedSize().tip("Copy the CLAUDE.md / AGENTS.md snippet from nearai/op-broker.")
                }
            }

            VStack(alignment: .leading, spacing: 8) {
                TMFlowLayout(spacing: 6) {
                    Text("Remote Linux / Cloud VM (Reverse SSH Tunnel)").font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                    CalmStatusLabel(service.tunnelState.badgeTitle, service.tunnelState.badgeTone).fixedSize()
                }
                let trimmedHost = service.remoteHost.trimmingCharacters(in: .whitespacesAndNewlines)
                let hostInvalid = !trimmedHost.isEmpty && (trimmedHost.hasPrefix("-") || trimmedHost.contains(where: \.isWhitespace))
                let noPrereq = service.opCLIPath == nil && !service.onePasswordAgentAvailable
                let hostField = TextField("SSH host alias", text: $service.remoteHost, prompt: Text("SSH host alias (e.g. devbox)"))
                    .labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
                    .tip("Host alias or user@host from ~/.ssh/config. Tunnel runs with ForwardAgent=no and ControlMaster=no.")
                let tunnelActions = TMFlowLayout(spacing: 6) {
                    if service.tunnelState.isActive {
                        Button("Stop Tunnel") { service.stopTunnel() }.controlSize(.small).fixedSize()
                    } else {
                        Button("Start Tunnel") { service.startTunnel() }
                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            .disabled(!remoteAllowed || trimmedHost.isEmpty || hostInvalid || noPrereq)
                            .tip(!remoteAllowed ? remoteBlockedReason : (hostInvalid ? "Host alias cannot start with '-' or contain whitespace." : (noPrereq ? "Install 1Password CLI or enable the 1Password SSH Agent first." : "Opens a hardened reverse SSH tunnel forwarding only secrets.sock and agent.sock.")))
                    }
                    Button("Install Remote CLI…") { service.installOnRemoteHost(service.remoteHost) }
                        .controlSize(.small).fixedSize()
                        .disabled(!remoteAllowed || service.busyMessage != nil || trimmedHost.isEmpty || hostInvalid)
                        .tip(!remoteAllowed ? remoteBlockedReason : (hostInvalid ? "Host alias cannot start with '-' or contain whitespace." : "Installs op-remote, op symlink, and git-ssh-sign into ~/.local/bin on the remote host."))
                }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: nil, leadingMinWidth: 160, trailingWrap: .trailing) {
                    hostField
                } trailing: {
                    tunnelActions
                }
                if hostInvalid {
                    Text("SSH host alias cannot start with '-' or contain spaces.").font(.caption).foregroundStyle(.orange)
                }
                switch service.tunnelState {
                case .running(let host, _):
                    Text(verbatim: "SSH started for \(host). Cloak hasn’t verified the connection.").font(.caption).foregroundStyle(.secondary)
                case .retrying(let host, let detail):
                    Text(verbatim: "\(host): \(detail)").font(.caption).foregroundStyle(.orange)
                case .error(let msg):
                    Text(verbatim: msg).font(.caption).foregroundStyle(.orange)
                case .connecting(let host):
                    Text(verbatim: "Connecting hardened SSH tunnel to \(host)…").font(.caption).foregroundStyle(.secondary)
                case .stopped:
                    if !remoteAllowed {
                        Text(verbatim: "Remote SSH tunnels are paused. \(remoteBlockedReason) Local agents on this Mac remain available.").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        } header: { Text("Local & Cloud Targets") }
    }

    private var policySection: some View {
        Section {
            LabeledContent("Host label in prompts") {
                TextField("Host label", text: $hostLabelDraft, prompt: Text("devbox"))
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: 180)
                    .focused($hostLabelFocused)
                    .onSubmit(commitHostLabel)
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Allowed 1Password vaults").font(.callout)
                    InfoButton("Allowed Vaults", note: "Empty blocks all vaults by default. Use explicit vault names like Agents; \"*\" allows any vault (still Touch ID gated).")
                }
                if service.policy.allowedVaults.isEmpty {
                    Text("None — all vaults blocked by default. Add a vault name such as Agents.").font(.caption).foregroundStyle(.secondary)
                } else {
                    TMFlowLayout(spacing: 6) {
                        ForEach(Array(service.policy.allowedVaults.enumerated()), id: \.offset) { _, vault in
                            HStack(spacing: 4) {
                                Text(verbatim: vault).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle).tip(vault)
                                Button {
                                    var p = service.policy; p.allowedVaults.removeAll { $0 == vault }; service.savePolicy(p)
                                } label: { Image(systemName: "xmark.circle.fill").font(.caption2).foregroundStyle(.secondary) }
                                    .buttonStyle(.plain).fixedSize().accessibilityLabel("Remove vault \(vault)")
                            }
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        }
                    }
                }
                HStack(spacing: 6) {
                    TextField("Vault name", text: $newVault, prompt: Text("Vault name (e.g. Agents)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).onSubmit(addVault)
                    Button("Add Vault", action: addVault).controlSize(.small).fixedSize().disabled(newVault.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Allowed 1Password SSH keys").font(.callout)
                    InfoButton("Allowed SSH Keys", note: "Exact 1Password SSH Key item titles exposed through agent.sock. Enable Git signing only to restrict a key strictly to SSHSIG namespace \"git\".")
                }
                if service.policy.sshKeys.isEmpty {
                    Text("None configured. Add exact 1Password SSH Key item titles below.").font(.caption).foregroundStyle(.secondary)
                } else {
                    ForEach(Array(service.policy.sshKeys.prefix(sshKeysLimit).enumerated()), id: \.offset) { _, keyName in
                        let ks = service.policy.keySettings[keyName] ?? .init()
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 6, leadingMinWidth: 140, trailingWrap: .trailing) {
                            HStack(spacing: 6) {
                                Image(systemName: ks.gitSigningOnly ? "signature" : "key").font(.caption).foregroundStyle(.secondary)
                                Text(verbatim: keyName).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle).tip(keyName)
                            }
                        } trailing: {
                            HStack(spacing: 8) {
                                Toggle("Git signing only", isOn: Binding(
                                    get: { ks.gitSigningOnly },
                                    set: { on in
                                        var p = service.policy
                                        var next = p.keySettings[keyName] ?? .init()
                                        next.gitSigningOnly = on
                                        if on && next.cacheSeconds == nil { next.cacheSeconds = 900 }
                                        p.keySettings[keyName] = next
                                        service.savePolicy(p)
                                    }
                                )).toggleStyle(.checkbox).controlSize(.small).fixedSize()
                                    .tip("Restricts this key strictly to Git commit/tag signing (SSHSIG namespace \"git\") and refuses SSH logins.")
                                Button {
                                    var p = service.policy; p.sshKeys.removeAll { $0 == keyName }; p.keySettings.removeValue(forKey: keyName); service.savePolicy(p)
                                } label: { Image(systemName: "trash").font(.caption).foregroundStyle(.secondary) }
                                    .buttonStyle(.borderless).fixedSize().accessibilityLabel("Remove SSH key \(keyName)")
                            }
                        }
                    }
                    PagedListFooter(total: service.policy.sshKeys.count, visible: $sshKeysLimit, step: 20, suffix: "left")
                }
                HStack(spacing: 6) {
                    TextField("SSH key title", text: $newSSHKey, prompt: Text("1Password SSH key title (e.g. devbox-ssh)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).onSubmit(addSSHKey)
                    Button("Add Key", action: addSSHKey).controlSize(.small).fixedSize().disabled(newSSHKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }

            LabeledContent("Max timed SSH approval") {
                Stepper(value: Binding(
                    get: { service.policy.sshApprovalMaxMinutes },
                    set: { var p = service.policy; p.sshApprovalMaxMinutes = max(0, min(120, $0)); service.savePolicy(p) }
                ), in: 0...120, step: 5) {
                    Text(service.policy.sshApprovalMaxMinutes == 0 ? "Off" : "\(service.policy.sshApprovalMaxMinutes) min").monospacedDigit()
                }
            }
            LabeledContent("Default approval cache") {
                Stepper(value: Binding(
                    get: { Int(service.policy.approvalCacheSeconds) },
                    set: { var p = service.policy; p.approvalCacheSeconds = Double(max(0, min(3600, $0))); service.savePolicy(p) }
                ), in: 0...3600, step: 60) {
                    let secs = Int(service.policy.approvalCacheSeconds)
                    let label = secs == 0
                        ? "Prompt every time"
                        : (secs % 60 == 0 ? "\(secs / 60) min" : "\(secs.formatted()) s")
                    Text(label).monospacedDigit()
                }
            }
            LabeledContent("Touch ID prompt timeout") {
                Stepper(value: Binding(
                    get: { service.policy.approvalTimeoutSeconds },
                    set: { var p = service.policy; p.approvalTimeoutSeconds = max(5, min(600, $0)); service.savePolicy(p) }
                ), in: 10...600, step: 10) {
                    Text("\(service.policy.approvalTimeoutSeconds) s").monospacedDigit()
                }
            }
            HStack(spacing: 8) {
                Button("Edit policy.json") { service.openPolicyInEditor() }.controlSize(.small)
                Button("Reload Policy") { service.refresh() }.controlSize(.small)
            }
        } header: { Text("Policy (`policy.json`)") } footer: {
            Text("Hot-reloaded and strictly validated on every request. Invalid or missing policy blocks all requests automatically.")
        }
    }

    private var knownHostsSection: some View {
        Section {
            if service.knownHosts.isEmpty {
                Text("No pinned hosts yet. Pin ED25519 host keys here to allow hostbound timed SSH approvals (`op ssh-request`).")
                    .font(.caption).foregroundStyle(.secondary)
            } else {
                ForEach(service.knownHosts.prefix(knownHostsLimit)) { host in
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: host.alias).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(host.alias)
                            Text(verbatim: "\(host.keyType) · \(host.fingerprint)").font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help("\(host.keyType) · \(host.fingerprint)")
                        }.frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        Button { service.removeKnownHost(alias: host.alias) } label: { Image(systemName: "trash").font(.caption).foregroundStyle(.secondary) }
                            .buttonStyle(.borderless).fixedSize().accessibilityLabel("Remove pinned host \(host.alias)")
                    }
                }
                PagedListFooter(total: service.knownHosts.count, visible: $knownHostsLimit, step: 20, suffix: "left")
            }
            let trimmedAddr = hostAddress.trimmingCharacters(in: .whitespacesAndNewlines)
            let scanRemoteBlocked = !remoteAllowed && !trimmedAddr.isEmpty && !["127.0.0.1", "localhost", "::1"].contains(trimmedAddr.lowercased())
            let aliasField = TextField("Alias", text: $hostAlias, prompt: Text("Alias (e.g. web01)")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
            let addressField = TextField("Host or IP", text: $hostAddress, prompt: Text("Host or IP")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
            let portField = TextField("Port", text: $hostPort, prompt: Text("22")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).frame(width: 56)
            let pinControls = HStack(spacing: 8) {
                Toggle("Replace", isOn: $hostReplace).toggleStyle(.checkbox).controlSize(.small).fixedSize()
                Button("Scan & Pin") {
                    service.addKnownHost(alias: hostAlias, address: hostAddress, port: hostPort, replace: hostReplace) {
                        hostAlias = ""; hostAddress = ""; hostPort = ""
                    }
                }
                .controlSize(.small).fixedSize()
                .disabled(hostAlias.trimmingCharacters(in: .whitespaces).isEmpty || trimmedAddr.isEmpty || service.busyMessage != nil || scanRemoteBlocked)
                .tip(scanRemoteBlocked ? remoteBlockedReason : "Scans and pins the host's ED25519 SSH key.")
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) { aliasField.frame(minWidth: 110, maxWidth: 140); addressField.frame(minWidth: 130); portField; pinControls }
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) { aliasField; addressField; portField }
                    HStack { Spacer(minLength: 0); pinControls }
                }
            }
        } header: { Text("Pinned SSH Hosts (`known_hosts`)") } footer: {
            Text("Timed SSH approvals bind cryptographically to these host keys via OpenSSH 8.9+ `publickey-hostbound-v00@openssh.com`.")
        }
    }

    private var approvalsSection: some View {
        Section {
            if service.activeApprovals.isEmpty {
                Text("No active timed SSH approvals. Approvals live strictly in memory and clear immediately when the broker stops.")
                    .font(.caption).foregroundStyle(.secondary)
            } else {
                TimelineView(.everyMinute) { _ in
                    ForEach(service.activeApprovals.prefix(approvalsLimit)) { a in
                        AdaptiveSplitRow(alignment: .top, spacing: 8, verticalSpacing: 6, minSpacer: 6, leadingMinWidth: 160, trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 2) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: a.hosts.joined(separator: ", ")).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(a.hosts.joined(separator: ", "))
                                    let ttlLabel = a.secondsLeft == 0 ? "< 1 min" : "\(((a.secondsLeft + 59) / 60).formatted()) min left"
                                    CalmStatusLabel(ttlLabel, a.secondsLeft == 0 ? .attention : .ready).monospacedDigit().fixedSize()
                                }
                                Text(verbatim: "ID \(a.id) · Keys: \(a.keys.joined(separator: ", ")) · \(a.why)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        } trailing: {
                            Button("Revoke", role: .destructive) { service.revokeApproval(id: a.id) }.controlSize(.small).fixedSize()
                        }
                    }
                    PagedListFooter(total: service.activeApprovals.count, visible: $approvalsLimit, step: 20, suffix: "left")
                }
            }
        } header: { Text("Active Timed SSH Approvals") }
    }

    private var auditSection: some View {
        Section {
            if service.recentAudit.isEmpty {
                Text("No secret or SSH requests logged yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                ForEach(service.recentAudit.prefix(10)) { e in
                    HStack(spacing: 8) {
                        CalmStatusLabel(e.decision, auditTone(e.decision)).fixedSize()
                        VStack(alignment: .leading, spacing: 1) {
                            Text(verbatim: e.summary).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle).help(e.summary)
                            Text(verbatim: "\(e.kind) · \(e.host) · \(e.ts)").font(.caption2.monospacedDigit()).foregroundStyle(.tertiary).lineLimit(1).truncationMode(.middle)
                        }
                        Spacer(minLength: 0)
                    }
                }
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 8, trailingWrap: .leading) {
                HStack(spacing: 8) {
                    Button("Open audit.log") { service.openAuditLog() }.controlSize(.small).fixedSize()
                    if service.recentAudit.count > 10 {
                        Text("Showing 10 of \(service.recentAudit.count.formatted())").font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
            } trailing: {
                Text("0600 JSONL · never logs secret values · rotates at 10 MB").font(.caption2).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
            }
        } header: { Text("Audit Trail") }
    }

    private func prereqPill(_ title: String, ok: Bool, note: String) -> some View {
        HStack(spacing: 4) {
            Circle().fill(ok ? Color.green : Color.secondary.opacity(0.45)).frame(width: 6, height: 6)
            Text(title).font(.caption2.weight(.medium)).foregroundStyle(ok ? .primary : .secondary)
        }
        .padding(.horizontal, 7).padding(.vertical, 3)
        .background(Color.primary.opacity(0.055), in: Capsule())
        .tip(note)
    }

    private func auditTone(_ decision: String) -> Tone {
        if decision == "approved" { return .ready }
        if decision == "ended" { return .off }
        if decision.hasPrefix("blocked") { return .blocked }
        return .attention
    }

    private func commitHostLabel() {
        let cleaned = SecretsBroker.clean(hostLabelDraft, limit: 40)
        let nextLabel = cleaned.isEmpty ? "devbox" : cleaned
        hostLabelDraft = nextLabel
        guard nextLabel != service.policy.hostLabel else { return }
        var p = service.policy
        p.hostLabel = nextLabel
        service.savePolicy(p)
    }

    private func addVault() {
        let v = String(newVault.trimmingCharacters(in: .whitespacesAndNewlines).prefix(200))
        guard !v.isEmpty else { return }
        var p = service.policy
        if !p.allowedVaults.contains(v) { p.allowedVaults.append(v); service.savePolicy(p) }
        newVault = ""
    }

    private func addSSHKey() {
        let k = String(newSSHKey.trimmingCharacters(in: .whitespacesAndNewlines).prefix(200))
        guard !k.isEmpty else { return }
        var p = service.policy
        if !p.sshKeys.contains(k) { p.sshKeys.append(k); service.savePolicy(p) }
        newSSHKey = ""
    }
}
