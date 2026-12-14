import CloakChat
import SwiftUI

/// Interactive chronological Frontier step-down chart with optional unverified local p50 overlay.
struct YukonFrontierChartView: View {
    let points: [YukonFrontierPoint]
    let unitSuffix: String
    let higherWins: Bool
    let localEstimateMs: Double?
    let onSelectReceipt: (UUID) -> Void
    @State private var hoveredIndex: Int?

    var body: some View {
        let pts = points.filter { $0.scoreValue.isFinite }
        let record = pts.last(where: \.isRecord)
        let subtitle: String = {
            if let idx = hoveredIndex, pts.indices.contains(idx) {
                let pt = pts[idx]
                return "\(pt.solver) · \(pt.scoreText)\(unitSuffix)\(pt.promoted ? " · Promoted" : pt.isRecord ? " · Record" : "")"
            }
            return record.map { "Frontier · \($0.scoreText)\(unitSuffix) (\(pts.count) accepted)" } ?? ""
        }()
        YukonChartCard(
            title: "Frontier progression", subtitle: subtitle,
            accessibilityLabel: "Frontier progression chart",
            accessibilityValue: record.map { "Current record \($0.scoreText)\(unitSuffix) across \(pts.count) accepted submissions, \(higherWins ? "higher wins" : "lower wins")" } ?? "No accepted scores"
        ) {
            if pts.isEmpty {
                Text("No comparable accepted scores to plot yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                let vals = pts.map(\.scoreValue) + (localEstimateMs.flatMap { $0.isFinite ? [$0] : nil } ?? [])
                let rawLo = vals.min() ?? 0, rawHi = vals.max() ?? 1
                let pad = max((rawHi - rawLo) * 0.14, abs(rawLo) * 0.02, 0.5)
                let lo = rawLo - pad, span = max((rawHi + pad) - lo, 1e-9)
                YukonInteractiveCanvas(
                    hoveredIndex: $hoveredIndex,
                    coordsForSize: { size in
                        let w = max(size.width, 1), h = max(size.height, 1)
                        return pts.enumerated().map { idx, pt in
                            CGPoint(
                                x: pts.count <= 1 ? w / 2 : 10 + (w - 20) * CGFloat(idx) / CGFloat(pts.count - 1),
                                y: h - CGFloat((pt.scoreValue - lo) / span) * (h - 16) - 8
                            )
                        }
                    },
                    onTap: { idx in if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) } }
                ) { ctx, size, coords in
                    let h = max(size.height, 1)
                    if let local = localEstimateMs, local.isFinite {
                        let y = h - CGFloat((local - lo) / span) * (h - 16) - 8
                        var dash = Path()
                        dash.move(to: CGPoint(x: 0, y: y))
                        dash.addLine(to: CGPoint(x: size.width, y: y))
                        ctx.stroke(dash, with: .color(.orange.opacity(0.85)), style: StrokeStyle(lineWidth: 1.25, dash: [5, 4]))
                    }
                    var stepPath = Path()
                    var lastY: CGFloat?
                    for (idx, pt) in pts.enumerated() {
                        let c = coords[idx]
                        if pt.isRecord {
                            if let py = lastY {
                                stepPath.addLine(to: CGPoint(x: c.x, y: py))
                                stepPath.addLine(to: c)
                            } else {
                                stepPath.move(to: c)
                            }
                            lastY = c.y
                        } else if let py = lastY, idx == pts.count - 1 {
                            stepPath.addLine(to: CGPoint(x: c.x, y: py))
                        }
                    }
                    ctx.stroke(stepPath, with: .color(.accentColor), style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
                    for (idx, pt) in pts.enumerated() {
                        let c = coords[idx], active = hoveredIndex == idx
                        let r: CGFloat = active ? 5.5 : (pt.promoted ? 4.5 : (pt.isRecord ? 3.8 : 2.6))
                        let rect = CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)
                        ctx.fill(Path(ellipseIn: rect), with: .color(pt.promoted ? .green : (pt.isRecord ? .accentColor : .secondary.opacity(0.45))))
                        if active { ctx.stroke(Path(ellipseIn: rect.insetBy(dx: -2, dy: -2)), with: .color(.primary.opacity(0.5)), lineWidth: 1) }
                    }
                }
                TMFlowLayout(spacing: 12) {
                    legendDot(.accentColor, "Frontier record")
                    legendDot(.green, "Promoted")
                    legendDot(.secondary.opacity(0.55), "Accepted")
                    if let local = localEstimateMs, local.isFinite {
                        legendDot(.orange, String(format: "Local dev p50 · %.2f%@ (unverified)", local, unitSuffix))
                    }
                }
                YukonChartKeyboardControls(count: pts.count, hoveredIndex: $hoveredIndex) { idx in
                    if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) }
                }
            }
        }
    }
}

