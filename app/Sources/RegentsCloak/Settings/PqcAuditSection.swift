// Native macOS Post-Quantum Cryptography (PQC) Readiness Audit nested under Local → Secrets & SSH.
// Inspired by disler/post-quantum-cryptography-migrator (MIT License, Copyright (c) 2026 IndyDevDan).

import AppKit
import CloakChat
import CloakControl
import CloakFFI
import SwiftUI

struct PqcAuditSection: View {
    @Bindable var settings: AppSettings

    @State private var phase: PqcAuditPhase = .idle
    @State private var scanTask: Task<Void, Never>?
    @State private var probeTask: Task<Void, Never>?
    @State private var expandedGroups: Set<PqcStatusDTO> = [.upgradeRecommended, .manualCheck]
    @State private var selectedCookbook: PqcCookbookEntryDTO?
    @State private var confirmExternalURL: URL?
    @State private var showNotInUse = false
    @State private var showLiveProbe = false
    @State private var probeHost = ""
    @State private var probingEndpoint = false
    @State private var probeResult: PqcTlsProbeResultDTO?
    @State private var probeError: String?

    private var isScanning: Bool {
        if case .scanning = phase { return true }
        return false
    }

    private var liveGate: PqcLiveProbeGate {
        PqcAuditPresentation.liveProbeGate(
            securityProfileRaw: settings.effectiveSecurityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            preferTor: settings.tokenTor,
            torSocketAvailable: Launch.supervisor.torSocket != nil
        )
    }

