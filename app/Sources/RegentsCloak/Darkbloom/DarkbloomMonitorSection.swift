#if DARKBLOOM
import CloakChat
import CloakDarkbloom
import SwiftUI

/// Isolated 2-second SSE live telemetry section for DarkbloomView.
struct DarkbloomMonitorSection: View {
    let mode: DarkbloomMode
    var idleMaxRAMGB: Int = 0
    @State private var shareArtifact: CloakShareArtifact?

    var body: some View {
        if let snapshot = mode.snapshot {
            let routableCount = snapshot.models.filter { $0.registration == "routable" }.count
            let memoryUsed = snapshot.models.filter(\.loaded).compactMap(\.memoryGb).filter { $0.isFinite && $0 >= 0 }.reduce(0, +)
            let live = snapshot.liveMetrics
            Section {
                LabeledContent("Health") {
                    if snapshot.state == "running" {
                        if mode.setup.job?.mode == .onlyMe { StatusPill("Healthy", .ready) }
                        else if routableCount > 0 {
                            HStack(spacing: 6) { StatusPill("Live", .ready); Text("\(routableCount.formatted()) \(routableCount == 1 ? "model" : "models")").monospacedDigit().foregroundStyle(.secondary) }
                        } else if snapshot.providerStatus == "untrusted" { StatusPill("Not verified", .attention) }
                        else if let status = Self.cleanStatus(snapshot.providerStatus) { StatusPill(status, .attention) }
                        else { StatusPill("Joining", .working) }
                    } else { StatusPill(Self.cleanStatus(snapshot.state) ?? "Unknown", .off) }
                }
                if let budget = snapshot.memory.pinBudgetGb, budget.isFinite, budget >= 0 {
                    let effective = max(0, idleMaxRAMGB > 0 ? min(budget, Double(idleMaxRAMGB)) : budget)
                    let cloakGB = max(0, Double(mode.cloakMemory) / 1_073_741_824), totalRAMGB = max(1, Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824)
                    let combinedGB = cloakGB + memoryUsed
                    VStack(alignment: .leading, spacing: 5) {
                        LabeledContent("Memory") {
                            Text(snapshot.state == "running" && memoryUsed == 0
                                 ? "0.0 / \(effective, format: .number.precision(.fractionLength(1))) GB · loads on demand"
                                 : "\(memoryUsed, format: .number.precision(.fractionLength(1))) / \(effective, format: .number.precision(.fractionLength(1))) GB")
                                .monospacedDigit().foregroundStyle(.secondary)
                        }
                        ProgressView(value: min(max(combinedGB, 0), totalRAMGB), total: totalRAMGB)
                            .tint(combinedGB > totalRAMGB * 0.85 ? .orange : .green).accessibilityLabel("Memory")
                        Text("Cloak \(cloakGB, format: .number.precision(.fractionLength(1))) GB + Darkbloom \(memoryUsed, format: .number.precision(.fractionLength(1))) GB of \(totalRAMGB, format: .number.precision(.fractionLength(0))) GB RAM\(idleMaxRAMGB > 0 ? ", capped at \(idleMaxRAMGB) GB" : "")")
                            .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                    }
                }
                if let tps = live?.resolvedTPS, tps.isFinite, tps >= 0 { LabeledContent("Throughput") { Text("\(tps, format: .number.precision(.fractionLength(1))) tokens/s").monospacedDigit() } }
                if let served = live?.resolvedRequests ?? snapshot.activity?.resolvedRequests, served >= 0 {
                    LabeledContent("Requests") {
                        if let active = live?.resolvedActive, active > 0 { Text("\(served.formatted()) (\(active.formatted()) active)").monospacedDigit() }
                        else { Text(served.formatted()).monospacedDigit().foregroundStyle(.secondary) }
                    }
                }
                if let sessionEarned = snapshot.activity?.earningsMicroUsd, sessionEarned > 0 {
                    LabeledContent("Session Settled") { Text(DarkbloomCloudEarnings.formatMicroUSD(sessionEarned)).fontWeight(.medium).foregroundStyle(.green).monospacedDigit() }
                }
                if let tokens = snapshot.activity?.resolvedTokens, tokens > 0 {
                    LabeledContent("Output Tokens") { Text(tokens.formatted()).monospacedDigit().foregroundStyle(.secondary) }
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
            } header: {
                HStack {
                    Text("Live Monitor")
                    Spacer()
                    CloakShareTriggerButton(title: "Share Idle Film") {
                        let loadedModel = snapshot.models.first(where: \.loaded)?.resolvedDisplayName ?? "Darkbloom MLX Node"
                        let servedReq = live?.resolvedRequests ?? snapshot.activity?.resolvedRequests ?? 0
                        let servedTok = snapshot.activity?.resolvedTokens ?? 0
                        let uptimeText = live?.uptimeSeconds.map {
                            Duration.seconds($0).formatted(.units(allowed: [.days, .hours, .minutes], width: .abbreviated))
                        } ?? "Active"
                        let usd = (snapshot.activity?.earningsMicroUsd).flatMap { $0 > 0 ? DarkbloomCloudEarnings.formatMicroUSD($0) : nil }
                        shareArtifact = .idleEarnings(
                            network: "Darkbloom",
                            modelName: loadedModel,
                            tokensServed: Int(servedTok),
                            requestsServed: Int(servedReq),
                            uptimeLabel: uptimeText,
                            throughputTPS: live?.resolvedTPS,
                            earnedUSDFormatted: usd
                        )
                    }
                }
            }
            .sheet(item: $shareArtifact) { artifact in
                CloakShareSheet(artifact: artifact) { shareArtifact = nil }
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