/// Interactive 2D Pareto scatter plot for multi-objective Yukon tracks.
struct YukonParetoChartView: View {
    let points: [YukonParetoPoint]
    let objectives: [YukonObjective]
    let onSelectReceipt: (UUID) -> Void
    @State private var hoveredIndex: Int?

    var body: some View {
        let pts = points.filter { $0.x.isFinite && $0.y.isFinite }
        let front = pts.filter(\.onFrontier).sorted { $0.x < $1.x }
        let xLabel = objectives.first?.name.isEmpty == false ? objectives[0].name : "Objective 1"
        let yLabel = objectives.count > 1 && !objectives[1].name.isEmpty ? objectives[1].name : "Objective 2"
        let subtitle: String = {
            if let idx = hoveredIndex, pts.indices.contains(idx) {
                let pt = pts[idx]
                return "\(pt.solver) · (\(String(format: "%.3g", pt.x)), \(String(format: "%.3g", pt.y)))\(pt.onFrontier ? " · Frontier" : "")"
            }
            return "\(front.count) non-dominated of \(pts.count) · \(xLabel) vs \(yLabel)"
        }()
        YukonChartCard(
            title: "Pareto frontier", subtitle: subtitle,
            accessibilityLabel: "Pareto frontier scatter plot",
            accessibilityValue: "\(front.count) non-dominated solutions across \(pts.count) points"
        ) {
            if pts.isEmpty {
                Text("No multi-objective numeric coordinates returned for this track.").font(.caption).foregroundStyle(.secondary)
            } else {
                let xLo = pts.map(\.x).min() ?? 0, xSpan = max((pts.map(\.x).max() ?? 1) - xLo, 1e-9)
                let yLo = pts.map(\.y).min() ?? 0, ySpan = max((pts.map(\.y).max() ?? 1) - yLo, 1e-9)
                YukonInteractiveCanvas(
                    hoveredIndex: $hoveredIndex,
                    coordsForSize: { size in
                        let w = max(size.width, 1), h = max(size.height, 1)
                        return pts.map { CGPoint(x: 12 + (w - 24) * CGFloat(($0.x - xLo) / xSpan), y: h - 12 - (h - 24) * CGFloat(($0.y - yLo) / ySpan)) }
                    },
                    onTap: { idx in if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) } }
                ) { ctx, size, coords in
                    let w = max(size.width, 1), h = max(size.height, 1)
                    if front.count >= 2 {
                        var line = Path()
                        for (i, pt) in front.enumerated() {
                            let p = CGPoint(x: 12 + (w - 24) * CGFloat((pt.x - xLo) / xSpan), y: h - 12 - (h - 24) * CGFloat((pt.y - yLo) / ySpan))
                            if i == 0 { line.move(to: p) } else { line.addLine(to: p) }
                        }
                        ctx.stroke(line, with: .color(.accentColor), style: StrokeStyle(lineWidth: 1.75, lineCap: .round, lineJoin: .round))
                    }
                    for (idx, pt) in pts.enumerated() {
                        let c = coords[idx], r: CGFloat = hoveredIndex == idx ? 5.5 : (pt.onFrontier ? 4.2 : 2.8)
                        ctx.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .color(pt.promoted ? .green : (pt.onFrontier ? .accentColor : .secondary.opacity(0.4))))
                    }
                }
                YukonChartKeyboardControls(count: pts.count, hoveredIndex: $hoveredIndex) { idx in
                    if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) }
                }
            }
        }
    }
}

/// Compact local Apple Silicon 5-trial distribution strip with live thermal/power honesty pills.
struct YukonTrialStripView: View {
    let trialsMs: [Double]
    let officialBest: Double?
    let higherWins: Bool
    let unitSuffix: String

