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

    let mode: DarkbloomMode
    @Bindable var settings: AppSettings = .standard
    var embedded = false
    var isVisible = true
    @State private var confirmingStart = false
    @State private var pendingMode: DarkbloomMode.ServingMode?
    @State private var cancellingOp: String?
    @State private var removingModel: DarkbloomSnapshot.Model?
    @State private var flashDownload = false
    @State private var flashTask: Task<Void, Never>?

    var body: some View {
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
                            if settings.offlineSessionEnforced {
                                Label("Offline Session turns off Darkbloom Earn until turned off in Settings → General.", systemImage: "wifi.slash")
                                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            } else {
                                Label("\(settings.securityProfile.title) turns off Darkbloom Earn. Choose \(SecurityProfile.privateCloud.title) in Settings → General to earn.", systemImage: settings.securityProfile.symbol)
                                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    if mode.connected {
                        DarkbloomServingSection(mode: mode, settings: settings, onSelectMode: selectServingMode)
                        if !mode.changes.isEmpty { DarkbloomCurrentSetupSection(changes: mode.changes) }
                        DarkbloomModelsSection(mode: mode, idleMaxRAMGB: settings.servingIdleMaxRAMGB, flashDownload: flashDownload,
                                               onRequestSwitch: requestModelSwitch, onRequestCancelDownload: { cancellingOp = $0 })
                        DarkbloomResourceLimitsSection(settings: settings, mode: mode)
                        DarkbloomMonitorSection(mode: mode, idleMaxRAMGB: settings.servingIdleMaxRAMGB)
                        DarkbloomQoSSection(settings: settings, mode: mode)
                        if let endpoint = mode.snapshot?.endpoint { DarkbloomLocalAPISection(mode: mode, endpoint: endpoint) }
                        DarkbloomDetailsSection(mode: mode, settings: settings, onRequestRemoveModel: { removingModel = $0 })
                    } else {
                        DarkbloomSetupSection(mode: mode)
                        DarkbloomResourceLimitsSection(settings: settings, mode: mode)
                    }
                    DarkbloomNetworksSection()
                }
                .formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
            }
        }
        .frame(minWidth: embedded ? nil : 500, minHeight: embedded ? nil : 520)
        .textSelection(.enabled)
        .onChange(of: isVisible, initial: true) { _, visible in
            guard embedded else { return }
            if visible { mode.open() } else { flashTask?.cancel(); mode.close() }
        }
        .onDisappear { flashTask?.cancel(); if embedded { mode.close() } }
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

    private func selectServingMode(_ target: DarkbloomMode.ServingMode) {
        guard target != mode.servingMode else { return }
        if target != .off, mode.recommended?.downloaded != true { mode.setServingMode(target); pulseDownloadButton(); return }
        if target == .off { mode.setServingMode(.off); return }
        pendingMode = target
        if mode.isOn, !confirmed.isEmpty { confirmingStart = true } else { pendingMode = nil; mode.setServingMode(target) }
    }

    private var confirmed: [DarkbloomMode.Change] { pendingMode == nil ? mode.changes : mode.changes.filter { $0 != .network } }
}

private struct DarkbloomSetupSection: View {
    let mode: DarkbloomMode
    private static let downloadURL = URL(string: "https://darkbloom.dev")!
    private static let runtimeBullets = [
        "Download and install the official Apple-signed Darkbloom app manually from darkbloom.dev. Cloak verifies the installed binary is signed by developer team SLDQ2GJ6TL before connecting.",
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
                    switch mode.state {
                    case .notSetUp:
                        StatusPill("Not installed", .off)
                        Button("Check Again") { mode.open() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    case .needsUpdate(let version):
                        let v = version.trimmingCharacters(in: .whitespacesAndNewlines)
                        StatusPill("Update needed", .attention).tip("\(v.isEmpty ? "An older Darkbloom version" : "Darkbloom \(v)") is installed; Cloak requires 0.10.16 or later.")
                        Button("Check Again") { mode.open() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    case .notConnected:
                        StatusPill("Not connected", .off)
                        InfoButton("About Connect", hint: Self.connectBullets.joined(separator: " ")) { BulletNote(bullets: Self.connectBullets) }
                        Button("Connect") { mode.connect() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    case .failed(let failure):
                        DarkbloomFailureBadge(failure: failure)
                        SymbolButton("Try Again", symbol: "arrow.clockwise") { mode.open() }.overhanging()
                    default: StatusPill("Checking", .working)
                    }
                }
            }
            if case .notSetUp = mode.state {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Install the Apple-signed Darkbloom app manually, then click Check Again. Cloak verifies team SLDQ2GJ6TL before connecting.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    DownloadSourceLink(url: Self.downloadURL).environment(\.layoutDirection, .leftToRight)
                }
            } else if case .needsUpdate(let version) = mode.state {
                let v = version.trimmingCharacters(in: .whitespacesAndNewlines)
                VStack(alignment: .leading, spacing: 6) {
                    Text("\(v.isEmpty ? "An older Darkbloom version" : "Darkbloom \(v)") is installed; run `darkbloom update` in Terminal or download the latest release manually, then click Check Again.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    DownloadSourceLink(url: Self.downloadURL).environment(\.layoutDirection, .leftToRight)
                }
            }
        }
    }
}

struct DarkbloomFailureBadge: View {
    let failure: DarkbloomFailure
    var body: some View {
        HStack(spacing: 2) {
            StatusPill(failure.words, .blocked)
            if let detail = failure.detail { InfoButton("About \(failure.words)", note: detail) }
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
                    if inUsePaused { StatusPill("Network paused", .off) }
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
                            StatusPill(network.status.rawValue, network.status == .active ? .ready : .off, truncatable: false)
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
