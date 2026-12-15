#if DARKBLOOM
import CloakDarkbloom
import SwiftUI

/// Live 1 Hz Apple Silicon hardware telemetry strip backed by Darkbloom's loopback /control/v1/hardware API.
struct DarkbloomHardwareStrip: View {
    let topology: DarkbloomHardware.Topology?
    let sample: DarkbloomHardware.Sample?

    var body: some View {
        if topology != nil || sample != nil {
            Section {
                VStack(alignment: .leading, spacing: 10) {
                    headerRow
                    if let sample {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 155), spacing: 8)], spacing: 8) {
                            gpuCard(sample)
                            powerClockCard(sample)
                            memoryBandwidthCard(sample)
                            cpuAneCard(sample)
                        }
                    } else {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Waiting for live Apple Silicon sample…").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }.padding(.vertical, 2)
            } header: {
                Text("Apple Silicon")
            } footer: {
                Text("Live loopback hardware counters sampled at 1 Hz only while this tab is open. Nothing leaves this Mac.").font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private var specSummary: String {
        var parts: [String] = []
        if let cores = topology?.gpu.cores, cores > 0 { parts.append("\(cores)-core GPU") }
        if let total = topology?.memory.totalGb, total.isFinite, total > 0 {
            parts.append("\(total.formatted(.number.precision(.fractionLength(0)))) GB unified")
        }
        if let bw = topology?.memory.peakBandwidthGbps, bw.isFinite, bw > 0 {
            parts.append("\(bw.formatted(.number.precision(.fractionLength(0)))) GB/s peak")
        }
        return parts.joined(separator: " · ")
    }

    private var headerRow: some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .flow) {
            VStack(alignment: .leading, spacing: 2) {
                let chip = topology?.chip.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let chipTitle = chip.isEmpty ? "Apple Silicon" : chip
                Text(verbatim: chipTitle).font(.subheadline.weight(.semibold)).lineLimit(1).truncationMode(.tail).help(chipTitle)
                let specs = specSummary
                if !specs.isEmpty {
                    Text(verbatim: specs)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(specs)
                }
            }.frame(minWidth: 0, alignment: .leading)
        } trailing: {
            TMFlowLayout(spacing: 6) {
                if let thermal = sample?.thermal.state {
                    let clean = thermal.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    let tone: Tone = clean == "nominal" ? .ready : (clean == "fair" ? .off : .attention)
                    let label = "Thermal: \(clean.isEmpty ? "Unknown" : clean.capitalized)"
                    CalmStatusLabel(label, tone, truncatable: label.count > 20)
                }
                if let pressure = sample?.memory.pressure?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(), !pressure.isEmpty {
                    let tone: Tone = pressure == "normal" ? .ready : .attention
                    let label = "RAM: \(pressure.capitalized)"
                    CalmStatusLabel(label, tone, truncatable: label.count > 18)
                }
            }
        }
    }

    private func gpuCard(_ sample: DarkbloomHardware.Sample) -> some View {
        let util = Self.clampedUnit(sample.gpu.utilization)
        let share = Self.clampedUnit(sample.gpu.providerShare)
        let vram = sample.gpu.memoryInUseGb.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        let highlight = sample.provider.running && (share ?? 0) > 0.01
        return metricTile(title: "GPU", highlighted: highlight) {
            Text(util.map { $0.formatted(.percent.precision(.fractionLength(0))) } ?? "—")
                .font(.title3.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.75)
            meterBar(value: util ?? 0, tint: highlight ? .green : .accentColor)
            let sub = [
                share.map { "Darkbloom \($0.formatted(.percent.precision(.fractionLength(0))))" },
                vram.map { "\($0.formatted(.number.precision(.fractionLength(1)))) GB GPU" },
            ].compactMap(\.self).joined(separator: " · ")
            let subText = sub.isEmpty ? "Idle" : sub
            Text(verbatim: subText)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .lineLimit(1)
                .truncationMode(.tail)
                .help(subText)
        }
    }

    private func powerClockCard(_ sample: DarkbloomHardware.Sample) -> some View {
        let watts = sample.gpu.powerW.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        let mhz = sample.gpu.frequencyMhz.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        let maxMhz = topology?.gpu.maxMhz.flatMap { $0 > 0 ? Double($0) : nil }
        let ratio = (mhz != nil && maxMhz != nil) ? min(max(mhz! / maxMhz!, 0), 1) : 0
        return metricTile(title: "GPU Power & Clock", highlighted: false) {
            Text(watts.map { "\($0.formatted(.number.precision(.fractionLength(1)))) W" } ?? "—")
                .font(.title3.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.75)
            meterBar(value: ratio, tint: .secondary)
            let freq = mhz.map { "\($0.formatted(.number.precision(.fractionLength(0)))) MHz" } ?? "Pending"
            let peak = maxMhz.map { " / \($0.formatted(.number.precision(.fractionLength(0)))) MHz" } ?? ""
            let clockText = freq + peak
            Text(verbatim: clockText)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .lineLimit(1)
                .truncationMode(.tail)
                .help(clockText)
        }
    }

    private func memoryBandwidthCard(_ sample: DarkbloomHardware.Sample) -> some View {
        let bw = sample.memory.bandwidthGbps.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        let peak = topology?.memory.peakBandwidthGbps.flatMap { $0.isFinite && $0 > 0 ? $0 : nil }
        let used = sample.memory.usedGb.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        let wired = sample.memory.wiredGb.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        let ratio = (bw != nil && peak != nil) ? min(max(bw! / peak!, 0), 1) : 0
        return metricTile(title: "DRAM Bandwidth", highlighted: false) {
            Text(bw.map { "\($0.formatted(.number.precision(.fractionLength(1)))) GB/s" } ?? "—")
                .font(.title3.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.75)
            meterBar(value: ratio, tint: .accentColor)
            let sub = [
                used.map { "\($0.formatted(.number.precision(.fractionLength(1)))) GB used" },
                wired.map { "\($0.formatted(.number.precision(.fractionLength(1)))) wired" },
            ].compactMap(\.self).joined(separator: " · ")
            let memSub = sub.isEmpty ? "Unified memory" : sub
            Text(verbatim: memSub)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .lineLimit(1)
                .truncationMode(.tail)
                .help(memSub)
        }
    }

    private func cpuAneCard(_ sample: DarkbloomHardware.Sample) -> some View {
        let loads = sample.cpu.load.compactMap(Self.clampedUnit)
        let avgCPU = loads.isEmpty ? nil : (loads.reduce(0, +) / Double(loads.count))
        let aneActive = Self.clampedUnit(sample.ane.active)
        let aneWatts = sample.ane.powerW.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
        return metricTile(title: "CPU & Neural Engine", highlighted: false) {
            Text(avgCPU.map { $0.formatted(.percent.precision(.fractionLength(0))) } ?? "—")
                .font(.title3.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.75)
            cpuClusterBars(loads: sample.cpu.load)
            let aneText: String = {
                if let w = aneWatts { return "ANE \(w.formatted(.number.precision(.fractionLength(1)))) W" }
                if let a = aneActive { return "ANE \(a.formatted(.percent.precision(.fractionLength(0)))) active" }
                return topology?.ane.present == true ? "ANE idle" : "No ANE"
            }()
            let summary = loads.isEmpty ? aneText : "\(loads.count) \(loads.count == 1 ? "core" : "cores") · \(aneText)"
            Text(verbatim: summary)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .lineLimit(1)
                .truncationMode(.tail)
                .help(summary)
        }
    }

    @ViewBuilder
    private func cpuClusterBars(loads: [Double]) -> some View {
        let clamped = loads.prefix(32).map { Self.clampedUnit($0) ?? 0 }
        if clamped.isEmpty {
            meterBar(value: 0, tint: .secondary)
        } else {
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(clamped.enumerated()), id: \.offset) { _, value in
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(Color.accentColor.opacity(0.25 + 0.70 * value))
                        .frame(maxWidth: .infinity, minHeight: 2, maxHeight: max(2, 10 * value))
                }
            }
            .frame(height: 10, alignment: .bottom)
            .accessibilityHidden(true)
        }
    }

    private func meterBar(value: Double, tint: Color) -> some View {
        let safe = value.isFinite ? min(max(value, 0), 1) : 0
        return GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(Color.primary.opacity(0.08))
                Capsule().fill(tint).frame(width: min(geo.size.width, max(safe > 0 ? 3 : 0, geo.size.width * safe)))
            }
        }
        .frame(height: 5)
        .accessibilityHidden(true)
    }

    private func metricTile<Content: View>(title: String, highlighted: Bool, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(title).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(highlighted ? Color.green.opacity(0.08) : Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(highlighted ? Color.green.opacity(0.28) : Color.primary.opacity(0.07), lineWidth: 1))
    }

    private static func clampedUnit(_ raw: Double?) -> Double? {
        guard let raw, raw.isFinite else { return nil }
        return min(max(raw, 0), 1)
    }
}
#endif
