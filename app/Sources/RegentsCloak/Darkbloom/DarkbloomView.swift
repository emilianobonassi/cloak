#if DARKBLOOM
import AppKit
import CloakChat
import CloakControl
import CloakDarkbloom
import CloakSupervisor
import SwiftUI

struct DarkbloomView: View {
    static func window(_ mode: DarkbloomMode) -> NSWindow {
        let window = ClosingWindow(contentRect: NSRect(x: 0, y: 0, width: CloakWindowMinSize.darkbloomDefaultWidth, height: CloakWindowMinSize.darkbloomDefaultHeight), styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.title = "Darkbloom Earn"
        let content = NSHostingController(rootView: DarkbloomView(mode: mode).applyBreakUILayoutDirection())
        content.sizingOptions = []
        window.contentViewController = content
        window.enforceMinimumContentSize(NSSize(width: CloakWindowMinSize.darkbloomWidth, height: CloakWindowMinSize.darkbloomHeight))
        window.setContentSize(NSSize(width: CloakWindowMinSize.darkbloomDefaultWidth, height: CloakWindowMinSize.darkbloomDefaultHeight))
        window.setFrameAutosaveName("sh.regents.cloak.window.serving")
        return window
    }

    enum Tab: String, CaseIterable, Identifiable {
        case serve = "Serve", models = "Models", activity = "Activity", hardware = "Hardware"
        var id: Self { self }
    }

    let mode: DarkbloomMode
    @Bindable var settings: AppSettings = .standard
    var embedded = false
    var isVisible = true
    @State private var tab: Tab = .serve
    @State private var confirmingStart = false
    @State private var pendingMode: DarkbloomMode.ServingMode?
    @State private var cancellingOp: String?
    @State private var removingModel: DarkbloomSnapshot.Model?
    @State private var flashDownload = false
    @State private var flashTask: Task<Void, Never>?

    private var networkServingAllowed: Bool { settings.securityProfile.allowsNetworkServing && !settings.offlineSessionEnforced }
    private var actionGraph: DarkbloomActionGraph {
        mode.actionGraph(
            networkServingAllowed: networkServingAllowed,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            securityProfileTitle: settings.securityProfile.title,
            idleMaxRAMGB: settings.servingIdleMaxRAMGB
        )
    }

    var body: some View {
        let graph = actionGraph
        Group {
            if mode.state == .unsupported {
                ContentUnavailableView("Needs macOS 27", systemImage: "exclamationmark.triangle",
                    description: Text("Darkbloom runs on macOS 27 or later. Update in System Settings → General → Software Update."))
            } else {
                Form {
                    if Places.isDev {
                        Section {
                            Label("Cloak Dev shares your Mac's live Darkbloom service. Starting, stopping or switching models here changes it.", systemImage: "exclamationmark.triangle.fill")
                                .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    DarkbloomBrandHeader()
                    if (!settings.securityProfile.allowsNetworkServing || settings.offlineSessionEnforced) && !mode.connected {
                        Section {
                            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                                if settings.offlineSessionEnforced {
                                    Label(
                                        "Offline Session turns off Darkbloom Earn until turned off in Settings → General.",
                                        systemImage: "wifi.slash"
                                    )
                                    .font(.callout)
                                    .foregroundStyle(.orange)
                                    .fixedSize(horizontal: false, vertical: true)
                                } else {
                                    Label(
                                        "\(settings.securityProfile.title) turns off Darkbloom Earn. "
                                            + "Choose \(SecurityProfile.privateCloud.title) in Settings → General to earn.",
                                        systemImage: settings.securityProfile.symbol
                                    )
                                    .font(.callout)
                                    .foregroundStyle(.orange)
                                    .fixedSize(horizontal: false, vertical: true)
                                }
                            } trailing: {
                                Button("Open Settings") { AppDelegate.current?.showSettings(on: .general) }
                                    .controlSize(.small)
                                    .fixedSize()
                            }
                        }
                    }
                    if mode.connected {
                        Section {
                            AdaptiveSegmentedPicker(title: "View", selection: $tab, fixedSegmented: false) {
                                ForEach(Tab.allCases) { Text($0.rawValue).tag($0) }
                            }
                            .accessibilityIdentifier("darkbloom.tabs")
                        }
                        switch tab {
                        case .serve:
                            if let nextStep = graph.nextStep {
                                DarkbloomActionGuideSection(nextStep: nextStep, onRemediate: performRemediation)
                            }
                            DarkbloomHardwareStrip(topology: mode.hardwareTopology, sample: mode.hardwareSample)
                            DarkbloomServingSection(
                                mode: mode,
                                settings: settings,
                                fundingNote: graph.fundingNote,
                                onSelectMode: selectServingMode,
                                onOpenModels: { tab = .models },
                                onOpenHardware: { tab = .hardware },
                                onOpenSettings: { AppDelegate.current?.showSettings(on: .general) }
                            )
                            if !mode.changes.isEmpty { DarkbloomCurrentSetupSection(changes: mode.changes) }
                            DarkbloomNetworksSection()
                        case .models:
                            DarkbloomModelsSection(
                                mode: mode,
                                idleMaxRAMGB: settings.servingIdleMaxRAMGB,
                                networkServingAllowed: networkServingAllowed,
                                flashDownload: flashDownload,
                                onRequestSwitch: requestModelSwitch,
                                onRequestCancelDownload: { cancellingOp = $0 },
                                onOpenHardware: { tab = .hardware },
                                onOpenSettings: { AppDelegate.current?.showSettings(on: .general) }
                            )
                        case .activity:
                            DarkbloomActivitySection(
                                mode: mode,
                                idleMaxRAMGB: settings.servingIdleMaxRAMGB,
                                networkServingAllowed: networkServingAllowed,
                                onOpenSettings: { AppDelegate.current?.showSettings(on: .general) },
                                onRunChecks: runVerificationChecks
                            )
                        case .hardware:
                            DarkbloomHardwareStrip(topology: mode.hardwareTopology, sample: mode.hardwareSample)
                            DarkbloomHardwareControlsSection(mode: mode)
                            DarkbloomResourceLimitsSection(settings: settings, mode: mode)
                            DarkbloomQoSSection(settings: settings, mode: mode)
                            if let endpoint = mode.snapshot?.endpoint { DarkbloomLocalAPISection(mode: mode, endpoint: endpoint) }
                            DarkbloomDetailsSection(mode: mode, settings: settings, onRequestRemoveModel: { removingModel = $0 })
                        }
                    } else {
                        DarkbloomSetupSection(mode: mode, networkServingAllowed: networkServingAllowed)
                        DarkbloomResourceLimitsSection(settings: settings, mode: mode)
                        DarkbloomNetworksSection()
                    }
                }
                .formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
            }
        }
        .frame(minWidth: embedded ? nil : 500, minHeight: embedded ? nil : 520)
        .textSelection(.enabled)
        .onChange(of: networkServingAllowed, initial: true) { _, allowed in mode.enforceSecurityProfile(allowsNetworkServing: allowed) }
        .onChange(of: isVisible, initial: true) { _, visible in
            if embedded {
                if visible {
                    mode.open()
                } else {
                    flashTask?.cancel()
                    mode.close()
                }
            }
            syncTabTelemetry()
        }
        .onChange(of: tab, initial: true) { _, _ in syncTabTelemetry() }
        .onChange(of: mode.connected) { _, _ in syncTabTelemetry() }
        .onDisappear {
            flashTask?.cancel()
            mode.setHardwareTelemetryActive(false)
            if embedded {
                mode.close()
            }
        }
        .confirmationDialog("Change Serving", isPresented: $confirmingStart) {
            Button(pendingMode == nil ? "Switch Model" : "Apply") {
                if let target = pendingMode { mode.setServingMode(target) } else { mode.start() }
                pendingMode = nil
            }
        } message: { Text(confirmed.map(\.start).joined(separator: " ")) }
        .confirmationDialog("Cancel Download", isPresented: Binding(get: { cancellingOp != nil }, set: { if !$0 { cancellingOp = nil } }), presenting: cancellingOp) { opID in
            Button("Cancel Download", role: .destructive) { mode.cancelDownload(opID) }
            Button("Keep Downloading", role: .cancel) {}
        } message: { _ in Text("Darkbloom stops downloading the model.") }
        .confirmationDialog("Remove \(removingModel?.resolvedDisplayName ?? "Model")", isPresented: Binding(get: { removingModel != nil }, set: { if !$0 { removingModel = nil } }), presenting: removingModel) { target in
            Button("Remove Model", role: .destructive) { mode.removeModel(target.id) }
        } message: { _ in Text("Darkbloom deletes it from this Mac. Serving it again means downloading it again.") }
    }

    private func pulseDownloadButton() {
        flashTask?.cancel()
        flashTask = Task {
            for _ in 0..<2 {
                flashDownload = true; try? await Task.sleep(for: .milliseconds(220)); guard !Task.isCancelled else { return }
                flashDownload = false; try? await Task.sleep(for: .milliseconds(160)); guard !Task.isCancelled else { return }
            }
        }
    }

    private func requestModelSwitch() {
        pendingMode = nil
        if mode.changes.isEmpty { mode.switchModel() } else { confirmingStart = true }
    }

    private func syncTabTelemetry() {
        let liveHW = isVisible && mode.connected && (tab == .serve || tab == .hardware)
        mode.setHardwareTelemetryActive(liveHW)
        guard isVisible, mode.connected else { return }
        switch tab {
        case .serve, .models:
            mode.refreshNetwork()
        case .activity:
            mode.refreshInsights()
            mode.refreshRequestHistory()
        case .hardware:
            mode.refreshCooling()
        }
    }

    private func selectServingMode(_ target: DarkbloomMode.ServingMode) {
        guard target != mode.servingMode else { return }
        if target != .off, mode.recommended?.downloaded != true {
            mode.setServingMode(target)
            tab = .models
            pulseDownloadButton()
            return
        }
        if target == .off { mode.setServingMode(.off); return }
        pendingMode = target
        if mode.isOn, !confirmed.isEmpty { confirmingStart = true } else { pendingMode = nil; mode.setServingMode(target) }
    }

    private var confirmed: [DarkbloomMode.Change] { pendingMode == nil ? mode.changes : mode.changes.filter { $0 != .network } }

    private func runVerificationChecks() {
        tab = .hardware
        mode.runDiagnostic("doctor")
    }

    private func performRemediation(_ remediation: DarkbloomActionGraph.Remediation) {
        switch remediation {
        case .updateMacOS: break
        case .openSecuritySettings: AppDelegate.current?.showSettings(on: .general)
        case .installVerifiedRuntime: mode.installVerifiedRuntime()
        case .connectRuntime: mode.connect()
        case .retryConnection: mode.open()
        case .refreshModels: mode.refreshModels()
        case .openHardwareLimits, .openAutoPauseSettings: tab = .hardware
        case .openModelsTab: tab = .models
        case .downloadRecommendedModel(let modelID, _):
            mode.downloadModel(modelID)
            tab = .models
        case .linkAccount: mode.linkAccount()
        case .continueBrowserSignIn: mode.continueInBrowser()
        case .cancelSignIn: mode.cancelSignIn()
        case .signInDashboard: mode.signInAccount()
        case .runVerificationChecks: runVerificationChecks()
        case .applyResourceLimits: mode.start()
        case .startLocalServing: selectServingMode(.localOnly)
        case .startEarning: selectServingMode(.network)
        case .openDashboardPayouts: tab = .serve
        case .dismissFailure: mode.dismissFailure()
        }
    }
}

private struct DarkbloomActionGuideSection: View {
    let nextStep: DarkbloomActionGraph.NextStep
    let onRemediate: (DarkbloomActionGraph.Remediation) -> Void

    private var style: (icon: String, tint: Color) {
        switch nextStep.tone {
        case .info: ("arrow.right.circle.fill", .accentColor)
        case .attention: ("exclamationmark.triangle.fill", .orange)
        case .blocked: ("xmark.octagon.fill", .red)
        case .ready: ("checkmark.circle.fill", .green)
        }
    }

    var body: some View {
        Section {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, trailingWrap: .flow) {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: style.icon).foregroundStyle(style.tint).padding(.top, 2).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(verbatim: nextStep.title)
                            .font(.callout.weight(.semibold))
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(minWidth: 0, alignment: .leading)
                            .help(nextStep.title)
                        Text(verbatim: nextStep.detail)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(4)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(minWidth: 0, alignment: .leading)
                            .help(nextStep.detail)
                    }.frame(minWidth: 0, alignment: .leading)
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if let sTitle = nextStep.secondaryTitle, let sAction = nextStep.secondaryRemediation {
                        Button(sTitle) { onRemediate(sAction) }.controlSize(.small).fixedSize()
                    }
                    if let pTitle = nextStep.primaryTitle, let pAction = nextStep.primaryRemediation {
                        Button(pTitle) { onRemediate(pAction) }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    }
                }
            }.padding(.vertical, 2)
        }.accessibilityElement(children: .contain).accessibilityIdentifier("darkbloom.actionGuide")
    }
}

