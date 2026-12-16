#if DARKBLOOM
import CloakDarkbloom
import SwiftUI

/// Native Darkbloom fan/cooling telemetry + controls and native daemon schedule/settings editor.
struct DarkbloomHardwareControlsSection: View {
    let mode: DarkbloomMode
    @State private var customCooling = false
    @State private var targetSpeed: Double = 70
    @State private var tempThreshold: Double = 55
    @State private var syncedCoolingKey: String?

    @State private var scheduleEnabled = false
    @State private var selectedDays: Set<String> = ["mon", "tue", "wed", "thu", "fri"]
    @State private var startHour = 22
    @State private var endHour = 7
    @State private var idleMinutes = 60
    @State private var autoUpdate = true
    @State private var startupPreload = true
    @State private var syncedSettingsRevision: String?

    private static let allDays: [(id: String, label: String)] = [
        ("mon", "Mon"), ("tue", "Tue"), ("wed", "Wed"), ("thu", "Thu"), ("fri", "Fri"), ("sat", "Sat"), ("sun", "Sun"),
    ]
    private static let idleOptions: [(Int, String)] = [(0, "Always loaded"), (15, "15 min"), (30, "30 min"), (60, "60 min"), (120, "2 hr")]

    var body: some View {
        coolingSection
        nativeScheduleSection
    }

