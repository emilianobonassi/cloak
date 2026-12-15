import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Benchmark Target Picker Model

private enum BenchmarkTargetChoice: Hashable, Identifiable {
    case discovered(DiscoveredLocalModel)
    case externalSelection(url: URL, serverName: String, modelID: String)
    case cloakGateway(modelName: String, label: String, engine: String, port: UInt16)
    case custom

    var id: String {
        switch self {
        case .discovered(let d): "disc::\(d.id)"
        case .externalSelection(let url, _, let modelID): "ext::\(url.absoluteString)::\(modelID)"
        case .cloakGateway(let name, _, _, let port): "gw::\(port)::\(name)"
        case .custom: "custom"
        }
    }

    var title: String {
        switch self {
        case .discovered(let d): "\(d.displayName) — \(d.server.rawValue) (\(d.baseURL.host() ?? "127.0.0.1"):\(d.baseURL.port ?? 80))"
        case .externalSelection(let url, let serverName, let modelID): "\(modelID) — \(serverName) (\(url.host() ?? "127.0.0.1"):\(url.port ?? 80))"
        case .cloakGateway(_, let label, let engine, let port): "\(label) — Cloak Incognito (\(engine), 127.0.0.1:\(port))"
        case .custom: "Custom loopback server…"
        }
    }
}

// MARK: - LocalBenchmarksView

struct LocalBenchmarksView: View {
    let settings: AppSettings
    let downloads: [ModelDownload]
    let door: Door
    var store: LocalBenchmarksStore = .shared

    @State private var discoveredModels: [DiscoveredLocalModel] = []
    @State private var isScanningServers = false
    @State private var selectedTarget: BenchmarkTargetChoice = .custom
    @State private var customEndpointText = "http://127.0.0.1:8000"
    @State private var customModelID = ""
    @State private var customEngine = "MLX"
    @State private var adapterName = ""
    @State private var quantizationOverride = ""
    @State private var loopbackAPIKey = ""
    @State private var selectedSuite: CloakBenchSuiteKind = .speedMem
    @State private var thinkingEnabled = false

    @State private var receipts: [StoredBenchmarkReceipt] = []
    @State private var activeProgress: BenchmarkProgress?
    @State private var runTask: Task<Void, Never>?
    @State private var runError: String?
    @State private var lastNotice: String?
    @State private var sheetReceipt: StoredBenchmarkReceipt?
    @State private var confirmExternalURL: URL?

    private var macHardware: MacHardwareProfile { MacHardwareProfile.current }
    private var benchHardware: CloakBenchHardware {
        CloakBenchHardware.current(
            brandString: macHardware.brandString,
            memoryBytes: macHardware.memoryBytes,
            graphicsLimitBytes: macHardware.graphicsLimitBytes
        )
    }

    private var availableTargets: [BenchmarkTargetChoice] {
        var items: [BenchmarkTargetChoice] = []
        if let ext = settings.externalLocalSelection {
            items.append(.externalSelection(url: ext.baseURL, serverName: ext.serverName, modelID: ext.modelID))
        }
        for model in discoveredModels {
            let candidate = BenchmarkTargetChoice.discovered(model)
            if !items.contains(where: { choiceMatchesEndpoint($0, url: model.baseURL, modelID: model.modelID) }) {
                items.append(candidate)
            }
        }
        let installedBuiltIns = downloads.filter { !$0.rewords && $0.state == .installed }
        for dl in installedBuiltIns {
            let engineLabel = switch dl.model.engine {
            case .vmlx: "MLX"
            case .llama: "llama.cpp"
            case .nano: "Nano"
            }
            items.append(.cloakGateway(modelName: dl.model.name, label: dl.model.label, engine: engineLabel, port: door.port))
        }
        items.append(.custom)
        return items
    }

    private func choiceMatchesEndpoint(_ choice: BenchmarkTargetChoice, url: URL, modelID: String) -> Bool {
        switch choice {
        case .discovered(let d): d.baseURL == url && d.modelID == modelID
        case .externalSelection(let u, _, let m): u == url && m == modelID
        case .cloakGateway, .custom: false
        }
    }

