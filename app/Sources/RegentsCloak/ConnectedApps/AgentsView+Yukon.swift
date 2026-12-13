import AppKit
import CloakChat
import CloakDoor
import IOKit.ps
import SwiftUI

extension AgentsView {
    @ViewBuilder
    func yukonRunnerSection(line: DoorLine) -> some View {
        let cfg = settings.yukonRunnerConfig
        let condition = currentYukonHostCondition(line: line)
        let decision = YukonRunner.evaluate(config: cfg, condition: condition)
        let pill = yukonPill(decision)

        Section {
            LabeledContent {
                Toggle("Compete on Yukon", isOn: yukonBinding(\.enabled)).toggleStyle(.switch).labelsHidden()
            } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Idle-Mac mlx.fast runner")
                    Text(yukonStatusLine(decision: decision, cfg: cfg))
                        .font(.caption).foregroundStyle(decision == .allow ? Color.secondary : .orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            let wiredKey = yukonWiredKey(cfg)
            let canCopyCmd = decision == .allow && yukonTools.yukonPath != nil
            let cloudAllowed = yukonCloudAllowed
            HStack(spacing: 8) {
                Button(yukonInstallingSkill ? "Installing…" : (yukonSkillInstalled ? "Update regents-yukon Skill" : "Install regents-yukon Skill")) {
                    installYukonSkill()
                }.controlSize(.small).disabled(yukonInstallingSkill || !cloudAllowed)
                    .tip(cloudAllowed ? "Download and install the regents-yukon SKILL.md locally." : "Switch Connections to All modes with Offline Session off to download regents-yukon.")
                if yukonSkillInstalled { StatusPill("Skill installed", .ready) }
                Spacer(minLength: 4)
                CopyButton("Copy Guarded Command", side: 22, concealed: true, text: yukonCommandText(cfg)).disabled(!canCopyCmd)
                    .tip(yukonTools.yukonPath == nil ? "Install the yukon CLI and click Refresh Tools before copying." : (decision != .allow ? "Guardrails must be clear to copy the launch command." : "Copy the guarded launch command to clipboard."))
                Button("Personal Fleets") {
                    if let url = URL(string: "https://regents.sh/keyfleet/personal") { NSWorkspace.shared.open(url) }
                }.controlSize(.small).buttonStyle(.borderless).disabled(!cloudAllowed)
            }
            if yukonTools.yukonPath == nil {
                Text("`yukon` CLI not found in PATH. Install it and click Refresh Tools below.").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            } else if wiredKey == nil {
                Text("\(cfg.agentCLI) is not wired to Cloak yet — copied command will contain `<cloak-app-key>` placeholder until you wire it above.").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            DownloadSourceLink(url: YukonRunnerConfig.skillURL)

            if let yukonNote {
                Text(yukonNote).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }

            DisclosureGroup("Sprint & Guardrail Options", isExpanded: $showYukonOptions) {
                LabeledContent("Benchmark") {
                    TextField("Benchmark", text: yukonBinding(\.benchmark), prompt: Text(YukonRunnerConfig.defaultBenchmark))
                        .labelsHidden().textFieldStyle(.roundedBorder).font(.callout.monospaced()).frame(maxWidth: 260)
                }
                LabeledContent("Keyfleet ID") {
                    TextField("Keyfleet ID", text: yukonBinding(\.fleetID), prompt: Text("pf_... or fleet_tech_classic"))
                        .labelsHidden().textFieldStyle(.roundedBorder).font(.callout.monospaced()).frame(maxWidth: 220)
                }
                SettingsMenuRow("Anti-basin lens", value: cfg.lens.title, selection: yukonBinding(\.lens)) {
                    ForEach(YukonLens.allCases) { Text($0.title).tag($0) }
                }
                SettingsMenuRow("Agent CLI", value: cfg.agentCLI, selection: yukonBinding(\.agentCLI)) {
                    ForEach(YukonRunnerConfig.supportedAgents, id: \.self) { Text($0).tag($0) }
                }
                Toggle("Pause on battery or Low Power Mode", isOn: yukonBinding(\.pauseOnBattery))
                Toggle("Pause when Mac is thermally throttled", isOn: yukonBinding(\.pauseOnHighThermal))
                Toggle("Overnight window only (11 PM – 7 AM)", isOn: yukonBinding(\.overnightOnly))
                LabeledContent("CLI tools") {
                    HStack(spacing: 6) {
                        StatusPill(yukonTools.yukonPath != nil ? "yukon ready" : "yukon missing", yukonTools.yukonPath != nil ? .ready : .off)
                        StatusPill(yukonTools.regentsPath != nil ? "regents ready" : "regents missing", yukonTools.regentsPath != nil ? .ready : .off)
                        Button("Refresh Tools") { Task { await refreshYukonState() } }.controlSize(.small)
                    }
                }
            }
        } header: {
            HStack(spacing: 8) {
                Text("Compete on Yukon")
                StatusPill(pill.text, pill.tone)
                InfoButton("About Yukon Runner", note: "Routes coding-agent benchmark runs through Cloak Incognito (127.0.0.1:\(settings.doorPort)) behind your Daily spend cap, Private Data Mask, and battery/thermal/overnight gates. Requires Cloak's All modes profile.")
            }
        } footer: {
            Text("Fail-closed: never runs when Daily spend cap or Private Data Mask is off. Uses regents-yukon so fleet teammates share ActiveGraph dead_ends.")
        }
    }

    private var yukonCloudAllowed: Bool {
        settings.securityProfile == .privateCloud && !settings.offlineSessionEnforced
    }

    func refreshYukonState() async {
        let supported = YukonRunnerConfig.supportedAgents
        let (tools, installed, keysByTool) = await Task.detached(priority: .utility) {
            var keys: [String: String] = [:]
            for agent in supported {
                let toolID = agent == "claude" ? "claude-code" : agent
                if let k = AgentAutoWirer.wiredAPIKey(toolID: toolID) { keys[toolID] = k }
            }
            return (YukonRunner.detectTools(), YukonRunner.isSkillInstalled(), keys)
        }.value
        yukonTools = tools; yukonSkillInstalled = installed; yukonWiredKeys = keysByTool
    }

    private func yukonBinding<T>(_ kp: WritableKeyPath<YukonRunnerConfig, T>) -> Binding<T> {
        Binding(get: { settings.yukonRunnerConfig[keyPath: kp] }, set: { var next = settings.yukonRunnerConfig; next[keyPath: kp] = $0; settings.yukonRunnerConfig = next })
    }

    private func currentYukonHostCondition(line: DoorLine) -> YukonHostCondition {
        let onBattery = IOPSGetTimeRemainingEstimate() != kIOPSTimeRemainingUnlimited
        let hour = Calendar.current.component(.hour, from: .now)
        return YukonHostCondition(
            onBattery: onBattery, lowPowerMode: ProcessInfo.processInfo.isLowPowerModeEnabled,
            thermalState: ProcessInfo.processInfo.thermalState, hour: hour,
            cloakDoorOpen: !settings.doorPaused && line == .open,
            spendGuardEnabled: settings.spendGuardEnabled, secretTripwireEnabled: settings.doorBlockSecrets,
            securityProfileAllowsCloud: yukonCloudAllowed
        )
    }

    private func yukonPill(_ decision: YukonRunDecision) -> (text: String, tone: Tone) {
        switch decision {
        case .allow: ("Ready", .ready)
        case .blocked(.disabled): ("Off", .off)
        case .blocked(.spendCapRequired), .blocked(.secretTripwireRequired), .blocked(.securityProfileBlocked): ("Blocked", .blocked)
        case .blocked: ("Paused", .attention)
        }
    }

    private func yukonStatusLine(decision: YukonRunDecision, cfg: YukonRunnerConfig) -> String {
        switch decision {
        case .allow: "Guardrails clear · Cloak Incognito :\(settings.doorPort) · \(cfg.lens.title)\(cfg.fleetID.isEmpty ? "" : " · \(cfg.fleetID)")"
        case .blocked(let reason): reason.summary
        }
    }

    private func yukonWiredKey(_ cfg: YukonRunnerConfig) -> String? {
        let toolID = cfg.agentCLI == "claude" ? "claude-code" : cfg.agentCLI
        return yukonWiredKeys[toolID].flatMap { k in door.apps.contains { $0.matches(apiKey: k) } ? k : nil }
    }

    private func yukonCommandText(_ cfg: YukonRunnerConfig) -> String {
        YukonRunner.launchCommand(config: cfg, doorPort: settings.doorPort, apiKey: yukonWiredKey(cfg) ?? "<cloak-app-key>", bundleID: Bundle.main.bundleIdentifier ?? "sh.regents.cloak")
    }

    private func installYukonSkill() {
        guard yukonCloudAllowed else {
            yukonNote = "Switch Connections to All modes with Offline Session off to download regents-yukon."
            return
        }
        yukonInstallingSkill = true; yukonNote = nil
        Task { @MainActor in
            defer { yukonInstallingSkill = false }
            do {
                let paths = try await YukonRunner.installSkill()
                yukonSkillInstalled = true
                yukonNote = "Installed regents-yukon to \(paths.map(\.path).joined(separator: ", "))."
            } catch { yukonNote = error.localizedDescription }
        }
    }
}