    var body: some View {
        Group {
            overviewSection
            if case .ready(let report) = phase {
                scorecardSection(report: report)
            }
            liveProbeSection
        }
        .textSelection(.enabled)
        .sheet(item: $selectedCookbook) { entry in
            PqcCookbookSheet(entry: entry, onClose: { selectedCookbook = nil })
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
        .onDisappear {
            scanTask?.cancel()
            cancelProbe()
        }
        .onChange(of: settings.effectiveSecurityProfile) { _, _ in cancelProbe() }
        .onChange(of: settings.tokenTor) { _, _ in cancelProbe() }
        .onChange(of: settings.offlineSessionEnforced) { _, _ in cancelProbe() }
    }

    private func cancelProbe() {
        probeTask?.cancel()
        probingEndpoint = false
    }

    private func secondaryCaption(_ text: String) -> some View {
        Text(verbatim: text)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var overviewSection: some View {
        Section {
            AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8, minSpacer: 8, leadingMinWidth: 180, trailingWrap: .trailing) {
                HStack(alignment: .top, spacing: 10) {
                    Image(systemName: "shield.lefthalf.filled.badge.checkmark")
                        .font(.title3)
                        .foregroundStyle(.tint)
                        .frame(width: 32, height: 32)
                        .background(
                            Color.primary.opacity(0.06),
                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                        )
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        TMFlowLayout(spacing: 6) {
                            Text("Post-Quantum Readiness").font(.headline).fixedSize(horizontal: false, vertical: true)
                            StatusPill("Offline Local", .ready).fixedSize()
                        }
                        secondaryCaption("Checks SSH, TLS tools, and project folders on this Mac for quantum-safe encryption. Read-only and sends nothing.")
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    Button(isScanning ? "Scanning…" : "Scan This Mac") {
                        startScan(target: "This Mac") {
                            try await CloakFFI.scanPqcMachineAsync()
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(isScanning)

                    Button("Scan Folder…") {
                        Task { await pickAndScanFolder() }
                    }
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(isScanning)
                    .tip("Audit a local project folder offline. Symlinks are refused and file contents are never printed.")
                }
            }
            .padding(.vertical, 2)

            switch phase {
            case .idle:
                Text(PqcAuditPresentation.honestyCaption(for: phase))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            case .scanning:
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(PqcAuditPresentation.honestyCaption(for: phase))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            case .ready(let report):
                MetricHairlineStrip(items: [
                    MetricStripItem("Needs Upgrade", value: report.summary.upgradeRecommended.formatted(), detail: "Classical defaults or pins"),
                    MetricStripItem("Manual Check", value: report.summary.manualCheck.formatted(), detail: "Review version or vendor"),
                    MetricStripItem("Quantum-Ready", value: report.summary.quantumReady.formatted(), detail: "Hybrid ML-KEM capable"),
                ])
                Text(PqcAuditPresentation.honestyCaption(for: phase))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            case .failed(let message):
                InlineNoticeBanner(message, title: "Scan stopped", tone: .attention)
            }
        } header: {
            Text("Post-Quantum Audit")
        } footer: {
            TMFlowLayout(spacing: 4) {
                Text("Inspired by")
                Button {
                    confirmExternalURL = URL(string: "https://github.com/disler/post-quantum-cryptography-migrator")
                } label: {
                    HStack(spacing: 2) {
                        Text("post-quantum-cryptography-migrator")
                        Image(systemName: "arrow.up.right").font(.caption2)
                    }
                }
                .buttonStyle(.link)
                Text("(MIT License).")
            }
            .font(.caption)
        }
    }

    private func scorecardSection(report: PqcAuditReportDTO) -> some View {
        let groups = PqcAuditPresentation.groupedFindings(from: report)
        return Section {
            if groups.isEmpty {
                Text("No cryptographic findings were detected in \(report.targetLabel).")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(groups) { group in
                    let isExpanded = Binding<Bool>(
                        get: { expandedGroups.contains(group.status) },
                        set: { open in
                            if open { expandedGroups.insert(group.status) }
                            else { expandedGroups.remove(group.status) }
                        }
                    )
                    DisclosureHeader(title: group.status.title, isExpanded: isExpanded) {
                        StatusPill("\(group.findings.count.formatted())", tone(for: group.status))
                    }
                    if isExpanded.wrappedValue {
                        ForEach(group.findings) { item in
                            findingRow(item)
                            if item.id != group.findings.last?.id { Divider() }
                        }
                    }
                }
            }
            if !report.notInUse.isEmpty {
                DisclosureHeader("Not installed on this Mac (\(report.notInUse.count.formatted()))", isExpanded: $showNotInUse, secondaryTitle: true)
                if showNotInUse {
                    secondaryCaption(report.notInUse.joined(separator: " · "))
                }
            }
            ForEach(report.notes, id: \.self) { note in
                Text(note).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        } header: {
            Text("Scorecard — \(report.targetLabel)")
        }
    }

    private func findingRow(_ item: PqcFindingDTO) -> some View {
        AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 6, minSpacer: 8, leadingMinWidth: 160, trailingWrap: .trailing) {
            VStack(alignment: .leading, spacing: 3) {
                TMFlowLayout(spacing: 6) {
                    Text(verbatim: item.title).font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                    if item.owner == "vendor" { StatusPill("Vendor-managed", .off).fixedSize() }
                }
                Text(verbatim: item.evidence)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                secondaryCaption(item.summary)
            }
        } trailing: {
            HStack(spacing: 6) {
                if !item.verifyCommand.isEmpty {
                    CopyButton("Copy verify command", side: 24, text: item.verifyCommand)
                }
                Button("Guide") {
                    if let entry = try? CloakFFI.pqcCookbook(technology: item.cookbookId) {
                        selectedCookbook = entry
                    }
                }
                .controlSize(.small)
            }
        }
        .padding(.vertical, 2)
    }

    private var liveProbeSection: some View {
        Section {
            DisclosureHeader(title: "Optional: Check a Live Website (TLS)", isExpanded: $showLiveProbe, secondaryTitle: true) {
                StatusPill(liveGate.allowed ? (liveGate.useTor ? "Tor" : "Opt-in") : "Off", liveGate.allowed ? .working : .off)
            }
            if showLiveProbe {
                if let reason = liveGate.reason {
                    InlineNoticeBanner(reason, tone: .off)
                } else {
                    let validHost = PqcAuditPresentation.isValidProbeDomain(probeHost)
                    AdaptiveSplitRow(alignment: .center, spacing: 8, verticalSpacing: 6, minSpacer: 6, leadingMinWidth: 150, trailingWrap: .trailing) {
                        TextField("Public domain", text: $probeHost, prompt: Text("example.com"))
                            .labelsHidden()
                            .textFieldStyle(.roundedBorder)
                            .onSubmit { if validHost && !probingEndpoint { runLiveProbe() } }
                    } trailing: {
                        Button(probingEndpoint ? "Checking…" : "Check Endpoint") { runLiveProbe() }
                            .controlSize(.small)
                            .fixedSize()
                            .disabled(!validHost || probingEndpoint)
                    }
                    secondaryCaption("Tests whether a public HTTPS host negotiates TLS 1.3 hybrid X25519MLKEM768. Private and loopback addresses are blocked.")
                    if let probeError { InlineNoticeBanner(probeError, tone: .attention) }
                    if let res = probeResult {
                        AdaptiveSplitRow(alignment: .center, spacing: 8, verticalSpacing: 6, minSpacer: 6, leadingMinWidth: 150, trailingWrap: .trailing) {
                            TMFlowLayout(spacing: 6) {
                                StatusPill(res.status.title, tone(for: res.status)).fixedSize()
                                Text(verbatim: "\(res.host):\(res.port) · \(res.routeLabel)")
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        } trailing: {
                            HStack(spacing: 6) {
                                CopyButton("Copy verify command", side: 22, text: res.verifyCommand)
                                Button("Guide") {
                                    if let entry = try? CloakFFI.pqcCookbook(technology: "tls-endpoint") {
                                        selectedCookbook = entry
                                    }
                                }
                                .controlSize(.mini)
                                .fixedSize()
                            }
                        }
                        secondaryCaption(res.summary)
                    }
                }
            }
        }
    }

    private func tone(for status: PqcStatusDTO) -> Tone {
        switch status {
        case .quantumReady: .ready
        case .upgradeRecommended: .attention
        case .manualCheck: .off
        }
    }

    private func startScan(target: String, operation: @escaping @Sendable () async throws -> PqcAuditReportDTO) {
        scanTask?.cancel()
        phase = .scanning(target: target)
        scanTask = Task {
            do {
                let report = try await operation()
                guard !Task.isCancelled else { return }
                phase = .ready(report: report)
            } catch {
                guard !Task.isCancelled else { return }
                phase = .failed(message: error.localizedDescription)
            }
        }
    }

    private func pickAndScanFolder() async {
        let panel = NSOpenPanel()
        panel.title = "Choose Folder to Audit Offline"
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        guard await panel.presentAsync() == .OK, let url = panel.url else { return }
        let path = url.path
        let label = url.lastPathComponent.isEmpty ? "Folder" : url.lastPathComponent
        startScan(target: label) {
            try await CloakFFI.scanPqcRepoAsync(at: path)
        }
    }

    private func runLiveProbe() {
        let gate = liveGate
        guard gate.allowed else {
            probeError = gate.reason
            return
        }
        let host = probeHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard PqcAuditPresentation.isValidProbeDomain(host) else {
            probeError = "Enter a plain public domain name such as example.com."
            return
        }
        probeTask?.cancel()
        probingEndpoint = true
        probeError = nil
        let profile = settings.effectiveSecurityProfile.rawValue
        let offline = settings.offlineSessionEnforced
        let proxy = gate.useTor ? Launch.supervisor.torSocket : nil
        probeTask = Task {
            do {
                let res = try await CloakFFI.probePqcTlsEndpoint(
                    host: host,
                    securityProfile: profile,
                    offlineSessionEnforced: offline,
                    viaTor: gate.useTor,
                    torSocksProxy: proxy
                )
                guard !Task.isCancelled else { return }
                probingEndpoint = false
                probeResult = res
            } catch {
                guard !Task.isCancelled else { return }
                probingEndpoint = false
                probeError = error.localizedDescription
            }
        }
    }
}

private struct PqcCookbookSheet: View {
    let entry: PqcCookbookEntryDTO
    let onClose: () -> Void
    @State private var confirmExternalURL: URL?

    var body: some View {
        ActionSheetChrome(
            title: entry.title,
            subtitle: "Read-only remediation guide — Cloak never edits your keys or configs.",
            symbol: "book.closed",
            symbolTint: .accentColor,
            width: 560,
            height: 520,
            onDismissRequest: onClose
        ) {
            Form {
                Section("Summary") {
                    Text(verbatim: entry.summary).font(.callout).fixedSize(horizontal: false, vertical: true)
                    LabeledContent("Current risk") { Text(verbatim: entry.problemAlgorithm).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true) }
                    LabeledContent("Target posture") { Text(verbatim: entry.solutionAlgorithm).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true) }
                }
                Section("Recommended Steps") {
                    ForEach(Array(entry.steps.enumerated()), id: \.offset) { idx, step in
                        HStack(alignment: .top, spacing: 8) {
                            Text("\(idx + 1).").font(.caption.monospacedDigit().weight(.semibold)).foregroundStyle(.secondary)
                            Text(verbatim: step).font(.callout).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                if !entry.verifyCommand.isEmpty {
                    Section("Verify") {
                        CodeSnippetBox(title: "Run in Terminal", code: entry.verifyCommand, buttonTitle: "Copy Verify Command")
                    }
                }
                if !entry.quietFailures.isEmpty {
                    Section("Watch Out For") {
                        ForEach(entry.quietFailures, id: \.self) { item in
                            Text(verbatim: "• \(item)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                if !entry.sources.isEmpty {
                    Section("References") {
                        ForEach(entry.sources, id: \.self) { rawURL in
                            if let url = URL(string: rawURL) {
                                Button {
                                    confirmExternalURL = url
                                } label: {
                                    HStack(spacing: 4) {
                                        Text(verbatim: rawURL).font(.caption)
                                        Image(systemName: "arrow.up.right").font(.caption2)
                                    }
                                }
                                .buttonStyle(.link)
                            }
                        }
                    }
                }
            }
            .formStyle(.grouped)
        } footer: {
            Text("MIT-inspired guidance · Read-only").font(.caption).foregroundStyle(.secondary)
            Spacer(minLength: 0)
            Button("Done", action: onClose).buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction)
        }
        .textSelection(.enabled)
        .cloakExternalBrowserSheet($confirmExternalURL)
    }
}