private struct DarkbloomSetupSection: View {
    let mode: DarkbloomMode
    var networkServingAllowed: Bool = true
    private static let downloadURL = URL(string: "https://darkbloom.dev")!
    private static let runtimeBullets = [
        "Cloak downloads the official Apple-signed Darkbloom app bundle directly, verifies SHA-256 checksums and developer team SLDQ2GJ6TL, and never runs remote shell scripts.",
        "Starts Darkbloom's local control service, but serves nothing until you choose My apps or Earn.",
    ]
    private static let connectBullets = [
        "Starts Darkbloom's local control service on this Mac.",
        "Nothing is served until you choose My apps or Earn.",
    ]

    var body: some View {
        Section("Setup") {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                HStack(spacing: 2) {
                    Text("Runtime")
                    InfoButton("About Runtime", hint: Self.runtimeBullets.joined(separator: " ")) { BulletNote("Darkbloom Runtime", bullets: Self.runtimeBullets) }
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if let progress = mode.installProgress {
                        installStatusPill(progress)
                    } else {
                        switch mode.state {
                        case .notSetUp:
                            CalmStatusLabel("Not installed", .off)
                            if networkServingAllowed {
                                Button("Install Verified Darkbloom") { mode.installVerifiedRuntime() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }
                            Button("Check Again") { mode.open() }.controlSize(.small).fixedSize()
                        case .needsUpdate(let version):
                            let v = version.trimmingCharacters(in: .whitespacesAndNewlines)
                            CalmStatusLabel("Update needed", .attention).tip("\(v.isEmpty ? "An older Darkbloom version" : "Darkbloom \(v)") is installed; Cloak requires 0.10.16 or later.")
                            if networkServingAllowed {
                                Button("Install Update") { mode.installVerifiedRuntime() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }
                            Button("Check Again") { mode.open() }.controlSize(.small).fixedSize()
                        case .notConnected:
                            CalmStatusLabel("Not connected", .off)
                            InfoButton("About Connect", hint: Self.connectBullets.joined(separator: " ")) { BulletNote(bullets: Self.connectBullets) }
                            Button("Connect") { mode.connect() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        case .failed(let failure):
                            DarkbloomFailureBadge(failure: failure)
                            SymbolButton("Try Again", symbol: "arrow.clockwise") { mode.open() }.overhanging()
                        default: CalmStatusLabel("Checking", .working)
                        }
                    }
                }
            }
            if let progress = mode.installProgress {
                installProgressDetail(progress)
            } else if case .notSetUp = mode.state {
                VStack(alignment: .leading, spacing: 6) {
                    Text(networkServingAllowed
                         ? "Install with one click above (SHA-256 + Apple Developer ID SLDQ2GJ6TL verified, zero shell scripts), or download manually from darkbloom.dev."
                         : "Install the Apple-signed Darkbloom app manually, then click Check Again. Cloak verifies team SLDQ2GJ6TL before connecting.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    DownloadSourceLink(url: Self.downloadURL).environment(\.layoutDirection, .leftToRight)
                }
            } else if case .needsUpdate(let version) = mode.state {
                let v = version.trimmingCharacters(in: .whitespacesAndNewlines)
                VStack(alignment: .leading, spacing: 6) {
                    Text("\(v.isEmpty ? "An older Darkbloom version" : "Darkbloom \(v)") is installed; update with one click above, run `darkbloom update` in Terminal, or download manually.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    DownloadSourceLink(url: Self.downloadURL).environment(\.layoutDirection, .leftToRight)
                }
            }
        }
    }

    @ViewBuilder
    private func installStatusPill(_ progress: DarkbloomInstallProgress) -> some View {
        switch progress {
        case .checking: CalmStatusLabel("Checking release", .working)
        case .downloading(let p):
            let pct = p.flatMap { $0.isFinite ? min(max($0, 0), 1).formatted(.percent.precision(.fractionLength(0))) : nil }
            CalmStatusLabel(pct.map { "Downloading \($0)" } ?? "Downloading", .working)
        case .verifying: CalmStatusLabel("Verifying signature", .working)
        case .staging: CalmStatusLabel("Installing", .working)
        case .installed(let v): CalmStatusLabel("Installed \(v)", .ready)
        }
    }

    @ViewBuilder
    private func installProgressDetail(_ progress: DarkbloomInstallProgress) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            switch progress {
            case .downloading(let p):
                if let p, p.isFinite {
                    ProgressView(value: min(max(p, 0), 1)).accessibilityLabel("Downloading Darkbloom")
                } else {
                    ProgressView().controlSize(.small)
                }
                Text("Downloading signed Darkbloom bundle from darkbloom.dev…")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            case .checking:
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Fetching latest Darkbloom release manifest…")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            case .verifying:
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Verifying SHA-256 digests and Apple Developer ID SLDQ2GJ6TL…")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            case .staging:
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Staging verified Darkbloom.app into ~/.darkbloom…")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            case .installed(let v):
                Label("Installed verified Darkbloom \(v). Connecting…", systemImage: "checkmark.circle.fill")
                    .font(.caption).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true)
            }
        }.padding(.vertical, 2)
    }
}

struct DarkbloomFailureBadge: View {
    let failure: DarkbloomFailure
    var onDismiss: (() -> Void)? = nil
    var body: some View {
        HStack(spacing: 4) {
            CalmStatusLabel(failure.words, .blocked)
            if let detail = failure.detail { InfoButton("About \(failure.words)", note: detail) }
            if let onDismiss { SymbolButton("Dismiss Error", symbol: "xmark.circle", action: onDismiss).overhanging() }
        }
    }
}

private struct DarkbloomResourceLimitsSection: View {
    @Bindable var settings: AppSettings
    let mode: DarkbloomMode

