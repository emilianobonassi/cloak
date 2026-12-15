#if DARKBLOOM
import CloakDarkbloom
import SwiftUI

/// Local OpenAI-compatible API endpoint details and on-demand key reveal.
struct DarkbloomLocalAPISection: View {
    let mode: DarkbloomMode
    let endpoint: DarkbloomSnapshot.Endpoint

    private static let localAPIBullets = [
        "OpenAI-compatible API served locally on this Mac by Darkbloom.",
        "Use this address and key in external apps or coding agents (OpenCode, Hermes, Grok Build, custom scripts).",
        "Cloak's own Local chats use its built-in engine and don't need these credentials.",
    ]

    var body: some View {
        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) { Text("Address") } trailing: {
                HStack(spacing: 4) {
                    Text(verbatim: endpoint.baseUrl).font(.body.monospaced()).textSelection(.enabled).lineLimit(1).truncationMode(.middle)
                        .frame(minWidth: 0).environment(\.layoutDirection, .leftToRight).help(endpoint.baseUrl)
                    CopyButton(text: endpoint.baseUrl).overhanging()
                }
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) { Text("Key") } trailing: {
                if endpoint.authenticated { key } else { Text("None needed").foregroundStyle(.secondary) }
            }
            LabeledContent { reach } label: {
                HStack(spacing: 2) {
                    Text("Requests")
                    InfoButton("About Requests", hint: reachBullets.joined(separator: " ")) { BulletNote("Local Request Routing", bullets: reachBullets) }
                }
            }
        } header: {
            HStack(spacing: 2) {
                Text("App Access")
                InfoButton("About Local API", hint: Self.localAPIBullets.joined(separator: " ")) { BulletNote("Local OpenAI-Compatible API", bullets: Self.localAPIBullets) }
            }
        } footer: {
            Text("Point apps or coding agents on this Mac to this address and key to use Darkbloom's model.").foregroundStyle(.secondary)
        }
    }

    private var key: some View {
        HStack(spacing: 4) {
            if let key = mode.shownKey {
                Text(verbatim: key).font(.body.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    .frame(minWidth: 0, alignment: .leading).environment(\.layoutDirection, .leftToRight)
                SymbolButton("Hide Key", symbol: "eye.slash") { mode.hideKey() }.overhanging()
            } else {
                Text("••••••••••••").foregroundStyle(.secondary).accessibilityLabel("Hidden")
                SymbolButton("Show Key", symbol: "eye") { Task { await mode.showKey() } }.overhanging()
            }
            CopyButton("Copy Key", side: 28, concealed: true) { await mode.key() }.overhanging()
        }
    }

    @ViewBuilder private var reach: some View {
        switch mode.reach {
        case .thisMac: CalmStatusLabel("This Mac only", .ready)
        case .beyond: CalmStatusLabel("Open to network", .attention)
        case .forwards: CalmStatusLabel("Can be forwarded", .attention)
        case .unknown: CalmStatusLabel("Can't confirm", .attention)
        }
    }

    private var reachBullets: [String] {
        let route = switch mode.setup.route {
        case "this-mac": "this Mac only"
        case "my-macs": "your other Macs when this one is busy"
        case "my-macs-first": "your other Macs, then Darkbloom's network, when this one is busy"
        case let other?: other
        case nil: "unknown"
        }
        return [
            "Route: \(route).",
            "Listens on: \(mode.setup.listens ?? "unknown").",
            "Changing routes in another Darkbloom app or via darkbloom route in Terminal updates this view automatically.",
            "Darkbloom still uses the network to download models and updates.",
        ]
    }
}

/// Collapsible CLI tools, inline doctor/status diagnostics, downloaded model removal, and launchd persistence metadata.
struct DarkbloomDetailsSection: View {
    let mode: DarkbloomMode
    @Bindable var settings: AppSettings = .standard
    let onRequestRemoveModel: (DarkbloomSnapshot.Model) -> Void
    @State private var more = false
    @State private var downloadedLimit = 20
    @ScaledMetric(relativeTo: .body) private var diagnosticMaxHeight: CGFloat = 200

    private static let cliCommands: [(cmd: String, note: String)] = [
        ("darkbloom update", "Check for and install the latest signed Darkbloom release"),
        ("darkbloom update --rollback", "Roll back to the previous Darkbloom release"),
        ("darkbloom switch", "Hot-swap hosted models without restarting the service"),
        ("darkbloom autopilot status", "Show demand-based Model Autopilot enrollment and state"),
        ("darkbloom cache status", "Inspect encrypted SSD prefix-cache storage and limits"),
        ("darkbloom fan status", "Check native cooling & fan control status"),
        ("darkbloom doctor", "Run hardware, RAM, port & coordinator diagnostics"),
        ("darkbloom status", "Show service state, active model, and request counts"),
        ("darkbloom logs", "Stream provider logs from macOS unified logging"),
        ("darkbloom login", "Link or switch the Darkbloom account on this Mac"),
        ("darkbloom schedule", "Configure weekly serving hours & model preloading"),
        ("darkbloom idle", "Choose when idle models unload from memory"),
        ("darkbloom benchmark", "Run standardized local MLX speed benchmarks"),
        ("darkbloom --opencode", "Connect OpenCode directly to local Darkbloom"),
        ("darkbloom --hermes", "Connect Hermes Agent directly to local Darkbloom"),
        ("darkbloom cluster", "Link two Apple Silicon Macs to serve one model"),
    ]