    private var resolvedEndpointURL: URL? {
        switch selectedTarget {
        case .discovered(let d): d.baseURL
        case .externalSelection(let url, _, _): url
        case .cloakGateway(_, _, _, let port): URL(string: "http://127.0.0.1:\(port)")
        case .custom: URL(string: customEndpointText.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    private var endpointIsLoopback: Bool {
        guard let url = resolvedEndpointURL else { return false }
        return LocalBenchmarksRunner.isStrictLoopbackURL(url)
    }

    private var canStartBenchmark: Bool {
        guard runTask == nil, endpointIsLoopback else { return false }
        switch selectedTarget {
        case .custom:
            return !customModelID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        default:
            return true
        }
    }

    private var thermalPill: (String, Tone) {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: ("Nominal", .ready)
        case .fair: ("Fair", .attention)
        case .serious: ("Serious", .attention)
        case .critical: ("Critical", .blocked)
        @unknown default: ("Unknown", .off)
        }
    }

    var body: some View {
        Form {
            hardwareSection
            runSection
            machineCardSection
            receiptsSection
        }
        .onAppear {
            reloadReceipts()
            scanLocalServers()
        }
        .onDisappear {
            runTask?.cancel()
            runTask = nil
        }
        .sheet(item: $sheetReceipt) { item in
            BenchmarkSubmissionPreviewSheet(
                receipt: item,
                securityProfile: settings.effectiveSecurityProfile,
                offlineSessionEnforced: settings.offlineSessionEnforced,
                store: store,
                onUpdated: { reloadReceipts() }
            )
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
    }

    // MARK: - Section 1: Hardware & Offline Guarantee

    private var hardwareSection: some View {
        Section("This Mac") {
            LabeledContent("Hardware") {
                HStack(spacing: 6) {
                    Text(verbatim: macHardware.summaryBadge)
                        .fontWeight(.medium)
                    CalmStatusLabel("0 bytes out during benchmark", .ready, symbol: "lock.shield.fill", truncatable: false, sep: true)
                }
            }
            LabeledContent("System") {
                HStack(spacing: 8) {
                    Text(verbatim: "macOS \(benchHardware.osVersion) · \(benchHardware.arch)")
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                    if let vram = benchHardware.gpuVramGiB {
                        Text(verbatim: "· \(vram) GB GPU working set")
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                }
            }
            LabeledContent("Thermal state") {
                HStack(spacing: 8) {
                    CalmStatusLabel(thermalPill.0, thermalPill.1, truncatable: false)
                    Spacer(minLength: 0)
                    Button("Public Leaderboard…") {
                        confirmExternalURL = CloakBenchConstants.benchmarksHubURL
                    }
                    .controlSize(.small)
                    Button("Trust Boundaries…") {
                        confirmExternalURL = CloakBenchConstants.trustBoundariesURL
                    }
                    .controlSize(.small)
                }
            }
        }
    }

    // MARK: - Section 2: Run Offline Benchmark

    private var runSection: some View {
        Section {
            HStack(spacing: 8) {
                Picker("Target model", selection: $selectedTarget) {
                    ForEach(availableTargets) { target in
                        Text(verbatim: target.title).tag(target)
                    }
                }
                .pickerStyle(.menu)
                .disabled(runTask != nil)

                Button {
                    scanLocalServers()
                } label: {
                    if isScanningServers {
                        ProgressView().controlSize(.small)
                    } else {
                        Label("Scan", systemImage: "arrow.clockwise")
                    }
                }
                .controlSize(.small)
                .disabled(isScanningServers || runTask != nil)
                .help("Scan localhost for MLX, Splash, mlx-serve, llama-server, Ollama, and LM Studio.")
            }

            if case .custom = selectedTarget {
                TextField("Loopback URL", text: $customEndpointText, prompt: Text("http://127.0.0.1:8000"))
                    .textFieldStyle(.roundedBorder)
                    .disabled(runTask != nil)
                if !customEndpointText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !endpointIsLoopback {
                    Label(
                        "Only loopback endpoints (127.0.0.1, localhost, [::1]) are permitted. Non-loopback URLs are blocked.",
                        systemImage: "exclamationmark.octagon.fill"
                    )
                    .font(.caption)
                    .foregroundStyle(.red)
                }
                TextField("Model ID", text: $customModelID, prompt: Text("mlx-community/Qwen4-35B-A3B-4bit"))
                    .textFieldStyle(.roundedBorder)
                    .disabled(runTask != nil)
                Picker("Runtime engine", selection: $customEngine) {
                    Text("MLX").tag("MLX")
                    Text("llama.cpp").tag("llama.cpp")
                    Text("Splash").tag("Splash")
                    Text("mlx-serve").tag("mlx-serve")
                    Text("Ollama").tag("Ollama")
                    Text("LM Studio").tag("LM Studio")
                    Text("Cloak Incognito").tag("Cloak Incognito")
                    Text("Local server").tag("Local server")
                }
                .pickerStyle(.menu)
                .disabled(runTask != nil)
            }

            if case .cloakGateway = selectedTarget {
                SecureField("Cloak Incognito API key (if required)", text: $loopbackAPIKey, prompt: Text("Optional local Bearer key (never saved to receipt)"))
                    .textFieldStyle(.roundedBorder)
                    .disabled(runTask != nil)
            } else if case .custom = selectedTarget {
                SecureField("Optional local Bearer key", text: $loopbackAPIKey, prompt: Text("Only if your local server requires Authorization"))
                    .textFieldStyle(.roundedBorder)
                    .disabled(runTask != nil)
            }

            Picker("Benchmark suite", selection: $selectedSuite) {
                ForEach(CloakBenchSuiteKind.allCases) { suite in
                    Text(suite.title).tag(suite)
                }
            }
            .pickerStyle(.menu)
            .disabled(runTask != nil)

            VStack(alignment: .leading, spacing: 3) {
                Text(selectedSuite.subtitle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Text("Pinned suite digest: \(selectedSuite.metadata.digestSHA256.prefix(16))…")
                    .font(.caption2.monospaced())
                    .foregroundStyle(.tertiary)
            }

            TextField("Adapter / LoRA label (optional)", text: $adapterName, prompt: Text("e.g. pi-lora-v1"))
                .textFieldStyle(.roundedBorder)
                .disabled(runTask != nil)

            TextField("Quantization override (optional)", text: $quantizationOverride, prompt: Text("Auto-inferred from model ID if blank (e.g. 4-bit, Q4_K_M, NVFP4)"))
                .textFieldStyle(.roundedBorder)
                .disabled(runTask != nil)

            Toggle(isOn: $thinkingEnabled) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Thinking / reasoning mode")
                    Text("Recorded in receipt metadata so thinking and non-thinking runs stay cleanly separated.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .toggleStyle(.switch)
            .disabled(runTask != nil)

            if let progress = activeProgress {
                VStack(alignment: .leading, spacing: 8) {
                    ProgressView(value: progress.fractionCompleted)
                    HStack(spacing: 10) {
                        Text(verbatim: progress.stage)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                        if let ttft = progress.liveTTFTMs {
                            CalmStatusLabel("TTFT \(ttft) ms", .working, truncatable: false)
                        }
                        if let tokS = progress.liveTokPerSec {
                            CalmStatusLabel(String(format: "%.1f tok/s", tokS), .ready, truncatable: false, sep: progress.liveTTFTMs != nil)
                        }
                        if let passed = progress.casesPassed {
                            CalmStatusLabel("\(passed)/12 passed", .working, truncatable: false, sep: progress.liveTTFTMs != nil || progress.liveTokPerSec != nil)
                        }
                    }
                }
                .padding(.vertical, 4)
            }

            HStack(spacing: 10) {
                if runTask != nil {
                    Button(role: .cancel) {
                        cancelBenchmark()
                    } label: {
                        Label("Cancel Run", systemImage: "stop.fill")
                    }
                    .buttonStyle(.bordered)
                } else {
                    Button {
                        startBenchmark()
                    } label: {
                        Label("Run Offline Benchmark", systemImage: "gauge.with.dots.needle.67percent")
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(!canStartBenchmark)
                }

                if let lastNotice {
                    Text(verbatim: lastNotice)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            }

            if let runError {
                Label { Text(verbatim: runError) } icon: { Image(systemName: "exclamationmark.triangle.fill") }
                    .font(.caption)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } header: {
            Text("Run Benchmark")
        } footer: {
            Text("Runs strictly against loopback (127.0.0.1 / localhost). Signed locally with your Mac’s owner-only Ed25519 key (0600) and saved on disk — zero bytes leave your Mac unless you inspect and submit.")
        }
    }

    // MARK: - Section 3: Your Machine Card Preview

    private var machineCardSection: some View {
        Section("Your Machine Card") {
            if receipts.isEmpty {
                RexEmptyStateCard(
                    symbol: "gauge.with.dots.needle.bottom.50percent",
                    title: "No local benchmark receipts yet",
                    message: "Run an offline Speed & Memory or 12-Case Tool-Calling benchmark above to build your signed Machine Card."
                )
            } else {
                let taskRuns = receipts.filter { $0.payload.suite.category != "generation_speed" }
                let speedRuns = receipts.filter { $0.payload.suite.category == "generation_speed" }

                VStack(alignment: .leading, spacing: 14) {
                    HStack(alignment: .top, spacing: 10) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("\(receipts.count) BENCHMARK\(receipts.count == 1 ? "" : "S"). ONE \(benchHardware.chip.uppercased()).")
                                .font(.caption.weight(.semibold))
                                .tracking(0.6)
                                .foregroundStyle(.secondary)
                            Text("\(benchHardware.chip) · \(benchHardware.ramGiB) GB Unified Memory")
                                .font(.title3.weight(.semibold))
                            Text("macOS \(benchHardware.osVersion) · \(benchHardware.formFactor ?? "Mac") · Local Ed25519 Signed")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        CalmStatusLabel("Cloak Signed", .ready, symbol: "checkmark.seal.fill", truncatable: false)
                    }

                    if !taskRuns.isEmpty {
                        Divider()
                        VStack(alignment: .leading, spacing: 8) {
                            Text("TASK BENCHMARKS")
                                .font(.caption2.weight(.semibold))
                                .tracking(0.5)
                                .foregroundStyle(.secondary)
                            ForEach(taskRuns.prefix(6)) { item in
                                machineCardRow(item)
                            }
                        }
                    }

                    if !speedRuns.isEmpty {
                        Divider()
                        VStack(alignment: .leading, spacing: 8) {
                            Text("GENERATION SPEED")
                                .font(.caption2.weight(.semibold))
                                .tracking(0.5)
                                .foregroundStyle(.secondary)
                            ForEach(speedRuns.prefix(6)) { item in
                                machineCardRow(item)
                            }
                        }
                    }
                }
                .padding(14)
                .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
            }
        }
    }

    private func machineCardRow(_ item: StoredBenchmarkReceipt) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(verbatim: item.payload.model.displayName)
                        .font(.callout.weight(.medium))
                    if let adapter = item.payload.model.adapterName {
                        CalmStatusLabel(adapter, .working, sep: true)
                    }
                }
                Text(verbatim: "\(item.payload.runtime.setupLabel) · \(item.payload.suite.usedFor) · \(String(format: "%.1f GB RAM", item.payload.metrics.peakRamGB))")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 2) {
                Text(verbatim: item.payload.metrics.headlineValue)
                    .font(.callout.weight(.semibold).monospacedDigit())
                if let ttft = item.payload.metrics.ttftMs {
                    Text(verbatim: "TTFT \(ttft) ms · \(item.payload.metrics.thermalState)")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    // MARK: - Section 4: Saved Receipts

    private var receiptsSection: some View {
        Section("Saved Receipts (\(receipts.count))") {
            if receipts.isEmpty {
                Text("Signed cloak-bench/1 JSON receipts are stored owner-only (0600) in your Cloak support folder.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(receipts) { item in
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(alignment: .top, spacing: 8) {
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(spacing: 6) {
                                    Text(verbatim: item.payload.model.displayName)
                                        .font(.headline)
                                    CalmStatusLabel(item.payload.suite.id, .off, sep: true)
                                    CalmStatusLabel(item.submission != nil ? "Published" : "Local Only", .ready, symbol: item.submission != nil ? "globe" : "checkmark.seal", sep: true)
                                }
                                Text(verbatim: "\(item.payload.runtime.setupLabel) · \(item.payload.recordedAt) · SHA \(item.envelope.payloadSHA256.prefix(12))…")
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            VStack(alignment: .trailing, spacing: 2) {
                                Text(verbatim: item.payload.metrics.headlineValue)
                                    .font(.headline.monospacedDigit())
                                Text(verbatim: metricsSubline(item.payload.metrics))
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                        }

                        HStack(spacing: 8) {
                            Button("Inspect & Submit…") {
                                sheetReceipt = item
                            }
                            .controlSize(.small)
                            .buttonStyle(.borderedProminent)

                            if let sub = item.submission, let url = URL(string: sub.permalink) {
                                Button("Open Machine Card") {
                                    confirmExternalURL = url
                                }
                                .controlSize(.small)
                            }

                            Button("Export JSON…") {
                                exportReceiptJSON(item)
                            }
                            .controlSize(.small)

                            Button("Copy SHA-256") {
                                copyToPasteboard(item.envelope.payloadSHA256)
                                lastNotice = "Copied receipt SHA-256."
                            }
                            .controlSize(.small)

                            Spacer()

                            Button(role: .destructive) {
                                deleteReceipt(item)
                            } label: {
                                Label("Delete", systemImage: "trash")
                            }
                            .controlSize(.small)
                            .labelStyle(.iconOnly)
                            .help("Delete local receipt")
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }
    }

    private func metricsSubline(_ m: CloakBenchMetrics) -> String {
        var parts: [String] = []
        if let tokS = m.decodeTokS, m.headlineUnit != "tok/s" {
            parts.append(String(format: "%.1f tok/s", tokS))
        }
        if let ttft = m.ttftMs { parts.append("TTFT \(ttft)ms") }
        parts.append(String(format: "%.2f GB RAM", m.peakRamGB))
        parts.append("\(m.durationMs)ms")
        return parts.joined(separator: " · ")
    }

    // MARK: - Actions

    private func reloadReceipts() {
        receipts = store.list()
    }

    private func scanLocalServers() {
        guard !isScanningServers else { return }
        isScanningServers = true
        Task {
            let found = await LocalServerDiscovery.discover(timeout: 1.2)
            let sorted = LocalModelRanking.sorted(found)
            discoveredModels = sorted
            isScanningServers = false
            if case .custom = selectedTarget, let first = availableTargets.first, first != .custom {
                selectedTarget = first
            }
        }
    }

    private func buildTarget() throws -> BenchmarkTarget {
        let cleanAdapter = adapterName.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanQuant = quantizationOverride.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanKey = loopbackAPIKey.trimmingCharacters(in: .whitespacesAndNewlines)

        switch selectedTarget {
        case .discovered(let model):
            return BenchmarkTarget(
                endpointURL: model.baseURL,
                modelID: model.modelID,
                displayName: model.displayName,
                runtimeEngine: model.server.rawValue,
                quantization: cleanQuant.isEmpty ? nil : cleanQuant,
                adapterName: cleanAdapter.isEmpty ? nil : cleanAdapter
            )
        case .externalSelection(let url, let serverName, let modelID):
            return BenchmarkTarget(
                endpointURL: url,
                modelID: modelID,
                runtimeEngine: serverName,
                quantization: cleanQuant.isEmpty ? nil : cleanQuant,
                adapterName: cleanAdapter.isEmpty ? nil : cleanAdapter
            )
        case .cloakGateway(let modelName, let label, let engine, let port):
            guard let url = URL(string: "http://127.0.0.1:\(port)") else {
                throw CloakBenchError.nonLoopbackEndpoint("http://127.0.0.1:\(port)")
            }
            return BenchmarkTarget(
                endpointURL: url,
                modelID: modelName,
                displayName: label,
                runtimeEngine: engine,
                quantization: cleanQuant.isEmpty ? nil : cleanQuant,
                adapterName: cleanAdapter.isEmpty ? nil : cleanAdapter,
                apiKey: cleanKey.isEmpty ? nil : cleanKey
            )
        case .custom:
            let raw = customEndpointText.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let url = URL(string: raw) else {
                throw CloakBenchError.nonLoopbackEndpoint(raw)
            }
            return BenchmarkTarget(
                endpointURL: url,
                modelID: customModelID.trimmingCharacters(in: .whitespacesAndNewlines),
                runtimeEngine: customEngine,
                quantization: cleanQuant.isEmpty ? nil : cleanQuant,
                adapterName: cleanAdapter.isEmpty ? nil : cleanAdapter,
                apiKey: cleanKey.isEmpty ? nil : cleanKey
            )
        }
    }

    private func startBenchmark() {
        runError = nil
        lastNotice = nil
        let target: BenchmarkTarget
        do {
            target = try buildTarget()
        } catch {
            runError = error.localizedDescription
            return
        }
        let suite = selectedSuite
        let thinking = thinkingEnabled
        let runner = LocalBenchmarksRunner(
            hardware: benchHardware,
            cloakVersion: CloakBenchConstants.currentCloakVersion(),
            cloakChannel: CloakBenchConstants.currentCloakChannel(),
            keyURL: store.signingKeyURL
        )
        activeProgress = BenchmarkProgress(stage: "Starting offline benchmark…", completedUnits: 0, totalUnits: suite == .toolCall ? 12 : 256)

        runTask = Task {
            do {
                let envelope = try await runner.run(
                    suite: suite,
                    target: target,
                    thinkingEnabled: thinking,
                    store: store,
                    onProgress: { progress in
                        Task { @MainActor in
                            activeProgress = progress
                        }
                    }
                )
                activeProgress = nil
                runTask = nil
                reloadReceipts()
                if let decoded = try? envelope.decodedPayload() {
                    lastNotice = "Signed receipt saved: \(decoded.metrics.headlineValue)."
                }
            } catch is CancellationError {
                activeProgress = nil
                runTask = nil
                lastNotice = "Benchmark cancelled."
            } catch CloakBenchError.cancelled {
                activeProgress = nil
                runTask = nil
                lastNotice = "Benchmark cancelled."
            } catch {
                activeProgress = nil
                runTask = nil
                runError = error.localizedDescription
            }
        }
    }

    private func cancelBenchmark() {
        runTask?.cancel()
        runTask = nil
        activeProgress = nil
        lastNotice = "Benchmark cancelled."
    }

    private func exportReceiptJSON(_ item: StoredBenchmarkReceipt) {
        guard let data = try? store.exportJSON(envelope: item.envelope) else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.canCreateDirectories = true
        panel.nameFieldStringValue = "cloak-bench-\(item.payload.suite.id)-\(item.envelope.payloadSHA256.prefix(12)).json"
        panel.begin { response in
            guard response == .OK, let dest = panel.url else { return }
            do {
                try data.write(to: dest, options: .atomic)
                lastNotice = "Exported receipt to \(dest.lastPathComponent)."
            } catch {
                runError = "Export failed: \(error.localizedDescription)"
            }
        }
    }

    private func deleteReceipt(_ item: StoredBenchmarkReceipt) {
        do {
            try store.delete(payloadSHA256: item.envelope.payloadSHA256)
            reloadReceipts()
            lastNotice = "Deleted local receipt."
        } catch {
            runError = error.localizedDescription
        }
    }

    private func copyToPasteboard(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(text, forType: .string)
    }
}

// MARK: - BenchmarkSubmissionPreviewSheet

struct BenchmarkSubmissionPreviewSheet: View {
    let receipt: StoredBenchmarkReceipt
    let securityProfile: SecurityProfile
    let offlineSessionEnforced: Bool
    let store: LocalBenchmarksStore
    let onUpdated: () -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var anonymous: Bool
    @State private var handle: String
    @State private var xHandle: String
    @State private var sourceURL: String
    @State private var isSubmitting = false
    @State private var submitError: String?
    @State private var submissionResult: CloakBenchSubmissionReceipt?
    @State private var copiedFeedback: String?
    @State private var confirmExternalURL: URL?

    init(
        receipt: StoredBenchmarkReceipt,
        securityProfile: SecurityProfile,
        offlineSessionEnforced: Bool = false,
        store: LocalBenchmarksStore = .shared,
        onUpdated: @escaping () -> Void
    ) {
        self.receipt = receipt
        self.securityProfile = securityProfile
        self.offlineSessionEnforced = offlineSessionEnforced
        self.store = store
        self.onUpdated = onUpdated
        _anonymous = State(initialValue: receipt.payload.attribution.anonymous)
        _handle = State(initialValue: receipt.payload.attribution.handle ?? "")
        _xHandle = State(initialValue: receipt.payload.attribution.xHandle ?? "")
        _sourceURL = State(initialValue: receipt.payload.attribution.sourceURL ?? "")
        _submissionResult = State(initialValue: receipt.submission)
    }

    private var currentAttribution: CloakBenchAttribution {
        CloakBenchAttribution(
            anonymous: anonymous,
            handle: handle,
            xHandle: xHandle,
            sourceURL: sourceURL
        )
    }

    private var attributionChanged: Bool {
        currentAttribution != receipt.payload.attribution
    }

    private var previewState: Result<(CloakBenchEnvelope, String, String), Error> {
        do {
            let envelope: CloakBenchEnvelope
            if attributionChanged {
                var updated = receipt.payload
                updated.attribution = currentAttribution
                envelope = try CloakBenchSigner.sign(payload: updated, keyURL: store.signingKeyURL)
            } else {
                envelope = receipt.envelope
                _ = try CloakBenchSigner.verify(envelope: envelope)
            }
            let payloadPretty = try CloakBenchSigner.prettyPrintedPayloadJSON(try envelope.decodedPayload())
            let envelopePretty = try CloakBenchSigner.prettyPrintedEnvelopeJSON(envelope)
            return .success((envelope, payloadPretty, envelopePretty))
        } catch {
            return .failure(error)
        }
    }

    private var isSubmissionBlocked: Bool {
        offlineSessionEnforced || securityProfile != .privateCloud
    }

    private var submissionBlockedCopy: (title: String, detail: String) {
        if offlineSessionEnforced {
            return (
                "Submission paused during Strict Offline Session",
                "All outbound network requests are blocked while Strict Offline Session is active. End Offline Session and switch Connections to All modes in Settings → General to publish a signed receipt."
            )
        }
        if securityProfile == .anonCloud {
            return (
                "Submission blocked under Anon only",
                "Benchmark submission uses direct HTTPS and is disabled while Connections is set to Anon only (Tor-only). Switch Connections to All modes in Settings → General to publish a signed receipt."
            )
        }
        return (
            "Submission blocked under Local only",
            "Outbound network requests are disabled while Connections is set to Local only. Switch Connections to All modes in Settings → General to publish a signed receipt."
        )
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Inspect & Submit Signed Receipt")
                        .font(.headline)
                    Text("Review the exact redacted JSON payload before anything leaves this Mac.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                CalmStatusLabel("POST /api/v1/cloak/benchmarks", .working, symbol: "arrow.up.doc", truncatable: false)
            }
            .padding(16)

            Divider()

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if isSubmissionBlocked {
                        let copy = submissionBlockedCopy
                        HStack(alignment: .top, spacing: 10) {
                            Image(systemName: "lock.laptopcomputer")
                                .foregroundStyle(.orange)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(verbatim: copy.title)
                                    .font(.callout.weight(.semibold))
                                Text(verbatim: copy.detail)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }

                    if let sub = submissionResult {
                        submissionSuccessCard(sub)
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        Text("Attribution")
                            .font(.subheadline.weight(.semibold))
                        Toggle("Submit anonymously (no handle or social link)", isOn: $anonymous)
                            .toggleStyle(.switch)
                        if !anonymous {
                            TextField("Handle (optional)", text: $handle, prompt: Text("e.g. alice"))
                                .textFieldStyle(.roundedBorder)
                            TextField("X handle (optional)", text: $xHandle, prompt: Text("@handle"))
                                .textFieldStyle(.roundedBorder)
                            TextField("Source post URL (optional, https:// only)", text: $sourceURL, prompt: Text("https://x.com/…"))
                                .textFieldStyle(.roundedBorder)
                            if attributionChanged {
                                Text("Changing attribution automatically re-signs the canonical JSON payload with your local Ed25519 key.")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Exact Redacted Payload (Zero Paths · Zero Serials · Zero Prompts)")
                                .font(.subheadline.weight(.semibold))
                            Spacer()
                            if case .success(let (_, _, envelopePretty)) = previewState {
                                Button("Copy JSON") {
                                    let pb = NSPasteboard.general
                                    pb.clearContents()
                                    pb.setString(envelopePretty, forType: .string)
                                    copiedFeedback = "Copied exact upload envelope JSON."
                                }
                                .controlSize(.small)
                            }
                        }

                        switch previewState {
                        case .success(let (_, payloadPretty, envelopePretty)):
                            VStack(alignment: .leading, spacing: 8) {
                                Text("Signed Payload Contents:")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(.secondary)
                                ScrollView([.vertical, .horizontal]) {
                                    Text(verbatim: payloadPretty)
                                        .font(.system(.caption, design: .monospaced))
                                        .textSelection(.enabled)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        .padding(10)
                                }
                                .frame(height: 190)
                                .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.09), lineWidth: 0.75))

                                DisclosureGroup("Wire Envelope (cloak-bench/1 + Ed25519 Signature)") {
                                    ScrollView([.vertical, .horizontal]) {
                                        Text(verbatim: envelopePretty)
                                            .font(.system(.caption2, design: .monospaced))
                                            .textSelection(.enabled)
                                            .frame(maxWidth: .infinity, alignment: .leading)
                                            .padding(8)
                                    }
                                    .frame(height: 130)
                                    .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                                }
                                .font(.caption.weight(.medium))
                            }
                        case .failure(let error):
                            Label { Text(verbatim: error.localizedDescription) } icon: { Image(systemName: "exclamationmark.octagon.fill") }
                                .font(.caption)
                                .foregroundStyle(.red)
                                .padding(10)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(Color.red.opacity(0.1), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) {
                            Image(systemName: "checkmark.seal")
                                .foregroundStyle(.secondary)
                            Text("Honest Trust Tier — Cloak Signed Receipt")
                                .font(.caption.weight(.semibold))
                        }
                        Text("A Cloak Signed receipt proves this exact JSON payload was generated by Cloak with a pinned suite digest and remained intact under your local Ed25519 key. It cannot prove your OS or hardware clock wasn’t modified; leaderboard medians automatically promote entries to Community Corroborated once 3+ distinct keys agree.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        Button("Read Trust Boundaries (/docs/trust-boundaries)…") {
                            confirmExternalURL = CloakBenchConstants.trustBoundariesURL
                        }
                        .controlSize(.small)
                        .buttonStyle(.link)
                    }
                    .padding(12)
                    .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

                    if let submitError {
                        Label { Text(verbatim: submitError) } icon: { Image(systemName: "exclamationmark.triangle.fill") }
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                    if let copiedFeedback {
                        Text(verbatim: copiedFeedback)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(16)
            }

            Divider()

            HStack {
                Button("Close") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                if isSubmitting {
                    ProgressView().controlSize(.small)
                }
                Button("Submit to regents.sh") {
                    submitEnvelope()
                }
                .buttonStyle(.borderedProminent)
                .disabled(isSubmissionBlocked || isSubmitting || !previewIsValid)
            }
            .padding(16)
        }
        .frame(width: 640, height: 640)
        .cloakExternalBrowserSheet($confirmExternalURL)
    }

    private var previewIsValid: Bool {
        if case .success = previewState { return true }
        return false
    }

    @ViewBuilder
    private func submissionSuccessCard(_ sub: CloakBenchSubmissionReceipt) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Label("Published to Regents Cloak Benchmarks", systemImage: "checkmark.circle.fill")
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(.green)
                Spacer()
                CalmStatusLabel(sub.evidenceTier == "cloak_signed" ? "Cloak Signed" : sub.evidenceTier, .ready, truncatable: false)
            }
            Text(verbatim: sub.permalink)
                .font(.caption.monospaced())
                .textSelection(.enabled)
                .foregroundStyle(.secondary)
            HStack(spacing: 8) {
                if let url = URL(string: sub.permalink) {
                    Button("Open Machine Card") {
                        confirmExternalURL = url
                    }
                    .controlSize(.small)
                    .buttonStyle(.borderedProminent)
                }
                Button("Copy Permalink") {
                    let pb = NSPasteboard.general
                    pb.clearContents()
                    pb.setString(sub.permalink, forType: .string)
                    copiedFeedback = "Copied permalink."
                }
                .controlSize(.small)
                Button("Copy X Share Link") {
                    let text = "\(receipt.payload.model.displayName): \(receipt.payload.metrics.headlineValue) on \(receipt.payload.hardware.summaryLabel) (Cloak Signed)"
                    var comps = URLComponents(string: "https://x.com/intent/tweet")
                    comps?.queryItems = [
                        URLQueryItem(name: "text", value: text),
                        URLQueryItem(name: "url", value: sub.permalink),
                    ]
                    if let shareURL = comps?.url?.absoluteString {
                        let pb = NSPasteboard.general
                        pb.clearContents()
                        pb.setString(shareURL, forType: .string)
                        copiedFeedback = "Copied X share link."
                    }
                }
                .controlSize(.small)
            }
        }
        .padding(12)
        .background(Color.green.opacity(0.1), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.green.opacity(0.25), lineWidth: 0.75))
    }

    private func submitEnvelope() {
        submitError = nil
        copiedFeedback = nil
        guard case .success(let (envelope, _, _)) = previewState else { return }
        isSubmitting = true
        Task {
            do {
                if attributionChanged {
                    _ = try store.replaceEnvelope(oldPayloadSHA256: receipt.envelope.payloadSHA256, with: envelope)
                }
                let result = try await LocalBenchmarksSubmitter.submit(
                    envelope: envelope,
                    securityProfile: offlineSessionEnforced ? .localOnly : securityProfile,
                    baseURL: CloakBenchConstants.defaultAPIBaseURL,
                    cloakVersion: CloakBenchConstants.currentCloakVersion()
                )
                try store.recordSubmission(result, forPayloadSHA256: envelope.payloadSHA256)
                submissionResult = result
                isSubmitting = false
                onUpdated()
            } catch {
                submitError = error.localizedDescription
                isSubmitting = false
            }
        }
    }
}
