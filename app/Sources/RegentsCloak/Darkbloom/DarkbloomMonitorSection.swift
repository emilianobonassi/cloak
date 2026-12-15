#if DARKBLOOM
import CloakDarkbloom
import SwiftUI

/// Isolated 2-second SSE live telemetry section for DarkbloomView.
struct DarkbloomMonitorSection: View {
    let mode: DarkbloomMode
    var idleMaxRAMGB: Int = 0

    var body: some View {
        if let snapshot = mode.snapshot {
            let routableCount = snapshot.models.filter { $0.registration == "routable" }.count
            let autopilotPool = snapshot.models.filter { $0.registration == "autopilot" }.count
            let estimatedMemory = snapshot.models.filter(\.loaded).compactMap(\.memoryGb).filter { $0.isFinite && $0 >= 0 }.reduce(0, +)
            let memoryUsed = snapshot.memory.activeGb.flatMap { $0.isFinite && $0 >= 0 ? $0 : nil } ?? estimatedMemory
            let live = snapshot.liveMetrics
            let activeRequests = snapshot.activity?.activeRequests ?? live?.resolvedActive
            let waitingRequests = snapshot.activity?.waitingRequests ?? 0
            Section("Live Monitor") {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .flow) { Text("Health") } trailing: {
                    if snapshot.state == "running" {
                        if mode.setup.job?.mode == .onlyMe { CalmStatusLabel("Healthy", .ready) }
                        else if routableCount > 0 {
                            TMFlowLayout(spacing: 6) {
                                CalmStatusLabel("Live", .ready).fixedSize()
                                let unit = routableCount == 1 ? "model" : "models"
                                Text("\(routableCount.formatted()) \(unit)")
                                    .monospacedDigit()
                                    .foregroundStyle(.secondary)
                            }
                        } else if let ap = snapshot.autopilot, ap.enabled, snapshot.providerStatus == "online" {
                            TMFlowLayout(spacing: 6) {
                                CalmStatusLabel(ap.paused ? "Autopilot paused" : "Autopilot", ap.paused ? .off : .ready).fixedSize()
                                if autopilotPool > 0 { Text("\(autopilotPool.formatted()) in pool").monospacedDigit().foregroundStyle(.secondary) }
                            }
                        } else if snapshot.providerStatus == "untrusted" {
                            CalmStatusLabel("Not verified", .attention)
                        } else if let status = Self.cleanStatus(snapshot.providerStatus) {
                            CalmStatusLabel(status, .attention, truncatable: status.count > 16)
                                .help(status)
                        } else {
                            CalmStatusLabel("Joining", .working)
                        }
                    } else {
                        let st = Self.cleanStatus(snapshot.state) ?? "Unknown"
                        CalmStatusLabel(st, .off, truncatable: st.count > 16).help(st)
                    }
                }
                if let budget = snapshot.memory.pinBudgetGb, budget.isFinite, budget >= 0 {
                    let effective = max(0, idleMaxRAMGB > 0 ? min(budget, Double(idleMaxRAMGB)) : budget)
                    let cloakGB = max(0, Double(mode.cloakMemory) / 1_073_741_824), totalRAMGB = max(1, Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824)
                    let combinedGB = cloakGB + memoryUsed
                    VStack(alignment: .leading, spacing: 5) {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 2) { Text("Memory") } trailing: {
                            Text(snapshot.state == "running" && memoryUsed == 0
                                 ? "0.0 / \(effective, format: .number.precision(.fractionLength(1))) GB · loads on demand"
                                 : "\(memoryUsed, format: .number.precision(.fractionLength(1))) / \(effective, format: .number.precision(.fractionLength(1))) GB")
                                .monospacedDigit().foregroundStyle(.secondary).lineLimit(1).minimumScaleFactor(0.85)
                        }
                        ProgressView(value: min(max(combinedGB, 0), totalRAMGB), total: totalRAMGB)
                            .tint(combinedGB > totalRAMGB * 0.85 ? .orange : .green).accessibilityLabel("Memory")
                        Text("Cloak \(cloakGB, format: .number.precision(.fractionLength(1))) GB + Darkbloom \(memoryUsed, format: .number.precision(.fractionLength(1))) GB of \(totalRAMGB, format: .number.precision(.fractionLength(0))) GB RAM\(idleMaxRAMGB > 0 ? ", capped at \(idleMaxRAMGB) GB" : "")")
                            .font(.caption2).foregroundStyle(.secondary).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                    }
                }
                if let tps = live?.resolvedTPS, tps.isFinite, tps >= 0 { LabeledContent("Throughput") { Text("\(tps, format: .number.precision(.fractionLength(1))) tokens/s").monospacedDigit() } }
                if let served = live?.resolvedRequests ?? snapshot.activity?.resolvedRequests, served >= 0 {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 2) { Text("Requests") } trailing: {
                        let liveParts = [
                            activeRequests.flatMap { $0 > 0 ? "\($0.formatted()) active" : nil },
                            waitingRequests > 0 ? "\(waitingRequests.formatted()) waiting" : nil,
                        ].compactMap(\.self)
                        if !liveParts.isEmpty {
                            Text("\(served.formatted()) (\(liveParts.joined(separator: ", ")))")
                                .monospacedDigit()
                                .lineLimit(1)
                                .minimumScaleFactor(0.85)
                        } else {
                            Text(served.formatted()).monospacedDigit().foregroundStyle(.secondary)
                        }
                    }
                }
                if let sessionEarned = snapshot.activity?.earningsMicroUsd, sessionEarned > 0 {
                    LabeledContent("Session Settled") { Text(DarkbloomCloudEarnings.formatMicroUSD(sessionEarned)).fontWeight(.medium).foregroundStyle(.green).monospacedDigit() }
                }
                if let tokens = snapshot.activity?.resolvedTokens, tokens > 0 {
                    LabeledContent("Output Tokens") { Text(tokens.formatted()).monospacedDigit().foregroundStyle(.secondary) }
                }
                if let cached = snapshot.activity?.cachedInputTokens, cached > 0 {
                    LabeledContent("Cached Prompt Tokens") { Text(cached.formatted()).monospacedDigit().foregroundStyle(.secondary) }
                }
                if let uptime = live?.uptimeSeconds, uptime.isFinite, uptime >= 0, uptime < 1e11 {
                    LabeledContent("Uptime") { Text(Duration.seconds(uptime).formatted(.units(allowed: [.days, .hours, .minutes], width: .abbreviated))).monospacedDigit().foregroundStyle(.secondary) }
                } else if snapshot.state == "running", let startDate = Self.validStartDate(snapshot.activity?.startedAt) {
                    LabeledContent("Uptime") { Text(timerInterval: startDate...Date.distantFuture, countsDown: false).monospacedDigit().foregroundStyle(.secondary) }
                } else if let since = mode.connectedSince {
                    LabeledContent("Connected") { Text(timerInterval: min(since, .now)...Date.distantFuture, countsDown: false).monospacedDigit().foregroundStyle(.secondary) }
                }
                if let beat = mode.lastHeartbeat {
                    TimelineView(.periodic(from: beat, by: 5)) { ctx in
                        let age = max(0, Int(ctx.date.timeIntervalSince(beat)))
                        LabeledContent("Last Update") { Text(verbatim: Self.ageText(age, beat: beat)).monospacedDigit().foregroundStyle(age > 15 ? .orange : .secondary) }
                    }
                }
            }
        }
    }

    private static func cleanStatus(_ raw: String?) -> String? {
        guard let t = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty else { return nil }
        return t.replacingOccurrences(of: "_", with: " ").capitalized
    }

    private static func validStartDate(_ raw: Double?) -> Date? {
        guard let raw, raw.isFinite, raw > 0 else { return nil }
        let sec = raw > 1e11 ? raw / 1_000 : raw
        guard sec >= 946_684_800, sec < 1e11 else { return nil }
        return Date(timeIntervalSince1970: min(max(sec, 946_684_800), Date.now.timeIntervalSince1970))
    }

    private static func ageText(_ age: Int, beat: Date) -> String {
        if age < 5 { return "Just now" }
        if age >= 7 * 86_400 { return beat.formatted(date: .abbreviated, time: .shortened) }
        return "\(Duration.seconds(age).formatted(.units(allowed: [.days, .hours, .minutes, .seconds], width: .abbreviated, maximumUnitCount: 2))) ago"
    }
}
#endif
