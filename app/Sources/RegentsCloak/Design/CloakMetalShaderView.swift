import AppKit
import Metal
import MetalKit
import SwiftUI

/// Precompiled WGSL -> Rust `naga` -> `xcrun metal` shader entry points inside `CloakShaders.metallib`.
enum CloakShaderProgram: String, Sendable {
    case regentsPrism = "regents_prism", incognitoConduit = "incognito_conduit", llmThinking = "llm_thinking", crownLoader = "crown_loader"
    var vertexName: String { "\(rawValue)_vs" }
    var fragmentName: String { "\(rawValue)_fs" }
}

/// 64-byte aligned GPU uniform block matching `shaders/*.wgsl` (`@group(0) @binding(0)`).
struct CloakShaderParams: Equatable, Sendable {
    var pointer = SIMD2<Float>(0.72, 0.48)
    var hover: Float = 0, posture: Float = 0, mode: Float = 0, rate: Float = 0.4, progress: Float = 0.5
    var maskPulse: Float = 0, blockPulse: Float = 0, activeLane: Float = -1, blockLane: Float = 0, activeCount: Float = 3
    var pulseSeed: UInt32 = 0
}

@MainActor
private final class CloakMetalLibraryCache {
    static let shared = CloakMetalLibraryCache()
    private(set) var device: MTLDevice? = MTLCreateSystemDefaultDevice()
    private(set) lazy var queue: MTLCommandQueue? = device?.makeCommandQueue()
    private var library: MTLLibrary?
    private var pipelines: [CloakShaderProgram: MTLRenderPipelineState] = [:]

    func pipeline(for program: CloakShaderProgram) -> MTLRenderPipelineState? {
        if let cached = pipelines[program] { return cached }
        guard let device else { return nil }
        if library == nil, let url = Bundle.main.url(forResource: "CloakShaders", withExtension: "metallib")
            ?? Bundle.module.url(forResource: "CloakShaders", withExtension: "metallib") {
            library = try? device.makeLibrary(URL: url)
        }
        guard let lib = library, let vf = lib.makeFunction(name: program.vertexName), let ff = lib.makeFunction(name: program.fragmentName) else { return nil }
        let desc = MTLRenderPipelineDescriptor()
        desc.vertexFunction = vf; desc.fragmentFunction = ff; desc.colorAttachments[0].pixelFormat = .bgra8Unorm
        guard let state = try? device.makeRenderPipelineState(descriptor: desc) else { return nil }
        pipelines[program] = state
        return state
    }
}

/// Shared Apple Silicon `MTKView` host with spring-damped uniforms, Low Power Mode pacing,
/// Reduce Motion static rendering, and automatic 0% GPU pause when hidden.
struct CloakMetalCanvas: NSViewRepresentable {
    let program: CloakShaderProgram; let params: CloakShaderParams; let paused: Bool
    func makeCoordinator() -> Coordinator { Coordinator(program: program) }

    func makeNSView(context: Context) -> MTKView {
        let view = MTKView(frame: .zero, device: CloakMetalLibraryCache.shared.device)
        view.colorPixelFormat = .bgra8Unorm; view.clearColor = MTLClearColor(red: 0.04, green: 0.044, blue: 0.058, alpha: 1)
        view.preferredFramesPerSecond = ProcessInfo.processInfo.isLowPowerModeEnabled ? 30 : 60
        view.framebufferOnly = true; view.isPaused = paused; view.enableSetNeedsDisplay = paused; view.delegate = context.coordinator
        context.coordinator.sync(params, view: view)
        if paused { view.needsDisplay = true }
        return view
    }

    func updateNSView(_ view: MTKView, context: Context) {
        let wasPaused = view.isPaused
        context.coordinator.sync(params, view: view)
        view.preferredFramesPerSecond = ProcessInfo.processInfo.isLowPowerModeEnabled ? 30 : 60
        view.isPaused = paused; view.enableSetNeedsDisplay = paused
        if paused && (wasPaused != paused || context.coordinator.needsRedraw) { context.coordinator.needsRedraw = false; view.needsDisplay = true }
    }

