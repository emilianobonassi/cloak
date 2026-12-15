import CloakChat
import CloakDoor
import SwiftUI

/// Shrunk-down optical token conduit for Cloak Incognito (`shaders/incognito_conduit.wgsl`).
/// Shows connected local agents feeding through the 13-block Crown Firewall Plane, with physical
/// crimson deflection bursts on blocked secrets and click-to-inspect telemetry (zero raw secrets shown).
struct IncognitoTokenConduitView: View {
    let summary: ActivityDashboardSummary; let door: Door; let settings: AppSettings; let initiallyExpanded: Bool
    let onInspectReceipt: (SentCloudReceipt) -> Void; let onTestFirewall: () -> Void; var onOpenActivity: (() -> Void)? = nil
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var expanded: Bool; @State private var hoveredLane: Int?; @State private var hoveringCanvas = false
    @State private var pointer = SIMD2<Float>(0.52, 0.5); @State private var canvasSize = CGSize(width: 480, height: 112)
    @State private var pulseSeed: UInt32 = 0; @State private var inspectedEvent: ActivityTimelineEvent?

    init(summary: ActivityDashboardSummary, door: Door, settings: AppSettings, initiallyExpanded: Bool,
         onInspectReceipt: @escaping (SentCloudReceipt) -> Void, onTestFirewall: @escaping () -> Void, onOpenActivity: (() -> Void)? = nil) {
        self.summary = summary; self.door = door; self.settings = settings; self.initiallyExpanded = initiallyExpanded
        self.onInspectReceipt = onInspectReceipt; self.onTestFirewall = onTestFirewall; self.onOpenActivity = onOpenActivity
        _expanded = State(initialValue: initiallyExpanded)
    }

    private var lanes: [AppActivitySummary] { Array(summary.appSummaries.prefix(6)) }
    private var inFlightCount: Int { door.requests.count { $0.stage == .rewording || $0.stage == .sending } }
    private var latestBlocked: ActivityTimelineEvent? { summary.timeline.first { $0.category == .blocked } }

    private var shaderParams: CloakShaderParams {
        let total = max(1, summary.totalRequests), cloudRatio = Float(summary.cloudRequests) / Float(total)
        let posture: Float = settings.offlineSessionEnforced ? 3 : (settings.effectiveSecurityProfile == .localOnly ? 2 : (settings.effectiveSecurityProfile == .anonCloud ? 1 : 0))
        let blockLane = latestBlocked.flatMap { ev in lanes.firstIndex { $0.appName == ev.appName } } ?? 0
        return CloakShaderParams(
            pointer: pointer, hover: hoveringCanvas ? 1 : 0, posture: posture, mode: (settings.doorPaused || door.isPaused) ? 2 : 0,
            rate: min(1.0, Float(inFlightCount) * 0.45 + min(0.55, Float(summary.totalRequests) * 0.04)),
            progress: summary.totalRequests == 0 ? (posture > 1.5 ? 0 : 0.72) : cloudRatio,
            maskPulse: summary.totalEntitiesMasked > 0 ? 0.82 : 0, blockPulse: summary.blockedRequests > 0 ? 1.0 : 0,
            activeLane: hoveredLane.map(Float.init) ?? -1, blockLane: Float(blockLane), activeCount: Float(max(1, lanes.count)), pulseSeed: pulseSeed
        )
    }