    private var thermalLabel: String {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: "Thermal nominal"
        case .fair: "Thermal fair"
        case .serious: "Thermal serious"
        case .critical: "Thermal critical"
        @unknown default: "Thermal unknown"
        }
    }

    var body: some View {
        let sorted = trialsMs.filter { $0.isFinite && $0 > 0 }.sorted()
        let median = YukonExperiment.median(of: sorted)
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 8) {
                StatusPill("Local Dev Estimate · Unverified", .attention).fixedSize()
                StatusPill(thermalLabel, ProcessInfo.processInfo.thermalState == .nominal ? .ready : .attention).fixedSize()
                if ProcessInfo.processInfo.isLowPowerModeEnabled { StatusPill("Low Power Mode", .attention).fixedSize() }
            }
            if let med = median, let lo = sorted.first, let hi = sorted.last {
                TMFlowLayout(spacing: 12) {
                    Text(verbatim: String(format: "p50 %.2f%@", med, unitSuffix)).font(.headline.monospacedDigit())
                    Text(verbatim: String(format: "range %.2f–%.2f%@ (%d trials)", lo, hi, unitSuffix, sorted.count))
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    if let off = officialBest, off.isFinite {
                        let gap = higherWins ? (med - off) : (off - med)
                        Text(verbatim: String(format: "%@%.2f%@ vs official", gap >= 0 ? "+" : "", gap, unitSuffix))
                            .font(.caption.monospacedDigit()).foregroundStyle(gap >= 0 ? .green : .secondary)
                    }
                }
                Canvas { ctx, size in
                    let span = max(hi - lo, 0.001), y = size.height / 2
                    ctx.fill(Path(roundedRect: CGRect(x: 8, y: y - 1.5, width: max(size.width - 16, 1), height: 3), cornerRadius: 1.5), with: .color(.primary.opacity(0.12)))
                    for sample in sorted {
                        let x = sorted.count == 1 ? size.width / 2 : 8 + (size.width - 16) * CGFloat((sample - lo) / span)
                        ctx.fill(Path(ellipseIn: CGRect(x: x - 3.5, y: y - 3.5, width: 7, height: 7)), with: .color(.secondary.opacity(0.75)))
                    }
                    let mx = sorted.count == 1 ? size.width / 2 : 8 + (size.width - 16) * CGFloat((med - lo) / span)
                    ctx.fill(Path(roundedRect: CGRect(x: mx - 2, y: 2, width: 4, height: size.height - 4), cornerRadius: 2), with: .color(.orange))
                }.frame(height: 18)
            } else {
                Text("Record local trials on any hypothesis card to compare your Mac estimate against official results.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Local trial distribution")
        .accessibilityValue(median.map { String(format: "Unverified local median %.2f%@ across %d trials", $0, unitSuffix, sorted.count) } ?? "No local trials recorded")
    }
}

private struct YukonInteractiveCanvas: View {
    @Binding var hoveredIndex: Int?
    let coordsForSize: (CGSize) -> [CGPoint]
    let onTap: (Int) -> Void
    let draw: (inout GraphicsContext, CGSize, [CGPoint]) -> Void

    var body: some View {
        GeometryReader { geo in
            let coords = coordsForSize(geo.size)
            Canvas { ctx, size in
                for frac in [0.25, 0.5, 0.75] {
                    var p = Path()
                    p.move(to: CGPoint(x: 0, y: size.height * frac))
                    p.addLine(to: CGPoint(x: size.width, y: size.height * frac))
                    ctx.stroke(p, with: .color(.primary.opacity(0.06)), lineWidth: 1)
                }
                draw(&ctx, size, coords)
            }
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                switch phase {
                case .active(let loc):
                    hoveredIndex = coords.enumerated().min { hypot($0.element.x - loc.x, $0.element.y - loc.y) < hypot($1.element.x - loc.x, $1.element.y - loc.y) }?.offset
                case .ended: hoveredIndex = nil
                }
            }
            .onTapGesture { if let idx = hoveredIndex { onTap(idx) } }
        }
        .frame(height: 124)
    }
}

private struct YukonChartCard<Content: View>: View {
    let title, subtitle, accessibilityLabel, accessibilityValue: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: title).font(.subheadline.weight(.semibold))
                Spacer(minLength: 8)
                if !subtitle.isEmpty { Text(verbatim: subtitle).font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1) }
            }
            content
        }
        .padding(12)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
        .accessibilityElement(children: .combine).accessibilityLabel(accessibilityLabel).accessibilityValue(accessibilityValue)
    }
}

private func legendDot(_ color: Color, _ label: String) -> some View {
    HStack(spacing: 5) {
        Circle().fill(color).frame(width: 7, height: 7).accessibilityHidden(true)
        Text(verbatim: label).font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
    }
}

private struct YukonChartKeyboardControls: View {
    let count: Int
    @Binding var hoveredIndex: Int?
    let onOpen: (Int) -> Void

    var body: some View {
        HStack(spacing: 6) {
            Spacer(minLength: 4)
            Button { step(-1) } label: { Image(systemName: "chevron.left") }
                .controlSize(.small).accessibilityLabel("Previous plotted submission")
            Button { step(1) } label: { Image(systemName: "chevron.right") }
                .controlSize(.small).accessibilityLabel("Next plotted submission")
            if let idx = hoveredIndex, idx >= 0, idx < count {
                Button("Inspect receipt") { onOpen(idx) }.controlSize(.small)
            }
        }
    }

    private func step(_ delta: Int) {
        guard count > 0 else { return }
        let cur = hoveredIndex ?? (delta > 0 ? -1 : count)
        hoveredIndex = (cur + delta + count) % count
    }
}
