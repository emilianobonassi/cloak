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
                return "\(solverLabel(pt.solver)) · \(pt.scoreText)\(unitSuffix)\(pt.promoted ? " · Promoted" : pt.isRecord ? " · Record" : "")"
            }
            return record.map { "Frontier · \($0.scoreText)\(unitSuffix) (\(pts.count.formatted()) accepted)" } ?? ""
        }()
        let a11yValue = record.map { "Current record \($0.scoreText)\(unitSuffix) across \(pts.count.formatted()) accepted \(pts.count == 1 ? "submission" : "submissions"), \(higherWins ? "higher wins" : "lower wins")" } ?? "No accepted scores"
        YukonChartCard(title: "Frontier progression", subtitle: subtitle) {
            if pts.isEmpty {
                Text("No comparable accepted scores to plot yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                let bounds = axisBounds(pts.map(\.scoreValue) + (localEstimateMs.flatMap { $0.isFinite ? [$0] : nil } ?? []))
                YukonInteractiveCanvas(
                    hoveredIndex: $hoveredIndex, accessibilityLabel: "Frontier progression chart", accessibilityValue: a11yValue,
                    coordsForSize: { size in
                        let w = max(size.width, 1), h = max(size.height, 1)
                        return pts.enumerated().map { idx, pt in
                            let x: CGFloat = pts.count <= 1 ? w / 2 : 10 + (w - 20) * CGFloat(idx) / CGFloat(pts.count - 1)
                            let y = h - (bounds.flatMap { norm(pt.scoreValue, $0) } ?? 0.5) * (h - 16) - 8
                            return (x.isFinite && y.isFinite) ? CGPoint(x: x, y: y) : CGPoint(x: w / 2, y: h / 2)
                        }
                    },
                    onTap: { idx in if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) } }
                ) { ctx, size, coords in
                    let h = max(size.height, 1)
                    if let local = localEstimateMs, local.isFinite, let b = bounds, let t = norm(local, b) {
                        let y = h - t * (h - 16) - 8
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
                        legendDot(.orange, "Local dev p50 · \(fmt2(local))\(unitSuffix) (unverified)")
                    }
                }
                YukonChartKeyboardControls(count: pts.count, hoveredIndex: $hoveredIndex) { idx in
                    if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) }
                }
            }
        }
        .onChange(of: pts.count) { _, _ in hoveredIndex = nil }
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
                return "\(solverLabel(pt.solver)) · (\(fmtSig(pt.x)), \(fmtSig(pt.y)))\(pt.onFrontier ? " · Frontier" : "")"
            }
            return "\(front.count.formatted()) non-dominated of \(pts.count.formatted()) · \(xLabel) vs \(yLabel)"
        }()
        let a11yValue = "\(front.count.formatted()) non-dominated \(front.count == 1 ? "solution" : "solutions") across \(pts.count.formatted()) \(pts.count == 1 ? "point" : "points")"
        YukonChartCard(title: "Pareto frontier", subtitle: subtitle) {
            if pts.isEmpty {
                Text("No multi-objective numeric coordinates returned for this track.").font(.caption).foregroundStyle(.secondary)
            } else {
                let xb = axisBounds(pts.map(\.x)), yb = axisBounds(pts.map(\.y))
                let mapPt: (Double, Double, CGSize) -> CGPoint = { vx, vy, size in
                    let w = max(size.width, 1), h = max(size.height, 1)
                    let x = 12 + (w - 24) * (xb.flatMap { norm(vx, $0) } ?? 0.5), y = h - 12 - (h - 24) * (yb.flatMap { norm(vy, $0) } ?? 0.5)
                    return (x.isFinite && y.isFinite) ? CGPoint(x: x, y: y) : CGPoint(x: w / 2, y: h / 2)
                }
                YukonInteractiveCanvas(
                    hoveredIndex: $hoveredIndex, accessibilityLabel: "Pareto frontier scatter plot", accessibilityValue: a11yValue,
                    coordsForSize: { size in pts.map { mapPt($0.x, $0.y, size) } },
                    onTap: { idx in if pts.indices.contains(idx) { onSelectReceipt(pts[idx].id) } }
                ) { ctx, size, coords in
                    if front.count >= 2 {
                        var line = Path()
                        for (i, pt) in front.enumerated() {
                            let p = mapPt(pt.x, pt.y, size)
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
        .onChange(of: pts.count) { _, _ in hoveredIndex = nil }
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
            TMFlowLayout(spacing: 6) {
                CalmStatusLabel("Local Dev Estimate · Unverified", .attention, truncatable: false)
                CalmStatusLabel(thermalLabel, ProcessInfo.processInfo.thermalState == .nominal ? .ready : .attention, truncatable: false, sep: true)
                if ProcessInfo.processInfo.isLowPowerModeEnabled { CalmStatusLabel("Low Power Mode", .attention, truncatable: false, sep: true) }
            }
            let trialsText = trialCountText(sorted.count)
            if let med = median, let lo = sorted.first, let hi = sorted.last {
                TMFlowLayout(spacing: 12) {
                    Text(verbatim: "p50 \(fmt2(med))\(unitSuffix)").font(.headline.monospacedDigit())
                    Text(verbatim: "range \(fmt2(lo))–\(fmt2(hi))\(unitSuffix) (\(trialsText))")
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    if let off = officialBest, off.isFinite {
                        let rawGap = higherWins ? (med - off) : (off - med)
                        let gap = abs(rawGap) < 0.005 ? 0.0 : rawGap
                        Text(verbatim: "\(gap >= 0 ? "+" : "")\(fmt2(gap))\(unitSuffix) vs official")
                            .font(.caption.monospacedDigit()).foregroundStyle(gap >= 0 ? .green : .secondary)
                    }
                }
                Canvas { ctx, size in
                    let centered = sorted.count == 1 || hi == lo, half = max(hi / 2 - lo / 2, 1e-9), y = size.height / 2
                    let pos: (Double) -> CGFloat = { centered ? size.width / 2 : 8 + (size.width - 16) * CGFloat(min(max(($0 / 2 - lo / 2) / half, 0), 1)) }
                    ctx.fill(Path(roundedRect: CGRect(x: 8, y: y - 1.5, width: max(size.width - 16, 1), height: 3), cornerRadius: 1.5), with: .color(.primary.opacity(0.12)))
                    for sample in sorted {
                        let x = pos(sample)
                        ctx.fill(Path(ellipseIn: CGRect(x: x - 3.5, y: y - 3.5, width: 7, height: 7)), with: .color(.secondary.opacity(0.75)))
                    }
                    let mx = pos(med)
                    ctx.fill(Path(roundedRect: CGRect(x: mx - 2, y: 2, width: 4, height: size.height - 4), cornerRadius: 2), with: .color(.orange))
                }.frame(height: 18)
            } else {
                Text("Record local trials on any hypothesis card to compare your Mac estimate against official results.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Local trial distribution")
        .accessibilityValue(median.map { "Unverified local median \(fmt2($0))\(unitSuffix) across \(trialCountText(sorted.count))" } ?? "No local trials recorded")
    }
}

private struct YukonInteractiveCanvas: View {
    @Binding var hoveredIndex: Int?
    let accessibilityLabel, accessibilityValue: String
    let coordsForSize: (CGSize) -> [CGPoint]
    let onTap: (Int) -> Void
    let draw: (inout GraphicsContext, CGSize, [CGPoint]) -> Void

    private func nearest(to loc: CGPoint, in coords: [CGPoint]) -> Int? {
        coords.enumerated().min { hypot($0.element.x - loc.x, $0.element.y - loc.y) < hypot($1.element.x - loc.x, $1.element.y - loc.y) }?.offset
    }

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
            .accessibilityElement(children: .ignore).accessibilityLabel(accessibilityLabel).accessibilityValue(accessibilityValue)
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                if case .active(let loc) = phase { hoveredIndex = nearest(to: loc, in: coords) } else { hoveredIndex = nil }
            }
            .gesture(SpatialTapGesture().onEnded { v in if let idx = nearest(to: v.location, in: coords) { hoveredIndex = idx; onTap(idx) } })
        }
        .frame(height: 124)
    }
}

private struct YukonChartCard<Content: View>: View {
    let title, subtitle: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(alignment: .firstTextBaseline) {
                Text(verbatim: title).font(.subheadline.weight(.semibold))
            } trailing: {
                if !subtitle.isEmpty {
                    Text(verbatim: subtitle).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.tail).help(subtitle)
                }
            }
            content
        }
        .padding(12)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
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
            Button { step(-1) } label: { Image(systemName: "chevron.backward") }
                .controlSize(.small).accessibilityLabel("Previous plotted submission")
            Button { step(1) } label: { Image(systemName: "chevron.forward") }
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

