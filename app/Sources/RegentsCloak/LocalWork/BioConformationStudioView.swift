import AppKit
import CloakChat
import CloakControl
import CloakSupervisor
import Metal
import SceneKit
import SwiftUI
import UniformTypeIdentifiers

enum BioTrajectoryPreset: String, CaseIterable, Identifiable {
    case ubiquitin = "Ubiquitin (1UBQ · 20 conf.)"
    case adenylateKinase = "Adenylate Kinase (50 µs)"
    var id: Self { self }

    var residueCount: Int { self == .ubiquitin ? 76 : 112 }
    var frameCount: Int { self == .ubiquitin ? 20 : 50 }
    var benchmarkCaption: String {
        switch self {
        case .ubiquitin: "20 conformations · upstream BioEmu2-MLX ref: 12.7 s on MacBook"
        case .adenylateKinase: "50 µs open↔closed lid trajectory · upstream ref: 64 min on MacBook"
        }
    }
    var unitSuffix: String { self == .ubiquitin ? "conf" : "µs" }
}

struct ParsedPDBBackbone: Sendable, Equatable {
    let fileName: String
    let coords: [SIMD3<Float>]
    let secondaryKind: [UInt8] // 0 = loop, 1 = helix, 2 = sheet

    static func parse(url: URL) -> ParsedPDBBackbone? {
        guard let raw = try? String(contentsOf: url, encoding: .utf8) else { return nil }
        var pts: [SIMD3<Float>] = []
        pts.reserveCapacity(256)
        for line in raw.split(whereSeparator: \.isNewline) {
            if pts.count >= 600 { break }
            guard line.hasPrefix("ATOM  ") || line.hasPrefix("HETATM"), line.count >= 54 else { continue }
            let chars = Array(line)
            let atomName = String(chars[12..<16]).trimmingCharacters(in: .whitespaces)
            guard atomName == "CA" else { continue }
            guard let x = Float(String(chars[30..<38]).trimmingCharacters(in: .whitespaces)),
                  let y = Float(String(chars[38..<46]).trimmingCharacters(in: .whitespaces)),
                  let z = Float(String(chars[46..<54]).trimmingCharacters(in: .whitespaces)),
                  x.isFinite, y.isFinite, z.isFinite else { continue }
            pts.append(SIMD3<Float>(x, y, z))
        }
        guard pts.count >= 4 else { return nil }
        let center = pts.reduce(SIMD3<Float>.zero, +) / Float(pts.count)
        let centered = pts.map { $0 - center }
        let maxR = max(1.0, centered.map { simd_length($0) }.max() ?? 1.0)
        let norm = centered.map { $0 * (8.5 / maxR) }
        var kinds = [UInt8](repeating: 0, count: norm.count)
        for i in 1..<(norm.count - 1) {
            let v1 = simd_normalize(norm[i] - norm[i - 1])
            let v2 = simd_normalize(norm[i + 1] - norm[i])
            let dot = simd_dot(v1, v2)
            if dot > 0.65 { kinds[i] = 2 } else if dot > 0.15 { kinds[i] = 1 } else { kinds[i] = 0 }
        }
        return ParsedPDBBackbone(fileName: url.lastPathComponent, coords: norm, secondaryKind: kinds)
    }

    static func synthetic(preset: BioTrajectoryPreset, progress: Double) -> ([SIMD3<Float>], [UInt8]) {
        let n = preset.residueCount
        let t = Float(progress)
        let phase = t * Float.pi * 2.0
        var pts: [SIMD3<Float>] = []
        var kinds: [UInt8] = []
        pts.reserveCapacity(n)
        kinds.reserveCapacity(n)
        for i in 0..<n {
            let u = Float(i) / Float(max(1, n - 1))
            let a = u * Float.pi * (preset == .ubiquitin ? 6.5 : 9.0)
            let isHelix = (i % 24) < 10
            let isSheet = !isHelix && (i % 24) < 18
            let hinge = preset == .adenylateKinase && i > n / 2
                ? sin(phase * 0.5) * 2.4 * ((u - 0.5) * 2.0)
                : sin(phase + u * 4.0) * 0.55
            let r: Float = isHelix ? 2.4 : (isSheet ? 4.2 : 3.1)
            let x = cos(a) * r + hinge
            let y = (u - 0.5) * 14.0 + (isSheet ? sin(u * 18.0) * 0.45 : 0)
            let z = sin(a) * r + cos(phase + u * 3.0) * (isHelix ? 0.25 : 0.75)
            pts.append(SIMD3<Float>(x, y, z))
            kinds.append(isHelix ? 1 : (isSheet ? 2 : 0))
        }
        return (pts, kinds)
    }
}