    private static let inUseComputeOptions = [(0, "Paused"), (25, "25%"), (50, "50%"), (100, "100%")]
    private static let inUseBinaryOptions = [(0, "Paused"), (100, "Serve")]
    private static let idleComputeOptions = [(25, "25%"), (50, "50%"), (75, "75%"), (100, "100%")]
    private static let idleMinutesOptions = [2, 5, 10, 15, 30]
    private var inUseBinaryBinding: Binding<Int> {
        Binding(get: { settings.servingInUseComputePercent > 0 ? 100 : 0 }, set: {
            settings.servingInUseComputePercent = $0
            if $0 > 0, settings.servingInUseMaxRAMGB == 0 { settings.servingInUseMaxRAMGB = effectiveInUseRAMGB }
            mode.evaluateQoS()
        })
    }

    private var totalRAMGB: Int { max(8, Int(ProcessInfo.processInfo.physicalMemory / 1_073_741_824)) }
    private var maxRAMCapGB: Int {
        let hw = ServingQoS.maxConfigurableRAMGB(totalRAMGB: totalRAMGB)
        if let pin = mode.snapshot?.memory.pinBudgetGb, pin >= 4 { return min(hw, max(4, (Int(pin) / 2) * 2)) }
        return hw
    }
    private var effectiveIdleRAMGB: Int {
        let raw = settings.servingIdleMaxRAMGB > 0 ? settings.servingIdleMaxRAMGB : min(maxRAMCapGB, ServingQoS.defaultIdleMaxRAMGB(totalRAMGB: totalRAMGB))
        return max(4, min(maxRAMCapGB, raw))
    }
    private var effectiveInUseRAMGB: Int {
        let raw = settings.servingInUseMaxRAMGB > 0 ? settings.servingInUseMaxRAMGB : ServingQoS.defaultInUseMaxRAMGB(totalRAMGB: totalRAMGB)
        return max(4, min(effectiveIdleRAMGB, raw))
    }
    private var idleRAMBinding: Binding<Double> {
        Binding(get: { Double(effectiveIdleRAMGB) }, set: {
            let rounded = max(4, min(maxRAMCapGB, Int(($0 / 2.0).rounded()) * 2))
            settings.servingIdleMaxRAMGB = rounded
            if settings.servingInUseMaxRAMGB > rounded { settings.servingInUseMaxRAMGB = rounded }
            mode.evaluateQoS()
        })
    }
    private var inUseRAMBinding: Binding<Double> {
        Binding(get: { Double(effectiveInUseRAMGB) }, set: {
            settings.servingInUseMaxRAMGB = max(4, min(max(4, effectiveIdleRAMGB), Int(($0 / 2.0).rounded()) * 2))
            mode.evaluateQoS()
        })
    }
    private var activeExceedsSelectedModel: Double? {
        guard settings.servingInUseComputePercent > 0, let gb = mode.selectedModelMemoryGB, gb > Double(effectiveInUseRAMGB) else { return nil }
        return gb
    }