private func fmt2(_ v: Double) -> String { (abs(v) < 0.005 ? 0.0 : v).formatted(.number.precision(.fractionLength(2))) }
private func fmtSig(_ v: Double) -> String { v.formatted(.number.precision(.significantDigits(1...3))) }
private func trialCountText(_ n: Int) -> String { n == 1 ? "1 trial" : "\(n.formatted()) trials" }
private func solverLabel(_ raw: String) -> String { let s = raw.trimmingCharacters(in: .whitespacesAndNewlines); return s.isEmpty ? "Unknown solver" : s }
private func axisBounds(_ values: [Double]) -> (mid: Double, halfSpan: Double)? {
    let finite = values.filter(\.isFinite)
    guard let lo = finite.min(), let hi = finite.max() else { return nil }
    let half = hi / 2 - lo / 2, mid = lo + half
    guard mid.isFinite, half.isFinite else { return nil }
    let pad = max(half * 0.28, abs(mid) * 0.02, 1e-6)
    return (mid, max(half == 0 ? pad : ((half + pad).isFinite ? half + pad : half), 1e-9))
}
private func norm(_ v: Double, _ b: (mid: Double, halfSpan: Double)) -> CGFloat? {
    let t = 0.5 + (v / 2 - b.mid / 2) / b.halfSpan; return t.isFinite ? CGFloat(min(max(t, 0), 1)) : nil
}