    @ViewBuilder
    private var coolingSection: some View {
        Section {
            if let cooling = mode.cooling {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .flow) {
                    Text("Thermal & Fan Mode")
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        if let temp = cooling.temperature, temp.isFinite, temp > 0, temp < 150 {
                            Text("\(temp, format: .number.precision(.fractionLength(1)))°C").font(.callout.weight(.medium)).monospacedDigit().fixedSize()
                        }
                        let rawMode = cooling.mode.trimmingCharacters(in: .whitespacesAndNewlines)
                        let modeLabel = cooling.enabled == true ? "Custom" : (rawMode.isEmpty ? "Auto" : rawMode.capitalized)
                        CalmStatusLabel(modeLabel, cooling.enabled == true ? .ready : .off, truncatable: modeLabel.count > 16)
                            .help(modeLabel)
                    }
                }
                ForEach(Array(cooling.fans.prefix(8).enumerated()), id: \.offset) { idx, fan in
                    let rpm = fan.rpm.isFinite ? max(0, min(fan.rpm, 50_000)) : 0
                    let validMaxRpm = fan.maxRpm.isFinite && fan.maxRpm > 0 ? min(fan.maxRpm, 50_000) : nil
                    let ratio = validMaxRpm.map { min(max(rpm / $0, 0), 1) } ?? 0
                    let rpmText = Int(rpm.rounded()).formatted()
                    let rpmReadout = validMaxRpm.map {
                        "\(rpmText) / \(Int($0.rounded()).formatted()) RPM"
                    } ?? "\(rpmText) RPM"
                    let baseName = fan.name.trimmingCharacters(in: .whitespacesAndNewlines)
                    let resolvedBase = baseName.isEmpty ? "Fan" : baseName
                    let label = cooling.fans.count > 1 ? "\(resolvedBase) \(idx + 1)" : resolvedBase
                    VStack(alignment: .leading, spacing: 4) {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 2) {
                            Text(verbatim: label).lineLimit(1).truncationMode(.middle).frame(minWidth: 0, alignment: .leading).help(label)
                        } trailing: {
                            Text(verbatim: rpmReadout)
                                .font(.callout).foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
                        }
                        ProgressView(value: ratio).tint(ratio > 0.80 ? .orange : .accentColor).accessibilityLabel(label)
                    }
                }
                if cooling.supported, cooling.controlAvailable == true {
                    Toggle("Custom Fan Curve", isOn: $customCooling)
                    if customCooling {
                        adaptiveSliderRow("Target Speed", value: $targetSpeed, range: 60...90, readout: "\(Int(targetSpeed))%")
                        adaptiveSliderRow("Kick-In Temp", value: $tempThreshold, range: 40...90, readout: "\(Int(tempThreshold))°C")
                    }
                    HStack {
                        Spacer()
                        Button("Apply Fan Control") {
                            mode.applyCooling(enabled: customCooling, speed: customCooling ? Int(targetSpeed) : nil, temperature: customCooling ? Int(tempThreshold) : nil)
                        }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    }
                }
            } else if let err = mode.coolingError {
                Text(verbatim: err).font(.callout).foregroundStyle(.secondary)
            } else if mode.refreshingCooling {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Reading Mac fan telemetry…").font(.callout).foregroundStyle(.secondary)
                }
            } else {
                Text("Fan telemetry isn't loaded yet.").font(.callout).foregroundStyle(.secondary)
            }
        } header: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) { Text("Cooling & Fans") } trailing: {
                SymbolButton("Refresh Cooling", symbol: "arrow.clockwise") { mode.refreshCooling(force: true) }
                    .overhanging().disabled(mode.refreshingCooling)
            }
        } footer: {
            Text("Custom fan curves use Darkbloom's signed helper and prompt for your macOS administrator password.").font(.caption).foregroundStyle(.secondary)
        }
        .onChange(of: mode.cooling, initial: true) { _, latest in
            guard let latest else { return }
            let key = "\(latest.enabled == true)|\(latest.speed ?? -1)|\(latest.threshold ?? -1)|\(latest.mode)"
            guard key != syncedCoolingKey else { return }
            syncedCoolingKey = key
            customCooling = latest.enabled == true
            if let s = latest.speed, (60...90).contains(s) { targetSpeed = Double(s) }
            if let t = latest.threshold, (40...90).contains(t) { tempThreshold = Double(t) }
        }
    }

    private func adaptiveSliderRow(_ title: String, value: Binding<Double>, range: ClosedRange<Double>, readout: String) -> some View {
        let slider = Slider(value: value, in: range, step: 5).accessibilityLabel(title).accessibilityValue(readout)
        let label = Text(readout).font(.callout).foregroundStyle(.secondary).monospacedDigit().fixedSize()
        return ViewThatFits(in: .horizontal) {
            LabeledContent(title) {
                HStack(spacing: 10) {
                    slider.frame(minWidth: 100, idealWidth: 160, maxWidth: 190)
                    label
                }
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(title)
                    Spacer(minLength: 8)
                    label
                }
                slider
            }
        }
    }

    @ViewBuilder
    private var nativeScheduleSection: some View {
        let canSave = mode.snapshot?.settings?.revision?.isEmpty == false
        Section {
            Toggle("Native Serving Schedule", isOn: $scheduleEnabled)
            if scheduleEnabled {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Days").font(.caption).foregroundStyle(.secondary)
                    TMFlowLayout(spacing: 6) {
                        ForEach(Self.allDays, id: \.id) { day in
                            let on = selectedDays.contains(day.id)
                            Button(day.label) {
                                if on, selectedDays.count > 1 { selectedDays.remove(day.id) } else { selectedDays.insert(day.id) }
                            }
                            .buttonStyle(.bordered)
                            .tint(on ? .accentColor : .secondary)
                            .controlSize(.small)
                            .accessibilityAddTraits(on ? .isSelected : [])
                        }
                    }
                }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                    Text("Serving Window")
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        Picker("Start", selection: $startHour) { ForEach(0..<24, id: \.self) { Text(Self.hourText($0)).tag($0) } }.labelsHidden().fixedSize()
                        Text("to").foregroundStyle(.secondary).fixedSize()
                        Picker("End", selection: $endHour) { ForEach(0..<24, id: \.self) { Text(Self.hourText($0)).tag($0) } }.labelsHidden().fixedSize()
                    }
                }
            }
            SettingsMenuRow("Idle Model Unload", value: Self.idleLabel(idleMinutes), selection: $idleMinutes) {
                let options = Self.idleOptions.contains(where: { $0.0 == idleMinutes })
                    ? Self.idleOptions
                    : (Self.idleOptions + [(idleMinutes, Self.idleLabel(idleMinutes))]).sorted { $0.0 < $1.0 }
                ForEach(options, id: \.0) { Text($0.1).tag($0.0) }
            }
            Toggle("Automatic Darkbloom Updates", isOn: $autoUpdate)
            Toggle("Preload Model at Startup", isOn: $startupPreload)
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                if !canSave {
                    Text("Connect to Darkbloom to edit daemon settings.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Spacer(minLength: 0)
                }
            } trailing: {
                Button("Save to Darkbloom") {
                    let daysOrdered = Self.allDays.map(\.id).filter { selectedDays.contains($0) }
                    let schedule = DarkbloomSchedule(
                        enabled: scheduleEnabled,
                        windows: scheduleEnabled && !daysOrdered.isEmpty
                            ? [DarkbloomSchedule.Window(days: daysOrdered, start: String(format: "%02d:00", startHour), end: String(format: "%02d:00", endHour))]
                            : []
                    )
                    mode.applyNativeSettings(idleMinutes: idleMinutes, autoUpdate: autoUpdate, schedule: schedule, startupPreload: startupPreload)
                }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(!canSave)
            }
        } header: {
            Text("Darkbloom Daemon Schedule & Settings")
        } footer: {
            Text("Saved directly to Darkbloom's provider.toml so serving hours and idle unloading persist even when Cloak is closed.").font(.caption).foregroundStyle(.secondary)
        }
        .onChange(of: mode.snapshot?.settings, initial: true) { _, latest in
            guard let latest, latest.revision != syncedSettingsRevision else { return }
            syncedSettingsRevision = latest.revision
            if let m = latest.idleMinutes { idleMinutes = m }
            if let u = latest.autoUpdate { autoUpdate = u }
            if let p = latest.startupPreload { startupPreload = p }
            if let sched = latest.schedule {
                scheduleEnabled = sched.enabled
                if let first = sched.windows.first {
                    let valid = Set(first.days.map { $0.lowercased() }).intersection(Self.allDays.map(\.id))
                    if !valid.isEmpty { selectedDays = valid }
                    if let sh = Int(first.start.prefix(2)), (0..<24).contains(sh) { startHour = sh }
                    if let eh = Int(first.end.prefix(2)), (0..<24).contains(eh) { endHour = eh }
                }
            }
        }
    }

    private static func hourText(_ h: Int) -> String { String(format: "%02d:00", ((h % 24) + 24) % 24) }
    private static func idleLabel(_ m: Int) -> String { m == 0 ? "Always loaded" : (m >= 60 && m % 60 == 0 ? "\(m / 60) hr" : "\(m) min") }
}
#endif
