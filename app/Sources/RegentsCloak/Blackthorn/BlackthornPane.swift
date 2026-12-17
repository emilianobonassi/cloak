import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

struct BlackthornPane: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    let isVisible: Bool
    let showFunds: () -> Void

    @State private var store = BlackthornStore.shared
    @State private var portDraft = "8000"
    @State private var dailyCapDraft = "10.00"
    @State private var receiptSearch = ""
    @State private var showChecks = false
    @State private var showAdvanced = false
    @State private var confirmClearReceipts = false
    @State private var copiedCommand: String?
    @State private var pendingExternalURL: URL?

    private static let portalURL = URL(string: "https://www.arcium.com/blackthorn/portal")!
    private static let docsURL = URL(string: "https://docs.arcium.com/blackthorn")!
    private static let transparencyURL = URL(string: "https://github.com/arcium-hq/blackthorn-transparency")!

    private var torRunning: Bool {
        supervisor.phase == .running && supervisor.torSocket != nil
    }

    private var networkAllowed: Bool {
        settings.effectiveSecurityProfile == .privateCloud && !settings.offlineSessionEnforced
    }

    private var selectedModelID: String {
        let saved = settings.compatModel(for: .blackthorn).trimmingCharacters(in: .whitespacesAndNewlines)
        if !saved.isEmpty {
            return saved
        }
        return store.snapshot?.state.config.selectedModelId ?? "qwen4-35b-a3b-bllm"
    }

    private var allModelIDs: [String] {
        var ids: [String] = []
        let live = store.snapshot?.state.lastBridgeModels ?? []
        let known = store.snapshot?.knownModels.map(\.id) ?? ["qwen4-35b-a3b-bllm", "qwen3.8-27b-bllm"]
        for id in live + known + [selectedModelID] {
            if !ids.contains(id) {
                ids.append(id)
            }
        }
        return ids
    }

    private var filteredReceipts: [BlackthornReceiptDTO] {
        let all = store.snapshot?.state.receipts ?? []
        let q = receiptSearch.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return all }
        return all.filter { r in
            r.model.lowercased().contains(q)
                || r.gpuHardware.lowercased().contains(q)
                || (r.policySha256 ?? "").lowercased().contains(q)
        }
    }

    var body: some View {
        let ctx = SettingsView.CloudPrivacyTaxonomy.Context(settings: settings, torRunning: torRunning)
        Group {
            PrivateCloudBrandHeader(spec: .blackthorn, showFunds: showFunds)

            if settings.blackthornTor && !torRunning {
                Section {
                    InlineStartTorBanner(
                        message: "Tor is enabled for Blackthorn attestation checks, and Tor is stopped.",
                        supervisor: supervisor,
                        settings: settings
                    )
                }
            }

            Section {
                PrivacyFactMatrixView(providerID: "blackthorn", context: ctx)
            }

            Section {
                CloudAPIKeyRow(
                    ops: .forCompat(
                        id: "blackthorn",
                        keychain: .blackthorn,
                        route: .blackthorn,
                        label: "Arcium Blackthorn",
                        allowNetwork: networkAllowed,
                        torBlocked: false,
                        chutesE2EE: false
                    )
                )
            } footer: {
                HStack(spacing: 4) {
                    Text("Kept in macOS Keychain. Get keys and credits in the")
                    Button("Blackthorn Portal ↗") {
                        pendingExternalURL = Self.portalURL
                    }
                    .buttonStyle(.link)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }

            modelAndBridgeSection
            attestationSection
            terminalSetupSection
            limitsAndReceiptsSection
        }
        .textSelection(.enabled)
        .cloakExternalBrowserSheet($pendingExternalURL)
        .task(id: "\(isVisible)-\(settings.effectiveSecurityProfile.rawValue)-\(settings.offlineSessionEnforced)-\(torRunning)") {
            guard isVisible else { return }
            await store.refreshStatus(settings: settings, torRunning: torRunning)
            syncDrafts()
        }
        .onChange(of: isVisible) { _, visible in
            guard visible else { return }
            Task {
                await store.refreshStatus(settings: settings, torRunning: torRunning)
                syncDrafts()
            }
        }
        .alert("Clear Blackthorn receipt list?", isPresented: $confirmClearReceipts) {
            Button("Clear Receipts", role: .destructive) {
                Task { await store.clearReceipts(settings: settings, torRunning: torRunning) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Removes displayed receipts only. Your durable daily spend accounting stays intact.")
        }
    }

    private var modelAndBridgeSection: some View {
        Section("Model & Local Sealing Bridge") {
            SettingsMenuRow(
                "Model",
                value: selectedModelID,
                selection: Binding(
                    get: { selectedModelID },
                    set: { next in
                        Task {
                            await store.saveConfig(
                                settings: settings,
                                torRunning: torRunning,
                                selectedModelID: next
                            )
                        }
                    }
                ),
                note: "Text-only sealed models · 262,144-token context · GPU prefix caching"
            ) {
                ForEach(allModelIDs, id: \.self) { id in
                    Text(verbatim: id).tag(id)
                }
            }

            Row(
                "Local bridge",
                note: store.bridgeProbe?.detail
                    ?? "Connects to blackthorn serve on 127.0.0.1:\(settings.blackthornPort) for local AES-256-GCM sealing."
            ) {
                HStack(spacing: 8) {
                    if let probe = store.bridgeProbe {
                        CalmStatusLabel(probe.reachable ? "Reachable" : "Offline", probe.reachable ? .ready : .attention)
                    }
                    Button(store.busyOp == "probe" ? "Checking…" : "Test Bridge") {
                        Task { await store.probeLocalBridge(settings: settings, torRunning: torRunning) }
                    }
                    .controlSize(.small)
                    .disabled(!networkAllowed || store.busyOp != nil)
                }
            }
        }
    }

    private var attestationSection: some View {
        Section {
            Row(
                "GPU-only MPC & CC",
                note: "Verifies bt-api.arcium.com/v1/attestation/policy against Arcium's Sigstore Rekor transparency log."
            ) {
                HStack(spacing: 8) {
                    if let att = store.snapshot?.state.lastAttestation {
                        CalmStatusLabel(att.verified ? "Verified" : "Mismatch", att.verified ? .ready : .attention)
                    }
                    Button(store.busyOp == "verify" ? "Verifying…" : "Verify Attestation") {
                        Task {
                            await store.verifyLiveAttestation(
                                settings: settings,
                                torSocket: supervisor.torSocket
                            )
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(!networkAllowed || (settings.blackthornTor && !torRunning) || store.busyOp != nil)
                }
            }

            if let err = store.errorMessage {
                Text(verbatim: err)
                    .font(.caption)
                    .foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let note = store.statusBanner {
                Text(verbatim: note)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let att = store.snapshot?.state.lastAttestation {
                LabeledContent("CPU TEE in trust chain") {
                    Text("None (GPU CC + 3-party MPC only)").foregroundStyle(.secondary)
                }
                LabeledContent("Gateway policy SHA-256") {
                    Text(verbatim: shortHash(att.policy.policySha256))
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                }
                LabeledContent("GPU root SHA-384") {
                    Text(verbatim: shortHash(att.policy.gpuRootSha384))
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                }
                LabeledContent("Pinned engine writes") {
                    Text(verbatim: "\(att.policy.pinnedProgramWrites) program · \(att.policy.pinnedLaunchWrites) launch")
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                }
                if let weights = att.policy.modelWeightsSha256 {
                    LabeledContent("Model weights digest") {
                        Text(verbatim: shortHash(weights))
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                    }
                }
                LabeledContent("MPC party roster") {
                    Text(verbatim: "\(att.mpcPartyCount)/3 pinned Ed25519 keys")
                        .foregroundStyle(.secondary)
                }
                if let rekor = att.rekorLogIndex {
                    LabeledContent("Sigstore Rekor entry") {
                        Text(verbatim: "#\(rekor)")
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                    }
                }
                SettingsDisclosureButton(
                    title: "Checks (\(att.checks.count + att.cliChecks.count))",
                    isExpanded: $showChecks
                )
                if showChecks {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(att.checks + att.cliChecks) { chk in
                            HStack(alignment: .top, spacing: 6) {
                                Image(systemName: chk.ok ? "checkmark.circle.fill" : "xmark.circle.fill")
                                    .foregroundStyle(chk.ok ? .green : .red)
                                    .font(.caption)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(verbatim: chk.name).font(.caption.weight(.medium))
                                    Text(verbatim: chk.detail)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                    }
                    .padding(.vertical, 2)
                }
            }
        } header: {
            Text("Attestation & Transparency")
        } footer: {
            HStack(spacing: 12) {
                Button("Arcium Blackthorn Docs ↗") {
                    pendingExternalURL = Self.docsURL
                }
                .buttonStyle(.link)
                Button("Sigstore Transparency Log ↗") {
                    pendingExternalURL = Self.transparencyURL
                }
                .buttonStyle(.link)
            }
            .font(.caption)
        }
    }

    private var terminalSetupSection: some View {
        let port = settings.blackthornPort
        let serveCmd = port == 8000 ? "blackthorn serve" : "blackthorn serve --port \(port)"
        let installCmd =
            "v=$(curl -fsS https://bin.arcium.com/download/blackthorn/latest) && "
            + "curl -fsSLo blackthorn \"https://bin.arcium.com/download/blackthorn/"
            + "blackthorn_$(uname -m | sed s/arm64/aarch64/)_macos_$v\" && chmod +x blackthorn"
        let doorPort = AppSettings.doorPort(in: .standard)
        let agentCmd = "export OPENAI_BASE_URL=http://127.0.0.1:\(doorPort)/v1"

        return Section("CLI Bridge & Coding Agents") {
            LabeledContent("blackthorn CLI") {
                Text(verbatim: store.snapshot?.cli.installed == true
                    ? (store.snapshot?.cli.version ?? "Installed")
                    : "Not detected on PATH")
                    .foregroundStyle(.secondary)
            }
            commandWellRow(
                label: "1. Install CLI",
                command: installCmd,
                key: "install"
            )
            commandWellRow(
                label: "2. Log in & run local sealing bridge",
                command: "blackthorn login && \(serveCmd)",
                key: "serve"
            )
            commandWellRow(
                label: "3. Point coding agents at Cloak Incognito",
                command: agentCmd,
                key: "agent"
            )
        }
    }

    private var limitsAndReceiptsSection: some View {
        Section {
            SettingsDisclosureButton(title: "Bridge Port, Spend Caps & Receipts", isExpanded: $showAdvanced)
            if showAdvanced {
                Toggle(
                    "Route remote attestation over Tor",
                    isOn: Binding(
                        get: { settings.blackthornTor },
                        set: { next in
                            Task {
                                await store.saveConfig(
                                    settings: settings,
                                    torRunning: torRunning,
                                    viaTorAttestation: next
                                )
                            }
                        }
                    )
                )
                Toggle(
                    isOn: Binding(
                        get: { settings.blackthornRequireAttestation },
                        set: { next in
                            Task {
                                await store.saveConfig(
                                    settings: settings,
                                    torRunning: torRunning,
                                    requireVerifiedAttestation: next
                                )
                            }
                        }
                    )
                ) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Require verified attestation")
                        Text("Flags readiness when live GPU-CC and Sigstore checks have not passed.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                LabeledContent("Bridge port (127.0.0.1)") {
                    TextField("8000", text: $portDraft)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 96)
                }
                LabeledContent("Daily local cap (USD)") {
                    TextField("10.00", text: $dailyCapDraft)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 96)
                }
                HStack {
                    if let spend = store.snapshot?.spend {
                        let spentLabel = formatUSD(spend.settledTodayMicroUsd)
                        let cachedLabel = spend.totalCachedTokens.formatted()
                        Text(verbatim: "Today: \(spentLabel) · GPU cached: \(cachedLabel) tok")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                    Spacer()
                    Button("Save Limits") {
                        savePortAndCap()
                    }
                    .controlSize(.small)
                    .disabled(store.busyOp != nil)
                }

                let receipts = store.snapshot?.state.receipts ?? []
                if receipts.count > 5 {
                    TextField("Filter receipts by model, GPU, or policy…", text: $receiptSearch)
                        .textFieldStyle(.roundedBorder)
                }
                if filteredReceipts.isEmpty {
                    Text("No Blackthorn receipts recorded yet.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 6) {
                            ForEach(filteredReceipts) { r in
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(verbatim: r.model).font(.caption.weight(.medium))
                                        Text(verbatim: "\(r.gpuHardware) · \(r.mpcPartyCount)-MPC · cached \(r.cachedPromptTokens) tok")
                                            .font(.caption2.monospaced())
                                            .foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Text(verbatim: formatUSD(r.estimatedMicroUsd))
                                        .font(.caption.monospacedDigit())
                                }
                                Divider()
                            }
                        }
                    }
                    .frame(maxHeight: 200)
                }
                if !receipts.isEmpty {
                    HStack {
                        Spacer()
                        Button("Clear Receipt List…", role: .destructive) {
                            confirmClearReceipts = true
                        }
                        .controlSize(.small)
                    }
                }
            }
        }
    }

    private func commandWellRow(label: String, command: String, key: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(verbatim: label).font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button(copiedCommand == key ? "Copied" : "Copy") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(command, forType: .string)
                    copiedCommand = key
                }
                .controlSize(.mini)
            }
            Text(verbatim: "$ \(command)")
                .font(.caption.monospaced())
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
    }

    private func syncDrafts() {
        if let cfg = store.snapshot?.state.config {
            portDraft = String(cfg.bridgePort)
            let dollars = Decimal(cfg.dailySpendCapMicroUsd) / Decimal(1_000_000)
            dailyCapDraft = NSDecimalNumber(decimal: dollars).stringValue
        } else {
            portDraft = String(settings.blackthornPort)
        }
    }

    private func savePortAndCap() {
        let trimmedPort = portDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let parsedPort = Int(trimmedPort), parsedPort >= 1024, parsedPort <= 65535 else {
            return
        }
        let trimmedCap = dailyCapDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let capMicro = ArcUSDC.parseUSD(trimmedCap)?.microUnits ?? 0
        Task {
            await store.saveConfig(
                settings: settings,
                torRunning: torRunning,
                bridgePort: parsedPort,
                dailySpendCapMicroUSD: capMicro
            )
        }
    }

    private func shortHash(_ hash: String) -> String {
        guard hash.count > 20 else { return hash }
        return "\(hash.prefix(12))…\(hash.suffix(8))"
    }

    private func formatUSD(_ micro: UInt64) -> String {
        let dollars = Decimal(micro) / Decimal(1_000_000)
        return dollars.formatted(.currency(code: "USD"))
    }
}