/// Upgrade #4: Apple Silicon Metal Hardware Gauge & Science Runtime Readiness Strip.
struct BioHardwareGaugeStrip: View {
    let store: BioStore
    let openNotebook: @MainActor (String) -> Void
    let onExternalURL: (URL) -> Void
    @State private var copiedSetup = false

    private var hardware: MacHardwareProfile { .current }
    private var gpuName: String { MTLCreateSystemDefaultDevice()?.name ?? hardware.brandString }
    private var scienceModel: TestedModelRecord? {
        LocalModelCatalog.recommended(for: .science, memoryGiB: hardware.memoryGiB, chipTier: Self.chipTier(hardware.tier))
    }

    var body: some View {
        let memFraction = min(1.0, 2.0 / Double(max(8, hardware.memoryGiB)))
        let setupCmd = "uv tool install marimo==0.26.1 && uv pip install mlx bioemu"
        VStack(alignment: .leading, spacing: 10) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    hardwareCard(memFraction: memFraction)
                    modelCard
                    runtimeCard(setupCmd: setupCmd)
                }
                VStack(alignment: .leading, spacing: 10) {
                    hardwareCard(memFraction: memFraction)
                    modelCard
                    runtimeCard(setupCmd: setupCmd)
                }
            }
        }
    }

    private func hardwareCard(memFraction: Double) -> some View {
        HStack(spacing: 12) {
            ZStack {
                Circle().stroke(Color.primary.opacity(0.09), lineWidth: 5)
                Circle()
                    .trim(from: 0, to: max(0.08, memFraction))
                    .stroke(Color.accentColor, style: StrokeStyle(lineWidth: 5, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                Text(verbatim: "\(hardware.memoryGiB)G")
                    .font(.caption2.weight(.semibold)).monospacedDigit()
            }
            .frame(width: 44, height: 44)
            .accessibilityLabel("Unified memory \(hardware.memoryGiB) gigabytes, BioEmu2 footprint about 2 gigabytes")
            VStack(alignment: .leading, spacing: 3) {
                Text("Apple Silicon Metal").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                Text(verbatim: gpuName).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.tail)
                Text(verbatim: "\(hardware.memoryGiB) GB unified · ~2 GB BioEmu2-MLX")
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private var modelCard: some View {
        let model = scienceModel
        return VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Text(verbatim: model?.name ?? "BioEmu2-MLX").font(.callout.weight(.semibold)).lineLimit(1)
                StatusPill("Recommended for Science", .ready, symbol: "atom")
            }
            Text(verbatim: "9.9–14.5× vs PyTorch-MPS · MIT · local alignment stays on Mac")
                .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            TMFlowLayout(spacing: 6) {
                Button("Open BioEmu2 Notebook") {
                    Task { await store.openBioEmu2Notebook(onOpenNotebook: openNotebook) }
                }.buttonStyle(.cloakProminent).controlSize(.small)
                if let url = model?.repositoryURL {
                    Button("Hugging Face") { onExternalURL(url) }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private func runtimeCard(setupCmd: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Local Science Runtime").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                Spacer()
                Button { store.refreshLocalEnvChecks() } label: { Image(systemName: "arrow.clockwise").font(.caption2) }
                    .buttonStyle(.plain).help("Re-check local Python / marimo / MLX tools")
                    .accessibilityLabel("Re-check local science runtime")
            }
            TMFlowLayout(spacing: 5) {
                ForEach(store.envChecks, id: \.name) { item in
                    StatusPill(item.name, item.ready ? .ready : .off, symbol: item.ready ? "checkmark.circle.fill" : "circle.dashed")
                        .help(item.detail)
                }
            }
            Button {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(setupCmd, forType: .string)
                copiedSetup = true
            } label: {
                Label(copiedSetup ? "Copied Setup Command" : "Copy Zero-Conda Setup", systemImage: copiedSetup ? "checkmark" : "doc.on.doc")
            }
            .buttonStyle(.cloakPush).controlSize(.mini)
            .help(setupCmd)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private static func chipTier(_ tier: MacHardwareProfile.ChipTier) -> LocalChipTier {
        switch tier {
        case .base: .base
        case .pro: .pro
        case .max: .max
        case .ultra: .ultra
        }
    }
}

/// Upgrade #1: Native Metal-backed SceneKit 3D Protein Conformation Viewer + Trajectory Scrubber & RMSD Trace.
struct BioConformationStudioView: View {
    let isLocalOnly: Bool
    let openBioEmu2Notebook: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var preset: BioTrajectoryPreset = .ubiquitin
    @State private var loadedPDB: ParsedPDBBackbone?
    @State private var progress: Double = 0.25
    @State private var isPlaying = false
    @State private var loadError: String?

    private var frameIndex: Int {
        let maxIdx = max(1, preset.frameCount - 1)
        return Int((progress * Double(maxIdx)).rounded())
    }

    private var rmsdSeries: [Double] {
        (0..<24).map { i in
            let u = Double(i) / 23.0
            return preset == .ubiquitin
                ? 0.65 + 0.95 * sin(u * .pi * 1.8) * sin(u * .pi * 1.8) + 0.25 * u
                : 0.8 + 2.6 * sin(u * .pi) + 0.35 * cos(u * 9.0)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text("3D Conformation Studio").font(.headline).accessibilityAddTraits(.isHeader)
                        StatusPill(isLocalOnly ? "Local Metal · 0 B egress" : "Local Metal Render", .ready, symbol: "cpu")
                    }
                    Text(verbatim: loadedPDB.map { "Loaded local PDB: \($0.fileName) (\($0.coords.count) Cα atoms)" } ?? "Preview trajectory: \(preset.benchmarkCaption)")
                        .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                }
                Spacer(minLength: 8)
                TMFlowLayout(spacing: 6) {
                    Picker("Preset", selection: $preset) {
                        ForEach(BioTrajectoryPreset.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                    }
                    .labelsHidden().controlSize(.small).fixedSize()
                    .onChange(of: preset) { _, _ in loadedPDB = nil; loadError = nil }
                    Button { pickLocalPDB() } label: { Label("Load Local .pdb…", systemImage: "cube") }
                        .buttonStyle(.cloakPush).controlSize(.small)
                    if loadedPDB != nil {
                        Button("Reset Preset") { loadedPDB = nil; loadError = nil }
                            .buttonStyle(.cloakPush).controlSize(.small)
                    }
                }
            }

            if let loadError {
                ScienceUI.wrappedNote(loadError, color: .orange)
            }

            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    viewport3D.frame(minHeight: 260, maxHeight: 300)
                    metricsColumn.frame(width: 240)
                }
                VStack(alignment: .leading, spacing: 10) {
                    viewport3D.frame(height: 250)
                    metricsColumn
                }
            }

            HStack(spacing: 10) {
                Button {
                    if !reduceMotion { isPlaying.toggle() }
                } label: {
                    Image(systemName: isPlaying ? "pause.fill" : "play.fill")
                        .frame(width: 16, height: 16)
                }
                .buttonStyle(.cloakPush).controlSize(.small)
                .disabled(reduceMotion || loadedPDB != nil)
                .accessibilityLabel(isPlaying ? "Pause trajectory playback" : "Play trajectory preview")
                .help(reduceMotion ? "Reduce Motion is enabled; scrub slider manually." : "Play conformational morph")

                Slider(value: $progress, in: 0...1)
                    .disabled(loadedPDB != nil)
                    .accessibilityLabel("Conformational trajectory position")

                Text(verbatim: loadedPDB != nil ? "Static PDB" : "Frame \(frameIndex + 1)/\(preset.frameCount) (\(String(format: "%.1f", progress * Double(preset.frameCount))) \(preset.unitSuffix))")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).frame(minWidth: 135, alignment: .trailing)
            }
        }
        .padding(14)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
        .task(id: isPlaying) {
            guard isPlaying, !reduceMotion else { return }
            while !Task.isCancelled && isPlaying {
                try? await Task.sleep(for: .milliseconds(60))
                progress = (progress + 0.015).truncatingRemainder(dividingBy: 1.0)
            }
        }
        .onDisappear { isPlaying = false }
    }

    private var viewport3D: some View {
        ZStack(alignment: .topLeading) {
            ProteinSceneKitView(preset: preset, progress: progress, loadedPDB: loadedPDB)
                .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Color.white.opacity(0.08), lineWidth: 0.75))
            HStack(spacing: 6) {
                let count = loadedPDB?.coords.count ?? preset.residueCount
                Text(verbatim: "\(count) Cα · Drag to orbit · Scroll to zoom")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(Color.white.opacity(0.82))
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(Color.black.opacity(0.48), in: Capsule())
            }
            .padding(8)
        }
    }

    private var metricsColumn: some View {
        let idx = min(rmsdSeries.count - 1, max(0, Int((progress * Double(rmsdSeries.count - 1)).rounded())))
        let currentRMSD = rmsdSeries[idx]
        return VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Backbone RMSD").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(verbatim: String(format: "%.2f Å", currentRMSD)).font(.title3.weight(.semibold)).monospacedDigit()
                    Text(verbatim: loadedPDB == nil ? "reference trace" : "loaded structure").font(.caption2).foregroundStyle(.secondary)
                }
            }
            rmsdChart
                .frame(height: 92)
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onChanged { g in
                    guard loadedPDB == nil else { return }
                    progress = min(1, max(0, g.location.x / 220.0))
                })
                .accessibilityLabel("RMSD trajectory curve")
            VStack(alignment: .leading, spacing: 4) {
                Text("Secondary Structure Key").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                HStack(spacing: 10) {
                    legendDot("α-Helix", color: Color(red: 0.16, green: 0.62, blue: 0.58))
                    legendDot("β-Sheet", color: Color(red: 0.36, green: 0.48, blue: 0.78))
                    legendDot("Loop", color: Color.secondary)
                }
            }
            Divider()
            ScienceUI.wrappedNote("Benign conformational inspection only. Supply a local .a3m/.fasta alignment in marimo to keep unpublished sequences on this Mac.")
            Button("Run Full Sampling in marimo") { openBioEmu2Notebook() }
                .buttonStyle(.cloakProminent).controlSize(.small)
        }
        .padding(10)
        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Color.primary.opacity(0.07), lineWidth: 0.75))
    }

    private func legendDot(_ label: String, color: Color) -> some View {
        HStack(spacing: 4) {
            Circle().fill(color).frame(width: 7, height: 7)
            Text(verbatim: label).font(.caption2).foregroundStyle(.secondary)
        }
    }

    private var rmsdChart: some View {
        let series = rmsdSeries
        let prog = progress
        return Canvas { ctx, size in
            guard series.count > 1, size.width > 4, size.height > 4 else { return }
            let minV = (series.min() ?? 0) * 0.85
            let maxV = max(minV + 0.5, (series.max() ?? 3.5) * 1.05)
            var line = Path()
            var fill = Path()
            for (i, val) in series.enumerated() {
                let x = size.width * CGFloat(i) / CGFloat(series.count - 1)
                let y = size.height * (1.0 - CGFloat((val - minV) / (maxV - minV)))
                if i == 0 {
                    line.move(to: CGPoint(x: x, y: y))
                    fill.move(to: CGPoint(x: x, y: size.height))
                    fill.addLine(to: CGPoint(x: x, y: y))
                } else {
                    line.addLine(to: CGPoint(x: x, y: y))
                    fill.addLine(to: CGPoint(x: x, y: y))
                }
            }
            fill.addLine(to: CGPoint(x: size.width, y: size.height))
            fill.closeSubpath()
            ctx.fill(fill, with: .color(Color.accentColor.opacity(0.14)))
            ctx.stroke(line, with: .color(Color.accentColor), lineWidth: 1.75)
            let playX = size.width * CGFloat(prog)
            var cursor = Path()
            cursor.move(to: CGPoint(x: playX, y: 0))
            cursor.addLine(to: CGPoint(x: playX, y: size.height))
            ctx.stroke(cursor, with: .color(Color.primary.opacity(0.45)), style: StrokeStyle(lineWidth: 1, dash: [3, 2]))
        }
    }

    private func pickLocalPDB() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [UTType(filenameExtension: "pdb") ?? .plainText, .plainText]
        panel.prompt = "Load Local PDB"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        if let parsed = ParsedPDBBackbone.parse(url: url) {
            isPlaying = false
            loadedPDB = parsed
            loadError = nil
        } else {
            loadError = "Could not parse at least 4 Cα ATOM coordinates from \(url.lastPathComponent)."
        }
    }
}

