import AppKit
import CloakChat
import CloakControl
import CloakSupervisor
import Metal
import SceneKit
import SwiftUI
import UniformTypeIdentifiers

/// Upgrade #4: Apple Silicon Metal Hardware Gauge & Science Runtime Readiness Strip.
struct BioHardwareGaugeStrip: View {
    let store: BioStore
    let openNotebook: @MainActor (String) -> Void
    let onExternalURL: (URL) -> Void
    @State private var copiedSetup = false
    @State private var showMoreBioModels = false

    private var hardware: MacHardwareProfile { .current }
    private var gpuName: String { MTLCreateSystemDefaultDevice()?.name ?? hardware.brandString }
    private var allScienceModels: [TestedModelRecord] {
        LocalModelCatalog.records(for: .science, memoryGiB: hardware.memoryGiB, chipTier: Self.chipTier(hardware.tier))
    }
    private var scienceModel: TestedModelRecord? {
        allScienceModels.first ?? LocalModelCatalog.recommended(for: .science, memoryGiB: hardware.memoryGiB, chipTier: Self.chipTier(hardware.tier))
    }

    var body: some View {
        let setupCmd = "uv tool install marimo==0.26.1 && uv pip install mlx bioemu"
        let readyCount = store.envChecks.filter(\.ready).count
        let model = scienceModel
        let modelName = model?.name ?? "BioEmu2-MLX"
        AppleSettingsGroup {
            AppleSettingsRow(
                "This Mac",
                subtitle: "\(hardware.memoryGiB.formatted()) GB unified memory · ~2 GB for BioEmu2-MLX"
            ) {
                Text(verbatim: gpuName)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            Divider().padding(.leading, 14)
            AppleSettingsRow(
                modelName,
                subtitle: "Local protein conformation model · keeps unpublished sequences on this Mac"
            ) {
                HStack(spacing: 10) {
                    if let url = model?.repositoryURL {
                        AppleBlueLink(title: "Hugging Face", external: true) { onExternalURL(url) }
                    }
                    Button("Open Notebook") {
                        Task { await store.openBioEmu2Notebook(onOpenNotebook: openNotebook) }
                    }
                    .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            Divider().padding(.leading, 14)
            let extraModels = Array(allScienceModels.dropFirst())
            if !extraModels.isEmpty {
                let extraNames = extraModels.map(\.name).joined(separator: ", ")
                Button {
                    showMoreBioModels.toggle()
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: showMoreBioModels ? "chevron.down" : "chevron.right")
                            .font(.caption.weight(.semibold)).foregroundStyle(.secondary).frame(width: 12)
                        Text("More Local Bio Models")
                            .font(.callout).foregroundStyle(.primary)
                        Spacer(minLength: 8)
                        Text(verbatim: "\(extraModels.count) models · \(extraNames)")
                            .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                    }
                    .padding(.horizontal, 14).padding(.vertical, 10)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                if showMoreBioModels {
                    ForEach(extraModels) { extra in
                        Divider().padding(.leading, 28)
                        AppleSettingsRow(extra.name, subtitle: "\(extra.usedFor) · \(extra.resourceSummary)") {
                            if let url = extra.repositoryURL {
                                AppleBlueLink(title: "Hugging Face", external: true) { onExternalURL(url) }
                            }
                        }
                    }
                }
                Divider().padding(.leading, 14)
            }
            AppleSettingsRow(
                "Science Notebook Templates",
                subtitle: "Interactive offline marimo dashboards for BioEmu2-MLX, BioDAOs & Bio × AI meta-analysis"
            ) {
                Menu("Open Template") {
                    Button("BioEmu2-MLX · Conformational Studio") { Task { await store.openScienceTemplate(templateID: "bioemu2-mlx", onOpenNotebook: openNotebook) } }
                    Button("Bio Protocol BioDAOs · Research Portfolio") { Task { await store.openScienceTemplate(templateID: "biodao-portfolio", onOpenNotebook: openNotebook) } }
                    Button("Bio × AI · Evidence & Meta-Analysis") { Task { await store.openScienceTemplate(templateID: "bio-ai-evidence", onOpenNotebook: openNotebook) } }
                    Button("Local Apple Silicon Bio Models") { Task { await store.openScienceTemplate(templateID: "local-bio-models", onOpenNotebook: openNotebook) } }
                }
                .controlSize(.small)
                .disabled(store.isBusy)
            }
            Divider().padding(.leading, 14)
            AppleSettingsRow(
                "Local Science Runtime",
                subtitle: store.envChecks.map { "\($0.name) (\($0.ready ? "Ready" : "Not installed"))" }.joined(separator: " · ")
            ) {
                HStack(spacing: 8) {
                    Text(verbatim: "\(readyCount)/\(store.envChecks.count) ready")
                        .font(.callout).foregroundStyle(.secondary).monospacedDigit()
                    Button(copiedSetup ? "Copied" : "Copy Setup") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(setupCmd, forType: .string)
                        copiedSetup = true
                    }
                    .buttonStyle(.cloakPush).controlSize(.small)
                    .help(setupCmd)
                }
            }
        }
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.explore.runtime",
                tier: .group,
                title: "Apple Silicon & BioEmu2-MLX Runtime",
                summary: "Local hardware profile and local Python/marimo/MLX tool detection.",
                fields: [
                    CloakAgentField("GPU", gpuName),
                    CloakAgentField("Unified Memory", "\(hardware.memoryGiB) GB"),
                    CloakAgentField("Recommended Model", "bios-labs/BioEmu2-MLX (MIT)"),
                    CloakAgentField("Detected Tools", store.localScienceEnvSummary),
                    CloakAgentField("Setup Command", setupCmd, monospaced: true),
                ],
                mcpTools: ["cloak_notebook_create"]
            ),
            settings: store.settings
        )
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
    let settings: AppSettings
    let isLocalOnly: Bool
    let openBioEmu2Notebook: (URL?, String?) -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.layoutDirection) private var layoutDirection
    @State private var preset: BioTrajectoryPreset = .ubiquitin
    @State private var loadedPDB: ParsedPDBBackbone?
    @State private var progress: Double = 0.25
    @State private var isPlaying = false
    @State private var isDropTargeted = false
    @State private var loadError: String?
    @State private var pdbLoadGeneration: UInt64 = 0

    private var canScrub: Bool { loadedPDB?.isTrajectory ?? true }
    private var totalFrames: Int { loadedPDB?.frameCount ?? preset.frameCount }

    private var frameIndex: Int {
        if let pdb = loadedPDB { return pdb.frameIndex(forProgress: progress) }
        let maxIdx = max(1, preset.frameCount - 1)
        return Int((progress * Double(maxIdx)).rounded())
    }

    private var rmsdSeries: [Double] {
        if let pdb = loadedPDB { return pdb.rmsdSeriesAngstrom }
        return (0..<24).map { i in
            let u = Double(i) / 23.0
            return preset == .ubiquitin
                ? 0.65 + 0.95 * sin(u * .pi * 1.8) * sin(u * .pi * 1.8) + 0.25 * u
                : 0.8 + 2.6 * sin(u * .pi) + 0.35 * cos(u * 9.0)
        }
    }

    private var activeSubtitle: String {
        guard let pdb = loadedPDB else { return "Preview trajectory: \(preset.benchmarkCaption)" }
        let frameLabel = pdb.isTrajectory
            ? "\(pdb.frameCount.formatted()) MODEL frames\(pdb.truncatedFrames ? "+" : "")"
            : "1 conformation"
        return "Loaded local PDB: \(pdb.fileName) · \(pdb.coords.count.formatted()) Cα · \(frameLabel)"
    }

    var body: some View {
        let playBtn = Button {
            if !reduceMotion && canScrub { isPlaying.toggle() }
        } label: {
            Image(systemName: isPlaying ? "pause.fill" : "play.fill").frame(width: 16, height: 16)
        }
        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
        .disabled(reduceMotion || !canScrub)
        .accessibilityLabel(isPlaying ? "Pause trajectory playback" : "Play trajectory preview")
        .help(reduceMotion ? "Reduce Motion is enabled; scrub slider manually." : (canScrub ? "Play conformational trajectory" : "Single-frame PDB (load multi-MODEL .pdb to scrub)"))
        let slider = Slider(value: $progress, in: 0...1).disabled(!canScrub).accessibilityLabel("Conformational trajectory position")
        let readoutText: String = {
            if let pdb = loadedPDB {
                return pdb.isTrajectory ? "Model \((frameIndex + 1).formatted())/\(pdb.frameCount.formatted()) · PDB" : "Static PDB (1 model)"
            }
            let elapsed = (progress * Double(totalFrames)).formatted(.number.precision(.fractionLength(1)))
            return "Frame \((frameIndex + 1).formatted())/\(totalFrames.formatted()) (\(elapsed) \(preset.unitSuffix))"
        }()
        let readout = Text(verbatim: readoutText).font(.caption.monospacedDigit()).foregroundStyle(.secondary)

        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(alignment: .top, spacing: 8, verticalSpacing: 6) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("3D Conformation Studio").font(.headline).accessibilityAddTraits(.isHeader)
                    Text(verbatim: activeSubtitle).font(.caption).foregroundStyle(.secondary).monospacedDigit()
                        .lineLimit(2).truncationMode(.middle).help(activeSubtitle)
                }.frame(minWidth: 0, alignment: .leading)
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    Picker("Preset", selection: $preset) {
                        ForEach(BioTrajectoryPreset.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                    }
                    .labelsHidden().controlSize(.small).frame(maxWidth: 200)
                    .onChange(of: preset) { _, _ in pdbLoadGeneration &+= 1; loadedPDB = nil; loadError = nil }
                    Button { pickLocalPDB() } label: { Label("Load Local .pdb…", systemImage: "cube") }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    if loadedPDB != nil {
                        Button("Reset Preset") { pdbLoadGeneration &+= 1; loadedPDB = nil; loadError = nil }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    }
                }
            }

            if let loadError {
                ScienceUI.wrappedNote(loadError, color: .orange)
            }

            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    viewport3D.frame(minWidth: 300, minHeight: 260, maxHeight: 300)
                    metricsColumn.frame(minWidth: 240, maxWidth: 280)
                }
                VStack(alignment: .leading, spacing: 10) {
                    viewport3D.frame(height: 250)
                    metricsColumn
                }
            }

            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { playBtn; slider.frame(minWidth: 120); readout.fixedSize() }
                VStack(alignment: .leading, spacing: 6) { HStack(spacing: 10) { playBtn; slider }; readout }
            }
        }
        .bioCard(pad: 14, radius: 10, fill: 0.035)
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.explore.studio",
                tier: .group,
                title: "3D Protein Conformation Studio",
                summary: "Local Metal SceneKit viewer for multi-MODEL PDB trajectories with C-alpha RMSD and radius of gyration.",
                fields: [
                    CloakAgentField("Render Engine", "Local Metal (0 B outbound)"),
                    CloakAgentField("Loaded File", loadedPDB?.fileName ?? "Built-in preview (\(preset.rawValue))"),
                    CloakAgentField("Frame Count", "\(totalFrames)"),
                    CloakAgentField("File Safety", "O_NOFOLLOW + O_NONBLOCK bounded async PDB parser"),
                ],
                mcpTools: ["cloak_notebook_create", "cloak_notebook_attach_file"]
            ),
            settings: settings
        )
        .task(id: isPlaying) {
            guard isPlaying, !reduceMotion, canScrub else { return }
            while !Task.isCancelled && isPlaying && canScrub {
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
                .overlay(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .strokeBorder(isDropTargeted ? Color.accentColor : Color.white.opacity(0.08), lineWidth: isDropTargeted ? 2 : 0.75)
                )
            HStack(spacing: 6) {
                let count = loadedPDB?.frame(atProgress: progress).coords.count ?? preset.residueCount
                Text(verbatim: isDropTargeted ? "Drop local .pdb to inspect in Metal…" : "\(count.formatted()) Cα · Drag to orbit · Drop .pdb")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(Color.white.opacity(0.86))
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(Color.black.opacity(0.52), in: Capsule())
            }
            .padding(8)
        }
        .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
            FileDropHelper.handleFileURLs(providers, firstOnly: true) { urls in
                if let url = urls.first, url.isFileURL { loadPDB(from: url) }
            }
        }
    }

    private var metricsColumn: some View {
        let series = rmsdSeries
        let idx = min(max(0, series.count - 1), max(0, Int((progress * Double(max(1, series.count - 1))).rounded())))
        let currentRMSD = series.indices.contains(idx) ? series[idx] : 0.0
        let activeFrame = loadedPDB?.frame(atProgress: progress)
        return VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(loadedPDB == nil ? "Reference Backbone RMSD" : "Measured Cα-RMSD (vs Model 1)")
                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(verbatim: String(format: "%.2f Å", currentRMSD)).font(.title3.weight(.semibold)).monospacedDigit()
                    if let frame = activeFrame {
                        Text(verbatim: String(format: "· R_g %.1f Å", frame.rgAngstrom))
                            .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                    } else {
                        Text("preview trace").font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
            if series.count > 1 {
                GeometryReader { geo in
                    rmsdChart
                        .contentShape(Rectangle())
                        .gesture(DragGesture(minimumDistance: 0).onChanged { g in
                            guard canScrub else { return }
                            let raw = min(1, max(0, g.location.x / max(1, geo.size.width)))
                            progress = layoutDirection == .rightToLeft ? 1 - raw : raw
                        })
                }
                .frame(height: 92)
                .accessibilityLabel("RMSD trajectory curve")
            } else if let frame = activeFrame {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Single Conformation Metrics").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                    Text(verbatim: "Cα count: \(frame.coords.count.formatted()) · Radius of gyration: \(frame.rgAngstrom.formatted(.number.precision(.fractionLength(2)))) Å")
                        .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                    Text("Load a multi-MODEL BioEmu2-MLX .pdb to plot real per-frame Cα-RMSD.")
                        .font(.caption2).foregroundStyle(.secondary)
                }
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Secondary Structure Key").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                TMFlowLayout(spacing: 10) {
                    legendDot("α-Helix", color: Color(red: 0.16, green: 0.62, blue: 0.58))
                    legendDot("β-Sheet", color: Color(red: 0.36, green: 0.48, blue: 0.78))
                    legendDot("Loop", color: Color.secondary)
                }
            }
            Divider()
            ScienceUI.wrappedNote("Benign conformational inspection only. Supply a local .a3m/.fasta alignment in marimo to keep unpublished sequences on this Mac.")
            if let pdb = loadedPDB, let path = pdb.sourcePath {
                Button {
                    openBioEmu2Notebook(URL(fileURLWithPath: path), activeSubtitle)
                } label: {
                    Text(verbatim: "Analyze \(pdb.fileName) in marimo").lineLimit(1).truncationMode(.middle)
                }
                .buttonStyle(.cloakProminent).controlSize(.small).help(pdb.fileName)
            } else {
                Button("Run Full Sampling in marimo") { openBioEmu2Notebook(nil, nil) }
                    .buttonStyle(.cloakProminent).controlSize(.small)
            }
        }
        .bioCard(pad: 10, radius: 9, fill: 0.025, stroke: 0.07)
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
        let isRTL = layoutDirection == .rightToLeft
        return Canvas { ctx, size in
            guard series.count > 1, size.width > 4, size.height > 4 else { return }
            let minV = (series.min() ?? 0) * 0.85
            let maxV = max(minV + 0.5, (series.max() ?? 3.5) * 1.05)
            var line = Path()
            var fill = Path()
            for (i, val) in series.enumerated() {
                let t = CGFloat(i) / CGFloat(series.count - 1)
                let x = size.width * (isRTL ? 1 - t : t)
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
            fill.addLine(to: CGPoint(x: isRTL ? 0 : size.width, y: size.height))
            fill.closeSubpath()
            ctx.fill(fill, with: .color(Color.accentColor.opacity(0.14)))
            ctx.stroke(line, with: .color(Color.accentColor), lineWidth: 1.75)
            let playX = size.width * CGFloat(isRTL ? 1 - prog : prog)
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
        loadPDB(from: url)
    }

    private func loadPDB(from url: URL) {
        pdbLoadGeneration &+= 1
        let gen = pdbLoadGeneration
        loadError = nil
        Task {
            let result = await Task.detached(priority: .userInitiated) {
                ParsedPDBBackbone.parse(url: url)
            }.value
            guard gen == pdbLoadGeneration else { return }
            switch result {
            case .success(let parsed):
                isPlaying = false
                progress = 0.0
                loadedPDB = parsed
                loadError = nil
            case .failure(let err):
                loadError = err.message(fileName: url.lastPathComponent)
            }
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
        if let pdb = loadedPDB {
            let frame = pdb.frame(atProgress: progress)
            let key = "pdb:\(pdb.fileName):\(frame.index):\(frame.coords.count)"
            guard key != coord.lastKey else { return }
            coord.lastKey = key
            coord.rebuild(coords: frame.coords, kinds: frame.kinds)
        } else {
            let bucket = Int((progress * 60).rounded())
            let key = "\(preset.rawValue):\(bucket)"
            guard key != coord.lastKey else { return }
            coord.lastKey = key
            let (pts, kinds) = ParsedPDBBackbone.synthetic(preset: preset, progress: progress)
            coord.rebuild(coords: pts, kinds: kinds)
        }
    }
}