    var body: some View {
        let inUsePaused = settings.servingInUseComputePercent == 0
        let inUseUpper = Double(max(4, effectiveIdleRAMGB)), idleUpper = Double(max(8, maxRAMCapGB))

        Section {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Label("In Use", systemImage: "laptopcomputer").font(.subheadline.weight(.semibold))
                    Spacer(minLength: 0)
                    if inUsePaused { CalmStatusLabel("Network paused", .off) }
                    else { Text(mode.supportsComputeCap ? "Up to \(settings.servingInUseComputePercent)% · \(effectiveInUseRAMGB) GB" : "Active · \(effectiveInUseRAMGB) GB RAM").font(.caption).foregroundStyle(.secondary).monospacedDigit() }
                }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text(mode.supportsComputeCap ? "Max Compute" : "While Active")
                } trailing: {
                    if mode.supportsComputeCap {
                        AdaptiveSegmentedPicker(title: "In-Use Compute", selection: $settings.servingInUseComputePercent) {
                            ForEach(Self.inUseComputeOptions, id: \.0) { Text($0.1).tag($0.0) }
                        }.onChange(of: settings.servingInUseComputePercent) { _, v in if v > 0, settings.servingInUseMaxRAMGB == 0 { settings.servingInUseMaxRAMGB = effectiveInUseRAMGB }; mode.evaluateQoS() }
                    } else {
                        AdaptiveSegmentedPicker(title: "In-Use Serving", selection: inUseBinaryBinding) {
                            ForEach(Self.inUseBinaryOptions, id: \.0) { Text($0.1).tag($0.0) }
                        }
                    }
                }
                if inUsePaused {
                    LabeledContent("Max RAM") { Text("0 GB, paused in use").font(.callout).foregroundStyle(.secondary).monospacedDigit() }
                } else {
                    ramSliderRow(value: inUseRAMBinding, range: 4...max(4, inUseUpper), readout: "\(effectiveInUseRAMGB) / \(totalRAMGB) GB", disabled: inUseUpper <= 4)
                }
                if let modelGB = activeExceedsSelectedModel {
                    Label("The selected model needs \(modelGB.formatted(.number.precision(.fractionLength(1)))) GB, over your \(effectiveInUseRAMGB) GB limit in use, so Darkbloom pauses while you work and resumes when idle.", systemImage: "info.circle")
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
            }.padding(.vertical, 2)

            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Label("Idle", systemImage: "moon.zzz").font(.subheadline.weight(.semibold))
                    Spacer(minLength: 0)
                    Text(mode.supportsComputeCap ? "Up to \(settings.servingIdleComputePercent)% · \(effectiveIdleRAMGB) GB" : "Up to \(effectiveIdleRAMGB) GB RAM").font(.caption).foregroundStyle(.secondary).monospacedDigit()
                }
                SettingsMenuRow("Idle After", value: "\(settings.servingIdleAfterMinutes) min", selection: $settings.servingIdleAfterMinutes) {
                    ForEach(Self.idleMinutesOptions, id: \.self) { Text("\($0) min").tag($0) }
                }.onChange(of: settings.servingIdleAfterMinutes) { _, _ in mode.evaluateQoS() }
                if mode.supportsComputeCap {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        Text("Max Compute")
                    } trailing: {
                        AdaptiveSegmentedPicker(title: "Idle Compute", selection: $settings.servingIdleComputePercent) {
                            ForEach(Self.idleComputeOptions, id: \.0) { Text($0.1).tag($0.0) }
                        }.onChange(of: settings.servingIdleComputePercent) { _, _ in mode.evaluateQoS() }
                    }
                }
                ramSliderRow(value: idleRAMBinding, range: 4...idleUpper, readout: settings.servingIdleMaxRAMGB == 0 ? "Auto (\(effectiveIdleRAMGB) GB)" : "\(effectiveIdleRAMGB) / \(totalRAMGB) GB")
            }.padding(.vertical, 2)

            if mode.resourcePolicyNeedsApply {
                HStack(spacing: 8) {
                    Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(.tint).accessibilityHidden(true)
                    Text("Limits changed. Apply them to Darkbloom.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Button("Apply") { mode.start() }.buttonStyle(.cloakProminent).controlSize(.small)
                }.padding(.vertical, 2)
            }
        } header: {
            HStack(spacing: 6) {
                Text("Limits"); Spacer(minLength: 0)
                if settings.servingIdleMaxRAMGB > 0 || settings.servingInUseComputePercent > 0 || (mode.supportsComputeCap && settings.servingIdleComputePercent < 100) || settings.servingIdleAfterMinutes != 2 {
                    Button("Reset") {
                        settings.servingInUseComputePercent = 0; settings.servingInUseMaxRAMGB = 0
                        settings.servingIdleComputePercent = 100; settings.servingIdleMaxRAMGB = 0; settings.servingIdleAfterMinutes = 2
                        mode.evaluateQoS()
                    }.buttonStyle(.borderless).font(.caption)
                }
            }
        } footer: {
            Text(mode.supportsComputeCap ? "Idle Max RAM sets which models can run on your \(totalRAMGB) GB Mac. By default, serving pauses while you use the Mac." : "Idle Max RAM sets which models can run on your \(totalRAMGB) GB Mac. Darkbloom enforces RAM caps and in-use pausing (not fractional GPU % limits).").font(.caption).foregroundStyle(.secondary)
        }
    }

    private func ramSliderRow(value: Binding<Double>, range: ClosedRange<Double>, readout: String, disabled: Bool = false) -> some View {
        let slider = Slider(value: value, in: range, step: 2).disabled(disabled).accessibilityLabel("Max RAM").accessibilityValue("\(Int(value.wrappedValue)) GB")
        let label = Text(readout).font(.callout).foregroundStyle(.secondary).monospacedDigit().fixedSize()
        return ViewThatFits(in: .horizontal) {
            LabeledContent("Max RAM") { HStack(spacing: 10) { slider.frame(minWidth: 110, idealWidth: 170, maxWidth: 200); label } }
            VStack(alignment: .leading, spacing: 4) { HStack { Text("Max RAM"); Spacer(minLength: 8); label }; slider }
        }
    }
}