    var body: some View {
        let downloadedModels = mode.snapshot?.models.filter(\.downloaded) ?? []
        Section {
            DisclosureHeader("Troubleshooting", isExpanded: $more)
            if more {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) { Text("Diagnostics") } trailing: {
                    TMFlowLayout(spacing: 8) {
                        if mode.runningDiagnostic { ProgressView().controlSize(.small) }
                        Button("Run Checks") { mode.runDiagnostic("doctor") }.controlSize(.small).fixedSize().disabled(mode.runningDiagnostic)
                        Button("Show Status") { mode.runDiagnostic("status") }.controlSize(.small).fixedSize().disabled(mode.runningDiagnostic)
                    }
                }
                if let output = mode.diagnosticOutput {
                    let displayOutput = output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "No output" : output
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(mode.diagnosticTitle ?? "Output").font(.caption.monospaced().weight(.semibold)).foregroundStyle(.secondary)
                            Spacer(); CopyButton(text: output)
                            Button("Clear") { mode.clearDiagnostic() }.buttonStyle(.borderless).font(.caption).foregroundStyle(.secondary).fixedSize()
                        }
                        ScrollView { Text(verbatim: displayOutput).font(.system(.subheadline, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
                            .scrollIndicators(.visible).environment(\.layoutDirection, .leftToRight)
                            .frame(maxHeight: min(diagnosticMaxHeight, 360)).padding(8).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                    }.padding(.vertical, 2)
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text("Terminal Commands").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    ForEach(Self.cliCommands, id: \.cmd) { item in
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 2) {
                            HStack(spacing: 6) {
                                Text(verbatim: item.cmd)
                                    .font(.caption.monospaced())
                                    .textSelection(.enabled)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .frame(minWidth: 0)
                                    .environment(\.layoutDirection, .leftToRight)
                                    .help(item.cmd)
                                CopyButton(text: item.cmd)
                            }
                        } trailing: {
                            Text(verbatim: item.note).font(.caption).foregroundStyle(.secondary).lineLimit(2).truncationMode(.tail).fixedSize(horizontal: false, vertical: true).help(item.note)
                        }
                    }
                }.padding(.vertical, 2)
                ForEach(downloadedModels.prefix(downloadedLimit)) { entry in
                    let inUse = mode.isModelServing(entry) || entry.loaded, label = entry.resolvedDisplayName
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                        Text(verbatim: label).lineLimit(2).truncationMode(.middle).frame(minWidth: 0, alignment: .leading).help(label)
                    } trailing: {
                        HStack(spacing: 6) {
                            if inUse { Text("Turn Off first").font(.callout).foregroundStyle(.secondary).fixedSize() }
                            SymbolButton("Remove Model", symbol: "trash") { onRequestRemoveModel(entry) }.overhanging().disabled(inUse)
                        }
                    }
                }
                PagedListFooter(total: downloadedModels.count, visible: $downloadedLimit, step: 20, noun: "models")
                let qosGuarded = settings.servingPauseOnBattery || settings.servingPauseOnHighThermal || settings.servingQuietHoursEnabled
                Row("After Quit", note: qosGuarded ? "Because an Auto-Pause rule is on, quitting Cloak stops Darkbloom network serving so battery, thermal, and quiet-hours limits cannot be bypassed." : "All Auto-Pause rules are off, so Darkbloom's launchd service keeps serving after Cloak quits. Switching Serving Mode to Off stops it.") {
                    Text(mode.setup.job?.loaded == true ? (qosGuarded && mode.alsoServe ? "Stops on quit" : "Keeps serving") : "Nothing runs")
                }
                Row("At Login", note: "While Darkbloom is set to serve, its service starts at login; switching Serving Mode to Off turns that off too. Cloak adds no login item of its own.") {
                    Text(mode.setup.job.map { $0.loaded && $0.runsAtLoad } == true ? "Starts" : "Off")
                }
                let ver = mode.version?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let displayVer = ver.isEmpty ? "Unknown" : ver
                let allowUpdates = settings.securityProfile.allowsNetworkServing && !settings.offlineSessionEnforced
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .flow) { Text("Version") } trailing: {
                    TMFlowLayout(spacing: 6) {
                        Text(verbatim: displayVer)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .environment(\.layoutDirection, .leftToRight)
                            .help(displayVer)
                        if mode.isUpdating { ProgressView().controlSize(.mini) }
                        else if allowUpdates, let latest = mode.updateAvailableVersion {
                            Button("Update to \(latest)") { mode.updateRuntime() }.buttonStyle(.cloakProminent).controlSize(.mini).fixedSize()
                        } else if mode.checkingUpdate { ProgressView().controlSize(.mini) }
                        else if allowUpdates {
                            if mode.latestRelease?.version != nil { Text("Up to date").font(.caption).foregroundStyle(.secondary) }
                            SymbolButton("Check for Darkbloom Update", symbol: "arrow.clockwise") { mode.checkForUpdate(force: true) }.overhanging()
                        }
                    }
                }
            }
        } footer: {
            Text("Cloak runs the same Darkbloom service as Terminal, so settings made there stay and show here.").foregroundStyle(.secondary)
        }
        .onChange(of: mode.runningDiagnostic || mode.diagnosticOutput != nil, initial: true) { _, active in if active { more = true } }
    }
}
#endif