    var body: some View {
        VStack(spacing: 0) {
            headerStrip
            if expanded {
                Divider().overlay(.white.opacity(0.08))
                HStack(spacing: 0) {
                    leftTelemetryColumn.frame(width: 176)
                    Divider().overlay(.white.opacity(0.08))
                    VStack(spacing: 0) { conduitCanvas; Divider().overlay(.white.opacity(0.08)); eventTicker }
                }
            }
        }
        .background(Color(red: 0.032, green: 0.035, blue: 0.048))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(.white.opacity(summary.blockedRequests > 0 ? 0.22 : 0.11), lineWidth: 0.85))
        .popover(item: $inspectedEvent) { eventDetailPopover($0) }
    }

    private var headerStrip: some View {
        let base = Color(red: 0.032, green: 0.035, blue: 0.048)
        return ZStack(alignment: .leading) {
            if !expanded {
                CloakMetalCanvas(program: .incognitoConduit, params: shaderParams, paused: reduceMotion).allowsHitTesting(false).opacity(0.75)
                LinearGradient(colors: [base.opacity(0.94), base.opacity(0.58), .clear], startPoint: .leading, endPoint: .trailing).allowsHitTesting(false)
            }
            HStack(spacing: 8) {
                RegentsMarkGlyph(width: 14).foregroundStyle(.white.opacity(0.92))
                Text("Incognito Conduit").font(.caption.weight(.semibold)).foregroundStyle(.white)
                Text("·").foregroundStyle(.white.opacity(0.32))
                Text(inFlightCount > 0 ? "\(inFlightCount) streaming" : "\(summary.localRequests) local · \(summary.cloudRequests) cloud")
                    .font(.caption2.monospacedDigit()).foregroundStyle(.white.opacity(0.72)).lineLimit(1)
                if summary.totalEntitiesMasked > 0 { Text("· \(summary.totalEntitiesMasked) masked").font(.caption2.weight(.medium).monospacedDigit()).foregroundStyle(.orange) }
                if let blk = latestBlocked {
                    Button { inspectedEvent = blk; pulseSeed &+= 1 } label: {
                        HStack(spacing: 4) { Circle().fill(Color.red).frame(width: 6, height: 6); Text("\(summary.blockedRequests) blocked · inspect").font(.caption2.weight(.semibold)).foregroundStyle(Color(red: 1.0, green: 0.48, blue: 0.44)) }
                    }.buttonStyle(.plain).tip("Inspect latest blocked secret or denied call (0 bytes left this Mac).")
                }
                Spacer(minLength: 4)
                if let onOpenActivity, !expanded { Button("Activity", action: onOpenActivity).buttonStyle(.plain).font(.caption2.weight(.medium)).foregroundStyle(.white.opacity(0.75)) }
                Button { withAnimation(reduceMotion ? nil : Motion.quick) { expanded.toggle() } } label: {
                    Image(systemName: expanded ? "chevron.up" : "chevron.down").font(.caption2.weight(.semibold)).foregroundStyle(.white.opacity(0.72)).frame(width: 22, height: 22).contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityLabel(expanded ? "Collapse conduit" : "Expand conduit")
            }.padding(.horizontal, 12).padding(.vertical, expanded ? 8 : 10)
        }.frame(minHeight: expanded ? 34 : 42)
    }

    private var leftTelemetryColumn: some View {
        let maxCount = max(1, lanes.map(\.totalRequests).max() ?? 1)
        return VStack(alignment: .leading, spacing: 6) {
            Text("AGENT LANES").font(.system(size: 9.5, weight: .semibold)).tracking(0.6).foregroundStyle(.white.opacity(0.42))
            if lanes.isEmpty { Text("Connect an agent to see live token flows.").font(.caption2).foregroundStyle(.white.opacity(0.55)).fixedSize(horizontal: false, vertical: true) }
            else {
                ForEach(Array(lanes.enumerated()), id: \.element.id) { idx, app in
                    let focused = hoveredLane == idx, frac = max(0.08, min(1.0, Double(app.totalRequests) / Double(maxCount)))
                    let barColor: Color = app.secretsBlocked > 0 ? .red : (app.entitiesMasked > 0 ? .orange : (app.cloudRequests > app.localRequests ? .purple : .green))
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 5) {
                            Circle().fill(app.isPaused ? Color.gray : barColor).frame(width: 5, height: 5)
                            Text(app.appName).font(.caption2.weight(focused ? .semibold : .medium)).foregroundStyle(.white.opacity(focused ? 0.96 : 0.78)).lineLimit(1)
                            Spacer(minLength: 2)
                            Text(app.secretsBlocked > 0 ? "\(app.secretsBlocked) blk" : "\(app.totalRequests)").font(.system(size: 9.5).monospacedDigit()).foregroundStyle(app.secretsBlocked > 0 ? Color(red: 1.0, green: 0.45, blue: 0.42) : .white.opacity(0.48))
                        }
                        GeometryReader { geo in ZStack(alignment: .leading) { RoundedRectangle(cornerRadius: 2).fill(.white.opacity(0.07)); RoundedRectangle(cornerRadius: 2).fill(barColor.opacity(focused ? 0.95 : 0.72)).frame(width: max(4, geo.size.width * frac)) } }.frame(height: 3.5)
                    }.padding(.horizontal, 5).padding(.vertical, 3).background(focused ? .white.opacity(0.09) : .clear, in: RoundedRectangle(cornerRadius: 5))
                        .onHover { hoveredLane = $0 ? idx : (hoveredLane == idx ? nil : hoveredLane) }
                }
            }
            Spacer(minLength: 0)
        }.padding(10)
    }

    private var conduitCanvas: some View {
        ZStack(alignment: .topTrailing) {
            CloakMetalCanvas(program: .incognitoConduit, params: shaderParams, paused: reduceMotion).frame(height: 112)
                .onGeometryChange(for: CGSize.self) { $0.size } action: { canvasSize = $0 }
                .onContinuousHover { phase in
                    if case .active(let loc) = phase { hoveringCanvas = true; pointer = SIMD2(Float(max(0, min(1, loc.x / max(1, canvasSize.width)))), Float(max(0, min(1, loc.y / max(1, canvasSize.height))))) }
                    else { hoveringCanvas = false }
                }
                .onTapGesture { pulseSeed &+= 1; if let blk = latestBlocked { inspectedEvent = blk } }
            HStack(spacing: 10) {
                Text("LOCAL").foregroundStyle(Color(red: 0.22, green: 0.88, blue: 0.72))
                Text("FIREWALL").foregroundStyle(summary.blockedRequests > 0 ? Color(red: 1.0, green: 0.42, blue: 0.38) : .white.opacity(0.75))
                Text("EGRESS").foregroundStyle(Color(red: 0.74, green: 0.56, blue: 1.0))
            }.font(.system(size: 9, weight: .semibold, design: .monospaced)).padding(.horizontal, 8).padding(.vertical, 5).allowsHitTesting(false)
        }
    }

    private var eventTicker: some View {
        let rows = Array(summary.timeline.prefix(4))
        return VStack(alignment: .leading, spacing: 0) {
            if rows.isEmpty {
                HStack(spacing: 6) {
                    Text("IDLE · 0 blocked · firewall active on 127.0.0.1").font(.system(size: 10.5, design: .monospaced)).foregroundStyle(.white.opacity(0.48))
                    Spacer(); Button("Test Firewall…", action: onTestFirewall).buttonStyle(.plain).font(.caption2.weight(.medium)).foregroundStyle(Color.accentColor)
                }.padding(.horizontal, 10).padding(.vertical, 7)
            } else {
                ForEach(rows) { ev in
                    let isBlk = ev.category == .blocked
                    let tint: Color = isBlk ? Color(red: 1.0, green: 0.42, blue: 0.38) : (ev.badgeTone == .attention ? .orange : (ev.badgeTone == .ready ? Color(red: 0.25, green: 0.88, blue: 0.70) : .white.opacity(0.62)))
                    Button { openEvent(ev) } label: {
                        HStack(spacing: 7) {
                            Text(ev.timestamp.formatted(date: .omitted, time: .standard)).foregroundStyle(.white.opacity(0.36)).frame(width: 56, alignment: .leading)
                            Text(ev.appName).foregroundStyle(.white.opacity(0.84)).lineLimit(1).frame(width: 82, alignment: .leading)
                            Text("[\(ev.badgeLabel.uppercased())]").foregroundStyle(tint).fontWeight(.semibold).lineLimit(1)
                            Text(ev.detail).foregroundStyle(.white.opacity(0.62)).lineLimit(1).truncationMode(.tail)
                            Spacer(minLength: 4)
                            Image(systemName: "chevron.right").font(.system(size: 8.5, weight: .semibold)).foregroundStyle(.white.opacity(0.30))
                        }.font(.system(size: 10.5, design: .monospaced)).padding(.horizontal, 10).padding(.vertical, 4.5)
                            .background(isBlk ? Color.red.opacity(0.11) : .clear).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }
        }
    }

    private func openEvent(_ ev: ActivityTimelineEvent) {
        pulseSeed &+= 1
        if ev.hasReceipt, let reqID = ev.requestID, let r = door.requests.first(where: { $0.id == reqID })?.sentReceipt { onInspectReceipt(r) }
        else { inspectedEvent = ev }
    }

    private func eventDetailPopover(_ ev: ActivityTimelineEvent) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                CalmStatusLabel(ev.badgeLabel, ev.category == .blocked ? .blocked : (ev.badgeTone == .attention ? .attention : .ready), truncatable: false)
                Text("· \(ev.appName)").font(.callout.weight(.semibold)); Spacer()
                Text(ev.timestamp.formatted(date: .omitted, time: .standard)).font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
            Text(ev.title).font(.callout.weight(.medium))
            Text(ev.detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if ev.category == .blocked { Text("0 bytes left this Mac. Raw secret values are never stored or displayed here.").font(.caption2).foregroundStyle(.secondary) }
            HStack { Button("Test Firewall…") { inspectedEvent = nil; onTestFirewall() }.controlSize(.small); Spacer(); Button("Done") { inspectedEvent = nil }.controlSize(.small).buttonStyle(.cloakProminent) }
        }.padding(14).frame(width: 340)
    }
}
