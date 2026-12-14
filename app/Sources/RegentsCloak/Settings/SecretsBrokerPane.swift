// Native macOS UI for Cloak Secrets & SSH Broker.
// Built on nearai/op-broker (MIT License) — https://github.com/nearai/op-broker.

import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct SecretsBrokerPane: View {
    @Bindable var settings: AppSettings
    @Bindable var service: SecretsBrokerService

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
    @FocusState private var hostLabelFocused: Bool

    private var remoteAllowed: Bool { settings.effectiveSecurityProfile.allowsCloudIntegrations }

    private var remoteBlockedReason: String {
        settings.offlineSessionEnforced
            ? "Disabled while Offline Session is enabled."
            : "Requires \(SecurityProfile.privateCloud.title) in Settings → General."
    }

    var body: some View {
        Form {
            statusSection
            targetsSection
            policySection
            knownHostsSection
            approvalsSection
            auditSection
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
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "key.viewfinder")
                    .font(.title3).foregroundStyle(.tint)
                    .frame(width: 32, height: 32)
                    .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text("Secrets & SSH Broker").font(.headline)
                        StatusPill(service.isRunning ? "Running" : "Stopped", service.isRunning ? .ready : .off)
                        if service.policy.error != nil { StatusPill("Policy error", .attention) }
                    }
                    Text("Touch ID approval on this Mac for 1Password secrets, hostbound SSH keys, and Git signing — zero plaintext credentials stored on agents or remote VMs.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                HStack(spacing: 6) {
                    if service.isRunning {
                        Button("Stop") { service.stopBroker() }.controlSize(.small)
                        Button("Revoke Approvals") { service.revokeAllApprovals() }
                            .controlSize(.small).disabled(service.activeApprovals.isEmpty)
                            .tip("Immediately clears all in-memory timed SSH and cached approvals.")
                    } else {
                        Button("Start Broker") { service.startBroker() }.buttonStyle(.cloakProminent).controlSize(.small)
                    }
                    Button { service.refresh() } label: { Image(systemName: "arrow.clockwise").font(.caption) }
                        .controlSize(.small).accessibilityLabel("Refresh broker status").tip("Refresh prerequisites, policy, and audit trail.")
                }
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
                Label("Failing closed (0 vaults / 0 keys): \(err)", systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let busy = service.busyMessage {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text(busy).font(.caption).foregroundStyle(.secondary) }
            }
            if let msg = service.statusMessage {
                Text(verbatim: msg).font(.caption).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true)
            }
            if let err = service.errorMessage {
                Text(verbatim: err).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }

            DisclosureGroup("Local Socket Paths & Directory", isExpanded: $showSockets) {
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
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Local Agents on This Mac").font(.callout.weight(.medium))
                    Text("Installs `op-remote` and `git-ssh-sign` into `~/.local/bin` and links `~/.op-broker` sockets. Works offline in Local-only mode.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                Button(service.localCLIInstalled ? "Reinstall Local CLI" : "Install Local CLI") { service.installLocalCLI() }.controlSize(.small)
                Button(copiedSnippet ? "Copied" : "Copy Agent Prompt") {
                    Clipboard.copy(SecretsBrokerService.agentInstructionsSnippet)
                    copiedSnippet = true
                    Task { try? await Task.sleep(for: .seconds(1.5)); copiedSnippet = false }
                }.controlSize(.small).tip("Copy the CLAUDE.md / AGENTS.md snippet from nearai/op-broker.")
            }

            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text("Remote Linux / Cloud VM (Reverse SSH Tunnel)").font(.callout.weight(.medium))
                    StatusPill(service.tunnelState.badgeTitle, service.tunnelState.badgeTone)
                    Spacer()
                }
                let trimmedHost = service.remoteHost.trimmingCharacters(in: .whitespacesAndNewlines)
                let hostInvalid = !trimmedHost.isEmpty && (trimmedHost.hasPrefix("-") || trimmedHost.contains(where: \.isWhitespace))
                let noPrereq = service.opCLIPath == nil && !service.onePasswordAgentAvailable
                HStack(spacing: 8) {
                    TextField("SSH host alias", text: $service.remoteHost, prompt: Text("SSH host alias (e.g. devbox)"))
                        .labelsHidden().textFieldStyle(.roundedBorder)
                        .tip("Host alias or user@host from ~/.ssh/config. Tunnel runs with ForwardAgent=no and ControlMaster=no.")
                    if service.tunnelState.isActive {
                        Button("Stop Tunnel") { service.stopTunnel() }.controlSize(.small)
                    } else {
                        Button("Start Tunnel") { service.startTunnel() }
                            .buttonStyle(.cloakProminent).controlSize(.small)
                            .disabled(!remoteAllowed || trimmedHost.isEmpty || hostInvalid || noPrereq)
                            .tip(!remoteAllowed ? remoteBlockedReason : (hostInvalid ? "Host alias cannot start with '-' or contain whitespace." : (noPrereq ? "Install 1Password CLI or enable the 1Password SSH Agent first." : "Opens a hardened reverse SSH tunnel forwarding only secrets.sock and agent.sock.")))
                    }
                    Button("Install Remote CLI…") { service.installOnRemoteHost(service.remoteHost) }
                        .controlSize(.small)
                        .disabled(!remoteAllowed || service.busyMessage != nil || trimmedHost.isEmpty || hostInvalid)
                        .tip(!remoteAllowed ? remoteBlockedReason : (hostInvalid ? "Host alias cannot start with '-' or contain whitespace." : "Installs op-remote, op symlink, and git-ssh-sign into ~/.local/bin on the remote host."))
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
                    .frame(maxWidth: 180)
                    .focused($hostLabelFocused)
                    .onSubmit(commitHostLabel)
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Allowed 1Password vaults").font(.callout)
                    InfoButton("Allowed Vaults", note: "Empty fails closed (no vaults allowed). Use explicit vault names like Agents; \"*\" allows any vault (still Touch ID gated).")
                }
                if service.policy.allowedVaults.isEmpty {
                    Text("None (fail-closed). Add a vault name such as Agents.").font(.caption).foregroundStyle(.secondary)
                } else {
                    TMFlowLayout(spacing: 6) {
                        ForEach(service.policy.allowedVaults, id: \.self) { vault in
                            HStack(spacing: 4) {
                                Text(verbatim: vault)
                                    .font(.caption.monospaced())
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .tip(vault)
                                Button {
                                    var p = service.policy; p.allowedVaults.removeAll { $0 == vault }; service.savePolicy(p)
                                } label: { Image(systemName: "xmark.circle.fill").font(.caption2).foregroundStyle(.secondary) }
                                    .buttonStyle(.plain).fixedSize().accessibilityLabel("Remove vault \(vault)")
                            }
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(Color.primary.opacity(0.06), in: Capsule())
                        }
                    }
                }
                HStack(spacing: 6) {
                    TextField("Vault name", text: $newVault, prompt: Text("Vault name (e.g. Agents)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).onSubmit(addVault)
                    Button("Add Vault", action: addVault).controlSize(.small).disabled(newVault.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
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
                    ForEach(service.policy.sshKeys, id: \.self) { keyName in
                        let ks = service.policy.keySettings[keyName] ?? .init()
                        HStack(spacing: 8) {
                            Image(systemName: ks.gitSigningOnly ? "signature" : "key").font(.caption).foregroundStyle(.secondary)
                            Text(verbatim: keyName)
                                .font(.callout.monospaced())
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .tip(keyName)
                            Spacer(minLength: 6)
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
                HStack(spacing: 6) {
                    TextField("SSH key title", text: $newSSHKey, prompt: Text("1Password SSH key title (e.g. devbox-ssh)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).onSubmit(addSSHKey)
                    Button("Add Key", action: addSSHKey).controlSize(.small).disabled(newSSHKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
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
            Text("Hot-reloaded and strictly validated on every request. Invalid or missing policy fails closed.")
        }
    }

    private var knownHostsSection: some View {
        Section {
            if service.knownHosts.isEmpty {
                Text("No pinned hosts yet. Pin ED25519 host keys here to allow hostbound timed SSH approvals (`op ssh-request`).")
                    .font(.caption).foregroundStyle(.secondary)
            } else {
                ForEach(service.knownHosts) { host in
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: host.alias).font(.callout.weight(.medium))
                            Text(verbatim: "\(host.keyType) · \(host.fingerprint)").font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        }
                        Spacer(minLength: 6)
                        Button { service.removeKnownHost(alias: host.alias) } label: { Image(systemName: "trash").font(.caption).foregroundStyle(.secondary) }
                            .buttonStyle(.borderless).accessibilityLabel("Remove pinned host \(host.alias)")
                    }
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    TextField("Alias", text: $hostAlias, prompt: Text("Alias (e.g. web01)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 90, maxWidth: 140)
                    TextField("Host or IP", text: $hostAddress, prompt: Text("Host or IP"))
                        .labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 120)
                    TextField("Port", text: $hostPort, prompt: Text("22"))
                        .labelsHidden().textFieldStyle(.roundedBorder).frame(width: 56)
                }
                let trimmedAddr = hostAddress.trimmingCharacters(in: .whitespacesAndNewlines)
                let scanRemoteBlocked = !remoteAllowed && !trimmedAddr.isEmpty && !["127.0.0.1", "localhost", "::1"].contains(trimmedAddr.lowercased())
                AdaptiveSplitRow(trailingWrap: .trailing) {
                    Toggle("Replace existing key", isOn: $hostReplace).toggleStyle(.checkbox).controlSize(.small)
                } trailing: {
                    Button("Scan & Pin") {
                        service.addKnownHost(alias: hostAlias, address: hostAddress, port: hostPort, replace: hostReplace) {
                            hostAlias = ""; hostAddress = ""; hostPort = ""
                        }
                    }
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(hostAlias.trimmingCharacters(in: .whitespaces).isEmpty || trimmedAddr.isEmpty || service.busyMessage != nil || scanRemoteBlocked)
                    .tip(scanRemoteBlocked ? remoteBlockedReason : "Scans and pins the host's ED25519 SSH key.")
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
                    ForEach(service.activeApprovals) { a in
                        AdaptiveSplitRow(trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 2) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: a.hosts.joined(separator: ", "))
                                        .font(.callout.weight(.medium))
                                        .lineLimit(2)
                                        .fixedSize(horizontal: false, vertical: true)
                                    let ttlLabel = a.secondsLeft == 0 ? "< 1 min" : "\(((a.secondsLeft + 59) / 60).formatted()) min left"
                                    StatusPill(ttlLabel, a.secondsLeft == 0 ? .attention : .ready)
                                        .monospacedDigit()
                                        .fixedSize()
                                }
                                Text(verbatim: "ID \(a.id) · Keys: \(a.keys.joined(separator: ", ")) · \(a.why)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        } trailing: {
                            Button("Revoke", role: .destructive) { service.revokeApproval(id: a.id) }
                                .controlSize(.small)
                                .fixedSize()
                        }
                    }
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
                        StatusPill(e.decision, auditTone(e.decision))
                        VStack(alignment: .leading, spacing: 1) {
                            Text(verbatim: e.summary).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                            Text(verbatim: "\(e.kind) · \(e.host) · \(e.ts)").font(.caption2.monospacedDigit()).foregroundStyle(.tertiary)
                        }
                        Spacer(minLength: 0)
                    }
                }
            }
            HStack(spacing: 8) {
                Button("Open audit.log") { service.openAuditLog() }.controlSize(.small).fixedSize()
                if service.recentAudit.count > 10 {
                    Text("Showing 10 of \(service.recentAudit.count.formatted())")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Text("0600 JSONL · never logs secret values · rotates at 10 MB").font(.caption2).foregroundStyle(.tertiary)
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