    @MainActor final class Coordinator: NSObject, MTKViewDelegate {
        private struct Uniforms {
            var res, pointer: SIMD2<Float>
            var time, hover, posture, mode, rate, progress, maskPulse, blockPulse, clickAge, activeLane, blockLane, activeCount: Float
        }
        private let program: CloakShaderProgram; private let startTime = CACurrentMediaTime()
        private var lastTime = CACurrentMediaTime(), current = CloakShaderParams(), target = CloakShaderParams()
        private var clickAge: Float = 9, lastSeed: UInt32 = 0
        var needsRedraw = false
        init(program: CloakShaderProgram) { self.program = program }

        func sync(_ next: CloakShaderParams, view: MTKView) {
            if target != next { needsRedraw = true }
            target = next
            if lastSeed != next.pulseSeed { lastSeed = next.pulseSeed; clickAge = 0; needsRedraw = true; if view.isPaused { view.needsDisplay = true } }
        }
        func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) { if view.isPaused { view.needsDisplay = true } }

        func draw(in view: MTKView) {
            guard let pipe = CloakMetalLibraryCache.shared.pipeline(for: program), let queue = CloakMetalLibraryCache.shared.queue,
                  let drawable = view.currentDrawable, let pass = view.currentRenderPassDescriptor else { return }
            let now = CACurrentMediaTime(), dt = Float(min(0.05, max(0.001, now - lastTime))); lastTime = now
            let k = view.isPaused ? Float(1.0) : min(1.0, dt * 8.5)
            current.pointer += (target.pointer - current.pointer) * k; current.hover += (target.hover - current.hover) * k
            current.mode += (target.mode - current.mode) * min(1.0, dt * 6.5); current.rate += (target.rate - current.rate) * k
            current.progress += (target.progress - current.progress) * k; current.maskPulse += (target.maskPulse - current.maskPulse) * k
            current.blockPulse += (target.blockPulse - current.blockPulse) * k; clickAge = min(9, clickAge + dt)
            var u = Uniforms(res: SIMD2(Float(max(1, view.drawableSize.width)), Float(max(1, view.drawableSize.height))),
                             pointer: current.pointer, time: view.isPaused ? 1.4 : Float(now - startTime), hover: current.hover,
                             posture: target.posture, mode: current.mode, rate: current.rate, progress: current.progress,
                             maskPulse: current.maskPulse, blockPulse: current.blockPulse, clickAge: clickAge,
                             activeLane: target.activeLane, blockLane: target.blockLane, activeCount: target.activeCount)
            guard let cmd = queue.makeCommandBuffer(), let enc = cmd.makeRenderCommandEncoder(descriptor: pass) else { return }
            enc.setRenderPipelineState(pipe); enc.setFragmentBytes(&u, length: MemoryLayout<Uniforms>.stride, index: 0)
            enc.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3); enc.endEncoding(); cmd.present(drawable); cmd.commit()
        }
    }
}

/// Compact optical Crown ribbon encoding Local (emerald) vs. Cloud (gold-violet) thinking & token cadence.
struct CrownThinkingStrip: View {
    enum RouteMode: Float { case local = 0, cloud = 1, rewriting = 2 }
    let mode: RouteMode; let rate, progress: Float; let label: String; let started: Date
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        HStack(spacing: 8) {
            CloakMetalCanvas(program: .llmThinking, params: CloakShaderParams(mode: mode.rawValue, rate: rate, progress: progress), paused: reduceMotion)
                .frame(width: 58, height: 22).clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(.white.opacity(0.14), lineWidth: 0.5)).accessibilityHidden(true)
            Text(label).font(.callout).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
            Text(timerInterval: started...Date.distantFuture, countsDown: false).font(.callout).monospacedDigit().foregroundStyle(.tertiary).fixedSize()
        }.accessibilityElement(children: .combine)
    }
}

/// Deterministic 13-block Regents Crown stage loader driven by real bootstrap / proof progress (0...1).
struct CrownStageLoaderBadge: View {
    let progress: Float; var posture: Float = 1
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        CloakMetalCanvas(program: .crownLoader, params: CloakShaderParams(posture: posture, progress: progress), paused: reduceMotion)
            .frame(width: 34, height: 24).clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(.white.opacity(0.14), lineWidth: 0.5)).accessibilityHidden(true)
    }
}
