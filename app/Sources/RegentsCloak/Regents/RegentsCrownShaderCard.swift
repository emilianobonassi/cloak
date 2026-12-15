import CloakChat
import SwiftUI

/// Interactive Apple Silicon Metal shader Action Card for the Regents Gallery.
/// Powered by single-source `shaders/regents_prism.wgsl` compiled via Rust `naga` + `xcrun metal`.
struct RegentsCrownShaderCard: View {
    let postureMode: Int32; let postureTitle: String; let postureTone: Tone; let isActive: Bool; let draftCount: Int
    let onPairAgent, onAskAgent, onSearchFixes: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var pointer = SIMD2<Float>(0.72, 0.48); @State private var cardSize = CGSize(width: 760, height: 172)
    @State private var hovered = false; @State private var intentMode: Float = 0; @State private var pulseSeed: UInt32 = 0

    var body: some View {
        let baseBg = Color(red: 0.045, green: 0.048, blue: 0.064)
        ZStack(alignment: .leading) {
            CloakMetalCanvas(
                program: .regentsPrism,
                params: CloakShaderParams(pointer: pointer, hover: hovered ? 1 : 0, posture: Float(postureMode), mode: intentMode, pulseSeed: pulseSeed),
                paused: !isActive || reduceMotion
            ).allowsHitTesting(false)
            LinearGradient(colors: [baseBg.opacity(0.92), baseBg.opacity(0.68), .clear], startPoint: .leading, endPoint: .trailing).allowsHitTesting(false)
            VStack(alignment: .leading, spacing: 9) {
                HStack(spacing: 7) {
                    RegentsMarkGlyph(width: 17).foregroundStyle(.white)
                    Text("Regents Command").font(.caption.weight(.semibold)).foregroundStyle(.white.opacity(0.86))
                    Text("·").font(.caption).foregroundStyle(.white.opacity(0.35))
                    Circle().fill(postureTone.color).frame(width: 6, height: 6)
                    Text(postureTitle).font(.caption).foregroundStyle(.white.opacity(0.76))
                    if draftCount > 0 { Text("· \(draftCount) \(draftCount == 1 ? "draft" : "drafts")").font(.caption).foregroundStyle(.white.opacity(0.62)).monospacedDigit() }
                }
                Text("Explore public fleets, verifiable benchmarks, and local identities.")
                    .font(.title3.weight(.semibold)).foregroundStyle(.white).fixedSize(horizontal: false, vertical: true).frame(maxWidth: 420, alignment: .leading)
                Text("No account required. Move across the prism or launch an action below.")
                    .font(.callout).foregroundStyle(.white.opacity(0.68)).fixedSize(horizontal: false, vertical: true).frame(maxWidth: 400, alignment: .leading)
                TMFlowLayout(spacing: 8) {
                    heroBtn("Pair Agent", "person.crop.circle.badge.plus", true, 0, "cloak.agents.open", onPairAgent)
                    heroBtn("Ask Agent…", "sparkles", false, 1, "cloak.regents.action.ask", onAskAgent)
                    heroBtn("Search Fixes", "wrench.and.screwdriver", false, 2, "cloak.regents.action.quickFix", onSearchFixes)
                }.padding(.top, 2)
            }.padding(20)
        }
        .frame(maxWidth: .infinity, minHeight: 166).background(baseBg).clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(LinearGradient(colors: [.white.opacity(hovered ? 0.28 : 0.16), .white.opacity(0.06)], startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 1))
        .shadow(color: .black.opacity(hovered ? 0.24 : 0.14), radius: hovered ? 16 : 8, y: hovered ? 6 : 3)
        .animation(reduceMotion ? nil : .spring(response: 0.35, dampingFraction: 0.85), value: hovered)
        .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onGeometryChange(for: CGSize.self) { $0.size } action: { cardSize = $0 }
        .onContinuousHover { phase in
            if case .active(let loc) = phase { hovered = true; pointer = SIMD2(Float(max(0, min(1, loc.x / max(1, cardSize.width)))), Float(max(0, min(1, loc.y / max(1, cardSize.height))))) }
            else { hovered = false }
        }
        .onTapGesture { pulseSeed &+= 1 }
    }

    private func heroBtn(_ title: String, _ symbol: String, _ prominent: Bool, _ intent: Float, _ axID: String, _ action: @escaping () -> Void) -> some View {
        Button { intentMode = intent; pulseSeed &+= 1; action() } label: {
            Label(title, systemImage: symbol).font(.callout.weight(.medium)).foregroundStyle(prominent ? Color.black : Color.white.opacity(0.92))
                .padding(.horizontal, 12).padding(.vertical, 6)
                .background(prominent ? Color.white : Color.white.opacity(0.11), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(.white.opacity(prominent ? 0 : 0.18), lineWidth: 0.75))
        }.buttonStyle(.tactile(cornerRadius: 8, pressScale: 0.96, hoverOpacity: prominent ? 0 : 0.14))
            .onHover { if $0 { intentMode = intent } }.accessibilityIdentifier(axID)
    }
}
