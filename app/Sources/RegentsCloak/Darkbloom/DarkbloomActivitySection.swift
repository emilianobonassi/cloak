#if DARKBLOOM
import CloakDarkbloom
import SwiftUI

/// Activity & Earnings console: 7d/30d settled insights chart, live session telemetry, and paginated request journal.
struct DarkbloomActivitySection: View {
    enum OutcomeFilter: String, CaseIterable, Identifiable {
        case all = "All", settled = "Settled", completed = "Completed", failed = "Failed"
        var id: Self { self }
    }

    let mode: DarkbloomMode
    var idleMaxRAMGB: Int = 0
    var networkServingAllowed: Bool = true
    var onOpenSettings: (() -> Void)? = nil
    var onRunChecks: (() -> Void)? = nil
    @State private var outcomeFilter: OutcomeFilter = .all
    @State private var visibleRequests = 20

    var body: some View {
        insightsSection
        DarkbloomMonitorSection(mode: mode, idleMaxRAMGB: idleMaxRAMGB)
        requestHistorySection
    }

    @ViewBuilder
    private var insightsSection: some View {
        Section {
            if !networkServingAllowed {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    CaptionNote("Earnings history is paused while network serving is turned off.", font: .callout)
                } trailing: {
                    if let onOpenSettings {
                        Button("Open Settings", action: onOpenSettings)
                            .controlSize(.small)
                            .fixedSize()
                    }
                }
            } else if mode.snapshot?.linked != true {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    CaptionNote(
                        "Link a free Darkbloom account (no deposit required) to see settled 7-day and 30-day earnings.",
                        font: .callout
                    )
                } trailing: {
                    Button("Link Account") { mode.linkAccount() }
                        .buttonStyle(.cloakProminent)
                        .controlSize(.small)
                        .fixedSize()
                }
            } else if let insights = mode.insights {
                let totals = insights.totals
                let totalEarned = totals?.totalMicroUsd ?? Self.saturatingSum(insights.days.map(\.totalMicroUsd))
                let totalJobs = totals?.jobs ?? Self.saturatingSum(insights.days.map(\.jobs))
                let totalPrompt = totals?.promptTokens ?? Self.saturatingSum(insights.days.map(\.promptTokens))
                let totalOut = totals?.completionTokens ?? Self.saturatingSum(insights.days.map(\.completionTokens))
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 115), spacing: 8)], spacing: 8) {
                    DarkbloomMetricTile.view("Settled", DarkbloomCloudEarnings.formatMicroUSD(totalEarned), accent: totalEarned > 0)
                    DarkbloomMetricTile.view(totalJobs == 1 ? "Job" : "Jobs", totalJobs.formatted())
                    DarkbloomMetricTile.view("Prompt Tokens", DarkbloomMetricTile.compactTokens(totalPrompt))
                    DarkbloomMetricTile.view("Output Tokens", DarkbloomMetricTile.compactTokens(totalOut))
                }.padding(.vertical, 2)
                if !insights.days.isEmpty { dailyBars(insights.days) }
                if let caption = ServingQoS.earnToSpendCaption(microUSD: totalEarned) {
                    CaptionNote(caption)
                } else if totalEarned == 0 && totalJobs == 0 {
                    CaptionNote(
                        "No funding or deposit required — settled USD payouts appear here "
                            + "automatically as verified jobs complete."
                    )
                }
            } else if let err = mode.insightsError {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    CaptionNote(err, font: .callout, color: .orange)
                } trailing: { Button("Retry") { mode.refreshInsights(force: true) }.controlSize(.small).fixedSize() }
            } else if mode.refreshingInsights {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading earnings insights…").font(.callout).foregroundStyle(.secondary)
                }
            } else {
                CaptionNote(
                    "No settled earnings recorded in this window yet. "
                        + "No deposit is needed — payouts accrue automatically as verified jobs complete.",
                    font: .callout
                )
            }
            if mode.snapshot?.providerStatus == "untrusted" {
                let note = mode.snapshot?.readiness?.trimmingCharacters(in: .whitespacesAndNewlines)
                let fallback = "Darkbloom hasn't verified this Mac yet, "
                    + "so paid jobs are held until verification passes."
                BannerBox(
                    symbol: "checkmark.shield",
                    tint: .orange,
                    detail: note.flatMap { $0.isEmpty ? nil : $0 } ?? fallback
                ) {
                    if let onRunChecks { Button("Run Checks", action: onRunChecks).controlSize(.small).fixedSize() }
                }
            }
        } header: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                Text("Settled Earnings & Tokens")
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if networkServingAllowed, mode.snapshot?.linked == true {
                        Picker("Window", selection: Binding(get: { mode.insightsWindow }, set: { mode.setInsightsWindow($0) })) {
                            ForEach(DarkbloomMode.InsightsWindow.allCases) { Text($0.label).tag($0) }
                        }.pickerStyle(.segmented).labelsHidden().controlSize(.small).fixedSize()
                        SymbolButton("Refresh Insights", symbol: "arrow.clockwise") { mode.refreshInsights(force: true) }
                            .overhanging().disabled(mode.refreshingInsights)
                    }
                }
            }
        }
    }

    private func dailyBars(_ rawDays: [DarkbloomInsights.Day]) -> some View {
        let days = Array(rawDays.suffix(31))
        let useMoney = days.contains { $0.totalMicroUsd > 0 }
        let peak = max(1, days.map { useMoney ? $0.totalMicroUsd : Self.saturatingAdd($0.completionTokens, $0.promptTokens) }.max() ?? 1)
        return VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 2) {
                Text(useMoney ? "Daily settled USD" : "Daily token volume").font(.caption).foregroundStyle(.secondary)
            } trailing: {
                Text(
                    useMoney
                        ? "Peak \(DarkbloomCloudEarnings.formatMicroUSD(peak))"
                        : "Peak \(DarkbloomMetricTile.compactTokens(peak)) tokens"
                )
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit().lineLimit(1).minimumScaleFactor(0.8)
            }
            HStack(alignment: .bottom, spacing: days.count > 14 ? 2 : 5) {
                ForEach(Array(days.enumerated()), id: \.offset) { _, day in
                    let raw = useMoney ? day.totalMicroUsd : Self.saturatingAdd(day.completionTokens, day.promptTokens)
                    let ratio = min(max(Double(raw) / Double(peak), 0), 1)
                    VStack(spacing: 3) {
                        RoundedRectangle(cornerRadius: 2.5, style: .continuous)
                            .fill(raw > 0 ? Color.accentColor.opacity(0.30 + 0.65 * ratio) : Color.primary.opacity(0.08))
                            .frame(maxWidth: .infinity, minHeight: 3, maxHeight: max(3, 56 * ratio))
                        if days.count <= 10 {
                            Text(verbatim: String(day.id.suffix(5)))
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .monospacedDigit()
                                .lineLimit(1)
                                .minimumScaleFactor(0.65)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: 72, alignment: .bottom)
                    .help(
                        "\(day.id): \(DarkbloomCloudEarnings.formatMicroUSD(day.totalMicroUsd)) · "
                            + "\(day.jobs.formatted()) \(day.jobs == 1 ? "job" : "jobs") · "
                            + "\(DarkbloomMetricTile.compactTokens(day.completionTokens)) out"
                    )
                }
            }
            .frame(height: 74)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(
                "\(days.count)-day Darkbloom activity chart, peak "
                    + (useMoney ? DarkbloomCloudEarnings.formatMicroUSD(peak) : DarkbloomMetricTile.compactTokens(peak))
            )
        }
        .padding(10)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    @ViewBuilder
    private var requestHistorySection: some View {
        let allRecords = mode.requestHistory?.records ?? []
        let filtered = allRecords.filter { rec in
            switch outcomeFilter {
            case .all: true
            case .settled: rec.outcome.caseInsensitiveCompare("settled") == .orderedSame
            case .completed: rec.outcome.caseInsensitiveCompare("completed") == .orderedSame
            case .failed: rec.outcome.caseInsensitiveCompare("failed") == .orderedSame || rec.outcome.caseInsensitiveCompare("cancelled") == .orderedSame
            }
        }
        Section {
            if let err = mode.historyError, allRecords.isEmpty {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    Text(verbatim: err).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Retry") { mode.refreshRequestHistory(force: true) }.controlSize(.small).fixedSize()
                }
            } else if filtered.isEmpty {
                Text(allRecords.isEmpty ? "No local Darkbloom requests logged on this Mac yet." : "No requests match \(outcomeFilter.rawValue).")
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(filtered.prefix(visibleRequests)) { rec in
                    requestRow(rec)
                }
                PagedListFooter(total: filtered.count, visible: $visibleRequests, step: 20, noun: "requests")
            }
        } header: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                HStack(spacing: 6) {
                    Text("Recent Requests")
                    if !allRecords.isEmpty { MetricPill(allRecords.count.formatted()) }
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    Picker("Outcome", selection: $outcomeFilter) {
                        ForEach(OutcomeFilter.allCases) { Text($0.rawValue).tag($0) }
                    }.pickerStyle(.menu).labelsHidden().controlSize(.small).fixedSize()
                    SymbolButton("Refresh Requests", symbol: "arrow.clockwise") { mode.refreshRequestHistory(force: true) }
                        .overhanging().disabled(mode.refreshingHistory)
                }
            }
        } footer: {
            Text("Local request metadata only — prompts and responses are never stored in the journal.").font(.caption).foregroundStyle(.secondary)
        }
        .onChange(of: outcomeFilter) { _, _ in visibleRequests = 20 }
    }

    private func requestRow(_ rec: DarkbloomRequestHistory.Record) -> some View {
        let cleanOutcome = rec.outcome.trimmingCharacters(in: .whitespacesAndNewlines)
        let outcomeText = cleanOutcome.isEmpty ? "Unknown" : cleanOutcome.capitalized
        let tone: Color = switch cleanOutcome.lowercased() {
        case "settled", "completed": .green
        case "failed": .red
        default: .orange
        }
        let inTok = max(0, rec.inputTokens), outTok = max(0, rec.outputTokens)
        let latency = rec.durationMs.flatMap { $0 >= 0 ? ($0 >= 1_000 ? "\((Double($0) / 1_000).formatted(.number.precision(.fractionLength(1)))) s" : "\($0) ms") : nil }
        let meta = [
            "\(inTok.formatted()) in · \(outTok.formatted()) out",
            latency,
            Self.timeLabel(rec.settledAt ?? rec.completedAt ?? rec.startedAt),
        ].compactMap(\.self).joined(separator: " · ")
        let cleanModel = rec.model.trimmingCharacters(in: .whitespacesAndNewlines)
        return AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
            HStack(spacing: 7) {
                Circle().fill(tone).frame(width: 7, height: 7).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: cleanModel.isEmpty ? "Unknown model" : cleanModel).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle)
                        .frame(minWidth: 0, alignment: .leading).environment(\.layoutDirection, .leftToRight).help(cleanModel)
                    Text(verbatim: meta).font(.caption).foregroundStyle(.secondary).monospacedDigit().lineLimit(1).truncationMode(.tail)
                }.frame(minWidth: 0, alignment: .leading)
            }
        } trailing: {
            VStack(alignment: .trailing, spacing: 1) {
                if let micro = rec.earningsMicroUsd {
                    Text(DarkbloomCloudEarnings.formatMicroUSD(micro)).font(.callout.weight(.medium)).foregroundStyle(.green).monospacedDigit().lineLimit(1).minimumScaleFactor(0.8)
                }
                Text(verbatim: outcomeText).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
            }
        }
    }

    private static func saturatingAdd(_ a: UInt64, _ b: UInt64) -> UInt64 {
        let (sum, overflow) = a.addingReportingOverflow(b)
        return overflow ? .max : sum
    }

    private static func saturatingSum(_ values: [UInt64]) -> UInt64 {
        values.reduce(0, saturatingAdd)
    }

    private static func timeLabel(_ epoch: Double?) -> String? {
        guard let epoch, epoch.isFinite, epoch >= 946_684_800, epoch < 1e11 else { return nil }
        let date = Date(timeIntervalSince1970: epoch)
        let delta = Date.now.timeIntervalSince(date)
        if abs(delta) < 15 { return "Just now" }
        if delta < 0 || delta >= 7 * 86_400 { return date.formatted(date: .abbreviated, time: .shortened) }
        return date.formatted(.relative(presentation: .numeric))
    }
}
#endif