private struct DarkbloomQoSSection: View {
    @Bindable var settings: AppSettings
    let mode: DarkbloomMode

    var body: some View {
        Section {
            Toggle("On Battery", isOn: $settings.servingPauseOnBattery).onChange(of: settings.servingPauseOnBattery) { _, _ in mode.evaluateQoS() }
            Toggle("Running Hot", isOn: $settings.servingPauseOnHighThermal).onChange(of: settings.servingPauseOnHighThermal) { _, _ in mode.evaluateQoS() }
            Toggle("Quiet Hours", isOn: $settings.servingQuietHoursEnabled).onChange(of: settings.servingQuietHoursEnabled) { _, _ in mode.evaluateQoS() }
            if settings.servingQuietHoursEnabled {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                    Text("Hours")
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        hourPicker("Start", selection: $settings.servingQuietStartHour)
                        Text("to").foregroundStyle(.secondary).fixedSize()
                        hourPicker("End", selection: $settings.servingQuietEndHour)
                    }
                }
            }
        } header: { Text("Auto-Pause") } footer: {
            Text("Pauses network serving on battery or Low Power Mode, when the Mac runs hot, or in quiet hours while Cloak is running. Quitting Cloak stops network serving whenever any Auto-Pause rule is on.").font(.caption).foregroundStyle(.secondary)
        }
    }

    private static func hourLabel(_ hour: Int) -> String {
        (Calendar.current.date(from: DateComponents(hour: hour, minute: 0)) ?? .now).formatted(date: .omitted, time: .shortened)
    }

    private func hourPicker(_ label: String, selection: Binding<Int>) -> some View {
        Picker(label, selection: selection) {
            ForEach(0..<24, id: \.self) { h in Text(Self.hourLabel(h)).monospacedDigit().tag(h) }
        }.labelsHidden().monospacedDigit().fixedSize().onChange(of: selection.wrappedValue) { _, _ in mode.evaluateQoS() }
    }
}

private struct DarkbloomNetworksSection: View {
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var showSendToPrivate = false
    #endif
    var body: some View {
        Section("Networks") {
            ForEach(ServingNetworkDescriptor.catalog) { network in
                VStack(alignment: .leading, spacing: 4) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .flow) {
                        HStack(spacing: 6) {
                            Text(network.name).fontWeight(.medium)
                            CalmStatusLabel(network.status.rawValue, network.status == .active ? .ready : .off, truncatable: false)
                        }
                    } trailing: {
                        TMFlowLayout(spacing: 6) {
                            Text(network.settlement).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                            if network.depositsToPrivateFunds {
                                Button { showSendToPrivate = true } label: { Label("Deposit into Private Funds", systemImage: "lock.shield") }
                                    .controlSize(.mini).fixedSize().tip("2-step deposit of \(network.name) earnings into Cloak Private Funds (Step 1: public staging transfer → Step 2: shield into pool over Tor).")
                            }
                            #endif
                        }
                    }
                    Text(network.summary).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }.padding(.vertical, 2)
            }
        }
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        .sheet(isPresented: $showSendToPrivate) { SendToPrivateWalletSheet(initialSourceKind: .darkbloom).applyBreakUILayoutDirection() }
        #endif
    }
}
#endif
