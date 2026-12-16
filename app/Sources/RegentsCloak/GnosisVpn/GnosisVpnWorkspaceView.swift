import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct GnosisVpnWorkspaceView: View {
    let isVisible: Bool
    let onOpenSafeVault: () -> Void
    let onExternalURL: (URL) -> Void

    @State private var session = GnosisVpnSession.shared
    @State private var searchQuery = ""
    @State private var readyOnly = false
    @State private var pinShaInput = ""
    @State private var showBinaries = false
    @State private var showComparison = true
    @State private var copiedCommand: String?

    private var snap: GnosisVpnWorkspaceSnapshotDTO? { session.snapshot }

    private var filteredDestinations: [GnosisVpnDestinationDTO] {
        GnosisVpnDestinationFilter.apply(
            destinations: snap?.daemon.destinations ?? [],
            query: searchQuery,
            readyOnly: readyOnly
        )
    }

    private var pendingProposals: [GnosisVpnProposalDTO] {
        (snap?.proposals ?? []).filter { $0.status == "pendingOwnerApproval" }
    }

    var body: some View {
        Form {
            headerSection
            bannerSections
            if !pendingProposals.isEmpty {
                proposalsSection
            }
            destinationsSection
            fundingSection
            binaryVerificationSection
            torVsMixnetSection
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .textSelection(.enabled)
        .contentMargins(.top, 8, for: .scrollContent)
        .task(id: isVisible) {
            session.setVisible(isVisible)
        }
        .onChange(of: isVisible) { _, next in
            session.setVisible(next)
        }
        .onDisappear {
            session.setVisible(false)
        }
        .onChange(of: snap?.verification.ctlVerified) { _, verified in
            if verified == false {
                showBinaries = true
            }
        }
        .sheet(item: $session.pendingApproval) { pending in
            approvalSheet(pending)
        }
    }

    private var headerSection: some View {
        Section {
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 10, minSpacer: 12) {
                HStack(alignment: .center, spacing: 10) {
                    Circle()
                        .fill(statusDotColor)
                        .frame(width: 9, height: 9)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(
                            snap.map(GnosisVpnDisplayHelpers.statusHeadline)
                                ?? "Checking Gnosis VPN…"
                        )
                        .font(.headline)
                        Text(headerSubtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            } trailing: {
                HStack(spacing: 8) {
                    primaryTunnelAction
                    Button {
                        Task { await session.refreshStatus() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .controlSize(.small)
                    .disabled(session.busy || session.actionInFlight != nil)
                    .help("Refresh Gnosis VPN status")
                    .accessibilityLabel("Refresh Gnosis VPN status")
                }
            }

            if let conn = snap?.daemon.connection, conn.phase == "connected" {
                LabeledContent("Active exit") {
                    Text(conn.destinationId ?? "—")
                        .font(.callout.monospaced())
                        .foregroundStyle(.secondary)
                }
                if let rtt = conn.tunnelPingRttMs {
                    LabeledContent("Tunnel round-trip") {
                        Text("\(rtt) ms")
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                }
                if let pix = conn.pixPhase {
                    LabeledContent("HOPR PIX settlement") {
                        Text(pix.capitalized)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var primaryTunnelAction: some View {
        if let snap {
            let phase = snap.daemon.connection.phase
            if phase == "connected" || phase == "connecting" || phase == "reconnecting" {
                Button(session.actionInFlight == "exec:disconnect" ? "Disconnecting…" : "Disconnect") {
                    Task { await session.runDirectAction("disconnect") }
                }
                .buttonStyle(.borderedProminent)
                .tint(.red)
                .controlSize(.small)
                .disabled(!snap.posture.disconnectAllowed || session.actionInFlight != nil)
            } else if snap.daemon.reachability == "workerOffline" {
                Button(session.actionInFlight == "prepare:startWorker" ? "Preparing…" : "Start Worker") {
                    Task { await session.beginApproval(action: "startWorker") }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .disabled(!snap.posture.connectAllowed || session.actionInFlight != nil)
            } else if snap.daemon.reachability == "ready",
                      let best = snap.daemon.destinations.first(where: { $0.readyToConnect }) {
                Button("Connect \(best.displayName)") {
                    Task { await session.beginApproval(action: "connect", destinationId: best.id) }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .disabled(!snap.posture.connectAllowed || session.actionInFlight != nil)
            }
        }
    }

    @ViewBuilder
    private var bannerSections: some View {
        if let snap, let reason = snap.posture.reason, !snap.posture.connectAllowed {
            Section {
                InlineNoticeBanner(
                    text: reason,
                    title: postureBannerTitle(snap.posture.code),
                    tone: snap.posture.requiresTeardown || snap.posture.code == "in_use_by_other_user"
                        ? .attention
                        : .off,
                    symbol: snap.posture.code == "in_use_by_other_user"
                        ? "person.2.fill"
                        : "lock.fill"
                ) {
                    if snap.posture.code == "blocked_local_only"
                        || snap.posture.code == "blocked_offline"
                        || snap.posture.code == "blocked_anon_only" {
                        Button("Connection Settings") {
                            ArrivalCueStore.shared.pulse(.settingsConnections)
                            AppDelegate.current?.showSettings(on: .general)
                        }
                        .controlSize(.small)
                    } else if snap.posture.code == "binary_verification_required" {
                        Button("Verify Binaries") {
                            showBinaries = true
                        }
                        .controlSize(.small)
                    }
                }
            }
        }

        if let err = session.lastError {
            Section {
                InlineNoticeBanner(
                    text: err,
                    title: "Action could not complete",
                    tone: .attention,
                    symbol: "exclamationmark.triangle.fill"
                ) {
                    Button("Dismiss") { session.lastError = nil }
                        .controlSize(.small)
                }
            }
        }

        if let note = session.lastNotice {
            Section {
                InlineNoticeBanner(text: note, tone: .ready, symbol: "checkmark.circle.fill") {
                    Button("Dismiss") { session.lastNotice = nil }
                        .controlSize(.small)
                }
            }
        }
    }

    private var proposalsSection: some View {
        Section("Agent Proposals (Owner Approval Required)") {
            ForEach(pendingProposals) { prop in
                AdaptiveSplitRow(alignment: .center, verticalSpacing: 8, minSpacer: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(
                            prop.action == "disconnect"
                                ? "Disconnect Gnosis VPN"
                                : "Connect to \(prop.destinationId ?? "exit")"
                        )
                        .font(.callout.weight(.medium))
                        Text("\(prop.proposedBy) · \(prop.rationale)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                } trailing: {
                    HStack(spacing: 6) {
                        Button("Dismiss") {
                            Task { await session.dismissProposal(prop.proposalId) }
                        }
                        .controlSize(.small)
                        .disabled(session.actionInFlight != nil)

                        Button("Review…") {
                            Task {
                                if prop.action == "disconnect" {
                                    await session.runDirectAction(
                                        "disconnect",
                                        sourceProposalId: prop.proposalId
                                    )
                                } else {
                                    await session.beginApproval(
                                        action: "connect",
                                        destinationId: prop.destinationId,
                                        sourceProposalId: prop.proposalId
                                    )
                                }
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(session.actionInFlight != nil)
                    }
                }
            }
        }
    }

    private var destinationsSection: some View {
        let allCount = snap?.daemon.destinations.count ?? 0
        return Section {
            if allCount > 5 {
                AdaptiveSplitRow(alignment: .center, verticalSpacing: 8, minSpacer: 8) {
                    TextField("Filter exits by city, country, or ID", text: $searchQuery)
                        .textFieldStyle(.roundedBorder)
                } trailing: {
                    Toggle("Ready only", isOn: $readyOnly)
                        .toggleStyle(.checkbox)
                        .controlSize(.small)
                }
            }

            if filteredDestinations.isEmpty {
                Text(
                    allCount == 0
                        ? "No HOPR exit nodes reported yet. Start your worker after verifying gnosis_vpn-ctl."
                        : "No exit nodes match \"\(searchQuery)\"."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(filteredDestinations) { dest in
                            destinationRow(dest)
                            if dest.id != filteredDestinations.last?.id {
                                Divider()
                            }
                        }
                    }
                }
                .frame(maxHeight: allCount > 5 ? 280 : .infinity)
            }
        } header: {
            Text(allCount > 0 ? "HOPR Exit Nodes (\(filteredDestinations.count) of \(allCount))" : "HOPR Exit Nodes")
        }
    }

    private func destinationRow(_ dest: GnosisVpnDestinationDTO) -> some View {
        AdaptiveSplitRow(alignment: .center, verticalSpacing: 8, minSpacer: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(dest.displayName)
                        .font(.callout.weight(dest.isActive ? .semibold : .regular))
                    if let country = dest.country {
                        Text(country)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if dest.isActive {
                        Text("Active")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.green)
                    }
                }
                Text(destinationMetadataLine(dest))
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } trailing: {
            HStack(spacing: 6) {
                Button("Probe") {
                    Task { await session.runDirectAction("quickProbe", destinationId: dest.id) }
                }
                .controlSize(.small)
                .disabled(!(snap?.posture.connectAllowed ?? false) || session.actionInFlight != nil)

                Button(dest.isActive ? "Reconnect" : "Connect") {
                    Task { await session.beginApproval(action: "connect", destinationId: dest.id) }
                }
                .controlSize(.small)
                .disabled(
                    !(snap?.posture.connectAllowed ?? false)
                        || !dest.readyToConnect
                        || session.actionInFlight != nil
                )
            }
        }
        .padding(.vertical, 6)
    }

    private var fundingSection: some View {
        let funding = snap?.daemon.funding
        return Section("Gnosis Chain Safe & HOPR Funding") {
            LabeledContent("Network") {
                Text("\(funding?.chainName ?? "Gnosis Chain") (Chain \(funding?.chainId ?? 100))")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            LabeledContent("Readiness") {
                Text(funding?.summary ?? "Start your worker to read Safe and HOPR balances.")
                    .font(.callout)
                    .foregroundStyle(funding?.readiness == "needsFunding" ? .orange : .secondary)
                    .multilineTextAlignment(.trailing)
            }
            if let safe = funding?.safeAddress {
                addressRow(label: "Gnosis Safe", address: safe)
            }
            if let node = funding?.nodeAddress {
                addressRow(label: "HOPR Node", address: node)
            }
            if let xdai = funding?.nodeXdaiDisplay {
                LabeledContent("Node gas") {
                    Text(xdai).monospacedDigit().foregroundStyle(.secondary)
                }
            }
            if let hopr = funding?.safeWxhoprDisplay {
                LabeledContent("Safe balance") {
                    Text(hopr).monospacedDigit().foregroundStyle(.secondary)
                }
            }
            if let pix = funding?.pixPoolWxhoprDisplay {
                LabeledContent("PIX mixnet pool") {
                    Text(pix).monospacedDigit().foregroundStyle(.secondary)
                }
            }
            if let channels = funding?.channelsOutCount, channels > 0 {
                LabeledContent("Outbound HOPR channels") {
                    Text("\(channels)").monospacedDigit().foregroundStyle(.secondary)
                }
            }
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 6, minSpacer: 8) {
                Text(
                    "Review and sign Gnosis Safe v1.4.1 transactions manually inside Private Funds; Cloak never spends funds automatically."
                )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } trailing: {
                Button("Open Safe Vault") {
                    onOpenSafeVault()
                }
                .controlSize(.small)
            }
        }
    }

    private func addressRow(label: String, address: String) -> some View {
        LabeledContent(label) {
            HStack(spacing: 6) {
                Text(GnosisVpnDisplayHelpers.shortMiddle(address))
                    .font(.callout.monospaced())
                    .foregroundStyle(.secondary)
                    .help(address)
                Button("Copy") {
                    copyToClipboard(address, key: label)
                }
                .controlSize(.small)
            }
        }
    }

    private var binaryVerificationSection: some View {
        let report = snap?.verification
        return Section {
            DisclosureGroup(
                isExpanded: Binding(
                    get: { showBinaries || !(report?.ctlVerified ?? true) },
                    set: { showBinaries = $0 }
                )
            ) {
                if let report {
                    ForEach(report.binaries) { bin in
                        VStack(alignment: .leading, spacing: 3) {
                            AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                                Text(bin.binaryName).font(.callout.monospaced())
                            } trailing: {
                                Text(GnosisVpnDisplayHelpers.binaryStateLabel(bin.state))
                                    .font(.caption)
                                    .foregroundStyle(bin.state == "hashMismatch" ? .red : .secondary)
                            }
                            Text(bin.privilegeSummary)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                            if let path = bin.resolvedPath {
                                Text(path)
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                            if let sha = bin.observedSha256 {
                                Text("SHA-256: \(GnosisVpnDisplayHelpers.shortMiddle(sha, head: 14, tail: 10))")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .padding(.vertical, 3)
                    }

                    if let ctl = report.binaries.first(where: { $0.role == "ctl" }),
                       let path = ctl.resolvedPath,
                       ctl.state != "notInstalled" {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Pin gnosis_vpn-ctl SHA-256")
                                .font(.caption.weight(.medium))
                            TextField("Paste verified 64-char SHA-256 checksum", text: $pinShaInput)
                                .textFieldStyle(.roundedBorder)
                                .font(.caption.monospaced())
                            HStack(spacing: 8) {
                                Button("Confirm & Pin SHA-256") {
                                    Task {
                                        await session.pinBinary(
                                            role: "ctl",
                                            path: path,
                                            expectedSha256: pinShaInput
                                        )
                                        pinShaInput = ""
                                    }
                                }
                                .buttonStyle(.borderedProminent)
                                .controlSize(.small)
                                .disabled(pinShaInput.trimmingCharacters(in: .whitespacesAndNewlines).count < 64)

                                if ctl.pinnedSha256 != nil {
                                    Button("Remove Pin") {
                                        Task { await session.unpinBinary(role: "ctl") }
                                    }
                                    .controlSize(.small)
                                }
                            }
                        }
                        .padding(.top, 4)
                    }

                    installGuideWell(report.installGuide)
                }
            } label: {
                LabeledContent("Verified Binaries & Install") {
                    Text(report?.ctlVerified == true ? "gnosis_vpn-ctl pinned" : "Setup required")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private func installGuideWell(_ guide: GnosisVpnInstallGuideDTO) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(guide.summary)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            VStack(alignment: .leading, spacing: 8) {
                ForEach(guide.steps) { step in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text("# \(step.label)")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.white.opacity(0.65))
                            Spacer(minLength: 8)
                            Button(copiedCommand == step.label ? "Copied" : "Copy") {
                                copyToClipboard(step.command, key: step.label)
                            }
                            .controlSize(.mini)
                        }
                        Text("$ \(step.command)")
                            .font(.caption2.monospaced())
                            .foregroundStyle(.white.opacity(0.92))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(red: 0.08, green: 0.09, blue: 0.13), in: RoundedRectangle(cornerRadius: 10))
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(Color.white.opacity(0.1), lineWidth: 1)
            )

            HStack(spacing: 14) {
                if let genesis = URL(string: guide.genesisUrl) {
                    Button {
                        onExternalURL(genesis)
                    } label: {
                        Label("Gnosis VPN Genesis ↗", systemImage: "arrow.up.right")
                            .font(.caption)
                    }
                    .buttonStyle(.link)
                }
                if let rel = URL(string: guide.releasesUrl) {
                    Button {
                        onExternalURL(rel)
                    } label: {
                        Label("Official Releases v\(guide.latestReleaseVersion) ↗", systemImage: "arrow.up.right")
                            .font(.caption)
                    }
                    .buttonStyle(.link)
                }
            }
        }
        .padding(.top, 6)
    }

    private var torVsMixnetSection: some View {
        Section {
            DisclosureGroup("Cloak Tor vs. Gnosis VPN (HOPR Mixnet)", isExpanded: $showComparison) {
                if let notice = snap?.boundaryNotice {
                    Text(notice)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.bottom, 4)
                }
                ForEach(snap?.torVsMixnet ?? []) { row in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.dimension)
                            .font(.caption.weight(.semibold))
                        Text("Cloak Tor: \(row.cloakTor)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Text("Gnosis VPN: \(row.gnosisVpnHopr)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.vertical, 3)
                }
            }
        }
    }

    private func approvalSheet(_ pending: PendingGnosisVpnApproval) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Confirm Gnosis VPN Action")
                .font(.title3.weight(.semibold))
            Text(pending.review.summary)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)

            GroupBox {
                VStack(alignment: .leading, spacing: 6) {
                    LabeledContent("Operation") {
                        Text(pending.review.binding.operationKind).font(.caption.monospaced())
                    }
                    LabeledContent("Destination") {
                        Text(pending.review.binding.destination).font(.caption.monospaced())
                    }
                    LabeledContent("Policy epoch") {
                        Text("\(pending.review.binding.policyEpoch)").monospacedDigit()
                    }
                    LabeledContent("Approval digest") {
                        Text(GnosisVpnDisplayHelpers.shortMiddle(pending.review.bindingSha256, head: 16, tail: 8))
                            .font(.caption.monospaced())
                    }
                }
                .padding(4)
            }

            Text(pending.review.privilegeNotice)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack {
                Spacer()
                Button("Cancel") {
                    session.pendingApproval = nil
                }
                Button(session.actionInFlight != nil ? "Running…" : "Approve & Execute") {
                    Task { await session.confirmPendingApproval() }
                }
                .buttonStyle(.borderedProminent)
                .disabled(session.actionInFlight != nil)
            }
        }
        .padding(20)
        .frame(minWidth: 320, idealWidth: 460)
        .textSelection(.enabled)
    }

    private var statusDotColor: Color {
        guard let snap else { return .secondary }
        if snap.daemon.reachability == "inUseByOtherUser" { return .orange }
        if snap.daemon.connection.phase == "connected" {
            return snap.daemon.connection.stalled ? .orange : .green
        }
        if snap.daemon.connection.phase == "connecting" || snap.daemon.connection.phase == "reconnecting" {
            return .orange
        }
        return .secondary
    }

    private var headerSubtitle: String {
        guard let snap else { return "Inspecting local verified binaries and daemon socket." }
        if let msg = snap.daemon.message, !msg.isEmpty {
            return msg
        }
        if snap.daemon.connection.phase == "connected" {
            return "Machine-wide HOPR mixnet tunnel active · Cloak Tor stays app-scoped."
        }
        return "Decentralized HOPR mixnet VPN · separate from Cloak's app-scoped Tor."
    }

    private func postureBannerTitle(_ code: String) -> String {
        switch code {
        case "blocked_offline": "Paused by Offline Session"
        case "blocked_local_only": "Off under Local only"
        case "blocked_anon_only": "Separate from Anon only (Tor)"
        case "in_use_by_other_user": "Active for another user"
        case "other_vpn_active": "Another VPN is active"
        case "binary_verification_required": "Binary SHA-256 pin required"
        default: "Gnosis VPN notice"
        }
    }

    private func destinationMetadataLine(_ dest: GnosisVpnDestinationDTO) -> String {
        var parts: [String] = ["\(dest.hops)-hop", dest.healthState.replacingOccurrences(of: "_", with: " ")]
        if let pct = dest.percentOfBest {
            parts.append("\(pct)% path")
        }
        if let rtt = dest.quickProbeRttMs {
            parts.append("\(rtt) ms")
        }
        if let avail = dest.slotsAvailable, let total = dest.slotsTotal {
            parts.append("\(avail)/\(total) slots")
        }
        return parts.joined(separator: " · ")
    }

    private func copyToClipboard(_ value: String, key: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(value, forType: .string)
        copiedCommand = key
        Task {
            try? await Task.sleep(for: .seconds(1.6))
            if copiedCommand == key {
                copiedCommand = nil
            }
        }
    }
}