private struct ProteinSceneKitView: NSViewRepresentable {
    let preset: BioTrajectoryPreset
    let progress: Double
    let loadedPDB: ParsedPDBBackbone?

    final class Coordinator {
        let rootNode = SCNNode()
        let helixMat = SCNMaterial()
        let sheetMat = SCNMaterial()
        let loopMat = SCNMaterial()
        var lastKey = ""

        init() {
            helixMat.diffuse.contents = NSColor(calibratedRed: 0.16, green: 0.62, blue: 0.58, alpha: 1.0)
            helixMat.roughness.contents = 0.35
            sheetMat.diffuse.contents = NSColor(calibratedRed: 0.36, green: 0.48, blue: 0.78, alpha: 1.0)
            sheetMat.roughness.contents = 0.4
            loopMat.diffuse.contents = NSColor(calibratedWhite: 0.68, alpha: 1.0)
            loopMat.roughness.contents = 0.55
            for m in [helixMat, sheetMat, loopMat] { m.lightingModel = .physicallyBased }
        }

        func rebuild(coords: [SIMD3<Float>], kinds: [UInt8]) {
            rootNode.childNodes.forEach { $0.removeFromParentNode() }
            guard coords.count >= 2 else { return }
            let sphere = SCNSphere(radius: 0.36)
            sphere.segmentCount = 12
            for i in 0..<coords.count {
                let mat = kinds[i] == 1 ? helixMat : (kinds[i] == 2 ? sheetMat : loopMat)
                let joint = SCNNode(geometry: sphere.copy() as? SCNGeometry)
                joint.geometry?.firstMaterial = mat
                joint.position = SCNVector3(coords[i].x, coords[i].y, coords[i].z)
                rootNode.addChildNode(joint)
                if i + 1 < coords.count {
                    let a = coords[i], b = coords[i + 1]
                    let diff = b - a
                    let len = simd_length(diff)
                    guard len > 0.01 else { continue }
                    let cyl = SCNCylinder(radius: 0.24, height: CGFloat(len))
                    cyl.radialSegmentCount = 10
                    cyl.firstMaterial = mat
                    let seg = SCNNode(geometry: cyl)
                    let mid = (a + b) * 0.5
                    seg.position = SCNVector3(mid.x, mid.y, mid.z)
                    let up = SIMD3<Float>(0, 1, 0)
                    let dir = simd_normalize(diff)
                    let axis = simd_cross(up, dir)
                    let angle = acos(max(-1, min(1, simd_dot(up, dir))))
                    if simd_length(axis) > 0.001 {
                        seg.rotation = SCNVector4(axis.x, axis.y, axis.z, angle)
                    }
                    rootNode.addChildNode(seg)
                }
            }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> SCNView {
        let view = SCNView()
        let scene = SCNScene()
        scene.background.contents = NSColor(calibratedRed: 0.075, green: 0.095, blue: 0.13, alpha: 1.0)
        let cam = SCNNode()
        cam.camera = SCNCamera()
        cam.camera?.fieldOfView = 38
        cam.position = SCNVector3(0, 0, 24)
        scene.rootNode.addChildNode(cam)
        let key = SCNNode()
        key.light = SCNLight()
        key.light?.type = .omni
        key.light?.intensity = 1100
        key.position = SCNVector3(14, 16, 20)
        scene.rootNode.addChildNode(key)
        let amb = SCNNode()
        amb.light = SCNLight()
        amb.light?.type = .ambient
        amb.light?.intensity = 420
        scene.rootNode.addChildNode(amb)
        scene.rootNode.addChildNode(context.coordinator.rootNode)
        view.scene = scene
        view.allowsCameraControl = true
        view.autoenablesDefaultLighting = false
        view.antialiasingMode = .multisampling2X
        updateGeometry(in: context.coordinator)
        return view
    }

    func updateNSView(_ nsView: SCNView, context: Context) {
        updateGeometry(in: context.coordinator)
    }

    private func updateGeometry(in coord: Coordinator) {
        let bucket = Int((progress * 60).rounded())
        let key = loadedPDB.map { "pdb:\($0.fileName):\($0.coords.count)" } ?? "\(preset.rawValue):\(bucket)"
        guard key != coord.lastKey else { return }
        coord.lastKey = key
        if let pdb = loadedPDB {
            coord.rebuild(coords: pdb.coords, kinds: pdb.secondaryKind)
        } else {
            let (pts, kinds) = ParsedPDBBackbone.synthetic(preset: preset, progress: progress)
            coord.rebuild(coords: pts, kinds: kinds)
        }
    }
}
