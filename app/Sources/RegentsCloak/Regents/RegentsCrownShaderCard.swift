import AppKit
import CloakChat
import Metal
import MetalKit
import SwiftUI

/// Interactive Apple Silicon Metal shader Action Card for the Regents Gallery.
struct RegentsCrownShaderCard: View {
    let postureMode: Int32; let postureTitle: String; let postureTone: Tone; let isActive: Bool; let draftCount: Int
    let onPairAgent, onAskAgent, onSearchFixes: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var pointer = SIMD2<Float>(0.72, 0.48); @State private var cardSize = CGSize(width: 760, height: 172)
    @State private var hovered = false; @State private var intentMode: Int32 = 0; @State private var pulseSeed: UInt32 = 0

    var body: some View {
        let baseBg = Color(red: 0.045, green: 0.048, blue: 0.064)
        ZStack(alignment: .leading) {
            RegentsCrownMetalCanvas(pointer: pointer, hoverStrength: hovered ? 1 : 0, postureMode: postureMode, intentMode: intentMode, pulseSeed: pulseSeed, paused: !isActive || reduceMotion)
                .allowsHitTesting(false)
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

    private func heroBtn(_ title: String, _ symbol: String, _ prominent: Bool, _ intent: Int32, _ axID: String, _ action: @escaping () -> Void) -> some View {
        Button { intentMode = intent; pulseSeed &+= 1; action() } label: {
            Label(title, systemImage: symbol).font(.callout.weight(.medium)).foregroundStyle(prominent ? Color.black : Color.white.opacity(0.92))
                .padding(.horizontal, 12).padding(.vertical, 6)
                .background(prominent ? Color.white : Color.white.opacity(0.11), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(.white.opacity(prominent ? 0 : 0.18), lineWidth: 0.75))
        }.buttonStyle(.tactile(cornerRadius: 8, pressScale: 0.96, hoverOpacity: prominent ? 0 : 0.14))
            .onHover { if $0 { intentMode = intent } }.accessibilityIdentifier(axID)
    }
}

private struct RegentsCrownMetalCanvas: NSViewRepresentable {
    let pointer: SIMD2<Float>; let hoverStrength: Float; let postureMode, intentMode: Int32; let pulseSeed: UInt32; let paused: Bool
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeNSView(context: Context) -> MTKView {
        let v = MTKView(frame: .zero, device: MTLCreateSystemDefaultDevice())
        v.colorPixelFormat = .bgra8Unorm; v.clearColor = MTLClearColor(red: 0.045, green: 0.048, blue: 0.064, alpha: 1)
        v.preferredFramesPerSecond = 60; v.framebufferOnly = true; v.isPaused = paused; v.enableSetNeedsDisplay = paused; v.delegate = context.coordinator
        context.coordinator.configure(device: v.device); sync(context.coordinator, view: v)
        if paused { v.needsDisplay = true }
        return v
    }
    func updateNSView(_ v: MTKView, context: Context) {
        let wasPaused = v.isPaused; sync(context.coordinator, view: v); v.isPaused = paused; v.enableSetNeedsDisplay = paused
        if paused && (wasPaused != paused || context.coordinator.pendingRedraw) { context.coordinator.pendingRedraw = false; v.needsDisplay = true }
    }
    private func sync(_ c: Coordinator, view: MTKView) {
        c.tPtr = pointer; c.tHover = hoverStrength; c.tPosture = Float(postureMode); c.tIntent = Float(intentMode)
        if c.lastSeed != pulseSeed { c.lastSeed = pulseSeed; c.pulseAge = 0; c.pendingRedraw = true; if view.isPaused { view.needsDisplay = true } }
    }

    @MainActor final class Coordinator: NSObject, MTKViewDelegate {
        private struct Uniforms { var res, ptr: SIMD2<Float>; var t, hover, posture, intent, pulse: Float; var _p: SIMD3<Float> = .zero }
        private var queue: MTLCommandQueue?; private var pipe: MTLRenderPipelineState?
        private var t0 = CACurrentMediaTime(), tPrev = CACurrentMediaTime()
        private var sPtr = SIMD2<Float>(0.72, 0.48), sHover: Float = 0, sIntent: Float = 0
        var tPtr = SIMD2<Float>(0.72, 0.48), tHover: Float = 0, tPosture: Float = 0, tIntent: Float = 0, pulseAge: Float = 9
        var lastSeed: UInt32 = 0; var pendingRedraw = false
        func configure(device: MTLDevice?) {
            guard let device, pipe == nil else { return }
            queue = device.makeCommandQueue()
            guard let lib = try? device.makeLibrary(source: Self.msl, options: nil),
                  let vf = lib.makeFunction(name: "vMain"), let ff = lib.makeFunction(name: "fMain") else { return }
            let d = MTLRenderPipelineDescriptor(); d.vertexFunction = vf; d.fragmentFunction = ff; d.colorAttachments[0].pixelFormat = .bgra8Unorm
            pipe = try? device.makeRenderPipelineState(descriptor: d)
        }
        func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {}
        func draw(in view: MTKView) {
            guard let pipe, let queue, let drw = view.currentDrawable, let pass = view.currentRenderPassDescriptor else { return }
            let now = CACurrentMediaTime(), dt = Float(min(0.05, max(0.001, now - tPrev))); tPrev = now
            sPtr += (tPtr - sPtr) * min(1, dt * 8.5); sHover += (tHover - sHover) * min(1, dt * 8.5)
            sIntent += (tIntent - sIntent) * min(1, dt * 6); pulseAge = min(9, pulseAge + dt)
            var u = Uniforms(res: SIMD2(Float(max(1, view.drawableSize.width)), Float(max(1, view.drawableSize.height))), ptr: sPtr, t: view.isPaused ? 1.4 : Float(now - t0), hover: sHover, posture: tPosture, intent: sIntent, pulse: pulseAge)
            guard let cmd = queue.makeCommandBuffer(), let enc = cmd.makeRenderCommandEncoder(descriptor: pass) else { return }
            enc.setRenderPipelineState(pipe); enc.setFragmentBytes(&u, length: MemoryLayout<Uniforms>.stride, index: 0)
            enc.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3); enc.endEncoding(); cmd.present(drw); cmd.commit()
        }
        private static let msl = """
        #include <metal_stdlib>
        using namespace metal;
        struct U { float2 res, ptr; float t, hover, posture, intent, pulse; float3 _p; };
        struct V { float4 pos [[position]]; float2 uv; };
        vertex V vMain(uint id [[vertex_id]]) { float2 p = float2(id == 1 ? 3.0 : -1.0, id == 2 ? 3.0 : -1.0); return { float4(p, 0, 1), p * 0.5 + 0.5 }; }
        static float h21(float2 p) { p = fract(p * float2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
        static float rbox(float2 p, float2 b, float r) { float2 q = abs(p) - b + r; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r; }
        static float3 spec(float s, float post, float intent) {
            float3 c0 = float3(0.95, 0.22, 0.18), c1 = float3(0.98, 0.66, 0.14), c2 = float3(0.98, 0.96, 0.92), c3 = float3(0.55, 0.36, 0.98);
            if (post > 1.5 && post < 2.5) { c0 = float3(0.06, 0.68, 0.52); c1 = float3(0.14, 0.85, 0.72); c3 = float3(0.24, 0.58, 0.98); }
            else if (post > 0.5 && post < 1.5) { c0 = float3(0.46, 0.24, 0.92); c1 = float3(0.86, 0.56, 0.98); c3 = float3(0.24, 0.72, 0.96); }
            else if (post > 2.5) { c0 = float3(0.35, 0.38, 0.44); c1 = float3(0.62, 0.66, 0.74); c3 = float3(0.45, 0.48, 0.56); }
            if (intent > 0.5 && intent < 1.5) c0 = mix(c0, float3(0.16, 0.78, 0.96), 0.55);
            if (intent > 1.5) c3 = mix(c3, float3(0.98, 0.54, 0.14), 0.55);
            return s < 0.35 ? mix(c0, c1, s / 0.35) : (s < 0.68 ? mix(c1, c2, (s - 0.35) / 0.33) : mix(c2, c3, (s - 0.68) / 0.32));
        }
        fragment float4 fMain(V in [[stage_in]], constant U &u [[buffer(0)]]) {
            float2 uv = float2(in.uv.x, 1.0 - in.uv.y); float asp = u.res.x / max(1.0, u.res.y);
            float2 p = float2((uv.x - 0.5) * asp, uv.y - 0.5), mp = float2((u.ptr.x - 0.5) * asp, u.ptr.y - 0.5), dp = p - mp;
            float mDist = length(dp), bend = exp(-mDist * 2.2) * u.hover * 0.11;
            float spine = 0.28 * asp - 0.52 * exp(-(1.0 - uv.y) * 3.1) + sin(uv.y * 5.0 - u.t * 0.8) * 0.025 + bend * sign(dp.x);
            float dSpine = p.x - spine, bandW = mix(0.24, 0.52, pow(1.0 - uv.y, 1.15)), nx = clamp((dSpine + bandW * 0.42) / bandW, 0.0, 1.0);
            float env = smoothstep(-0.08, 0.06, dSpine + bandW * 0.42) * exp(-max(0.0, dSpine - bandW * 0.18) * 3.4);
            float3 glow = spec(nx, u.posture, u.intent), col = float3(0.043, 0.046, 0.062) + glow * env * 0.26 * smoothstep(0.08, 0.55, uv.x);
            for (int l = 0; l < 3; l++) {
                float sc = l == 0 ? 44.0 : (l == 1 ? 74.0 : 112.0), spd = l == 0 ? 0.55 : (l == 1 ? 0.92 : 1.35);
                float2 q = float2(dSpine * sc, (uv.y - u.t * spd * 0.22) * sc * 0.55), cell = floor(q), f = fract(q) - 0.5;
                float rnd = h21(cell + float2(l * 17.0, 3.1)), scat = smoothstep(0.55, 1.1, nx);
                if (rnd > mix(0.24, 0.86, scat) + l * 0.08 && env > 0.02) {
                    float sz = mix(0.38, 0.22, float(l) * 0.4) * (0.65 + 0.5 * fract(rnd * 13.7));
                    col += mix(glow, float3(1.0), scat * 0.65) * smoothstep(sz, sz - 0.14, max(abs(f.x), abs(f.y))) * env * (0.72 + 0.28 * sin(u.t * (3.0 + rnd * 5.0) + rnd * 40.0)) * (0.55 - float(l) * 0.11);
                }
            }
            float2 cOrg = float2(0.27 * asp, 0.0) + (mp - float2(0.27 * asp, 0.0)) * (0.04 * u.hover), cp = (p - cOrg) / 0.115;
            float cLit = 0.0, cRim = 0.0;
            for (int r = 0; r < 3; r++) for (int c = 0; c < 5; c++) {
                if (r == 0 && (c == 1 || c == 3)) continue;
                float2 bc = float2((float(c) - 2.0) * 1.28, (float(r) - 1.0) * 1.28);
                float d = rbox(cp - bc, float2(0.50, 0.50), 0.10), ph = sin(u.t * 1.8 - float(c) * 0.55 - float(r) * 0.7);
                float px = exp(-length((cOrg + bc * 0.115) - mp) * 4.0) * u.hover;
                cLit += smoothstep(0.05, -0.04, d) * (0.34 + 0.20 * ph + 0.45 * px);
                cRim += smoothstep(0.11, 0.0, abs(d)) * (0.42 + 0.26 * ph + 0.38 * px);
            }
            col += mix(spec(0.52 + 0.25 * sin(u.t * 0.6), u.posture, u.intent), float3(1.0), 0.42) * cLit * 0.48 + float3(1.0) * cRim * 0.38;
            col += spec(0.45, u.posture, u.intent) * exp(-mDist * 4.5) * u.hover * 0.22;
            if (u.pulse < 1.6) col += float3(1.0, 0.92, 0.80) * exp(-abs(mDist - u.pulse * 1.15) * 16.0) * (1.0 - u.pulse / 1.6) * 0.55;
            return float4(clamp(col + (h21(uv * u.res + u.t) - 0.5) / 255.0, 0.0, 1.0), 1.0);
        }
        """
    }
}
