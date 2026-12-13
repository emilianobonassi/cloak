import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import SwiftUI
import UniformTypeIdentifiers

private extension DiscoveredLocalModel {
    var endpointLabel: String {
        let address = "\(baseURL.host() ?? "localhost"):\(baseURL.port ?? 80)\(baseURL.path(percentEncoded: true))"
        return address.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    }
    var serverLabel: String { "\(server.rawValue) · \(endpointLabel) · \(modelID)" }
}

private extension ExecutionProfileDTO {
    var referenceLabel: String { "\(artifactId) · \(profileId)" }
}

/// Milestone 1A Local Model Studio: offline local GGUF import, bounded Hugging Face repo inspection & search,
/// side-by-side version pinning, honest resource ranges, and per-check loopback smoke tests.
struct LocalModelStudioSection: View {
    @Bindable var settings: AppSettings
    let discovered: [DiscoveredLocalModel]
    let freeDiskBytes: UInt64?

    @State private var studioFormat: StudioFormat = .gguf; @State private var repoInput = ""; @State private var searchQuery = ""
    @State private var inspection: HfRepoInspectionDTO?; @State private var mlxInspection: HfMlxInspectionDTO?; @State private var selectedCandidateID: String?
    @State private var searchResults: HfSearchResponseDTO?; @State private var pinnedStore: PinnedArtifactStoreDTO?; @State private var busyAction: String?
    @State private var errorText: String?; @State private var statusText: String?; @State private var downloadTaskID: String?
    @State private var startingDownload = false
    @State private var inspectSeq = 0
    @State private var searchSeq = 0
    @State private var downloadProgress: ModelDownloadTaskSnapshotDTO?
    @State private var diagnostic: Diagnostic?
    @State private var readinessReport: OfflineReadinessReportDTO?; @State private var isolationPosture: PlatformIsolationPostureDTO?
    @State private var firstTarget: DiscoveredLocalModel?
    @State private var secondTarget: DiscoveredLocalModel?
    @State private var comparison: (id: UUID, result: Result<ProfileComparisonReportDTO, Error>?)?
    @State private var comparePrompt = "Summarize the key difference between deterministic verification and probabilistic testing in 3 bullet points."
    @State private var showImportRecipe = false; @State private var recipeDraft = ""; @State private var showingDataRecipe = false
    @State private var showingPowerTools = false; @State private var paretoRanks: [QuantParetoRankDTO] = []; @State private var showLoraPlan = false
    @State private var pinnedLimit = 20; @State private var pinnedFilter = ""; @State private var showAllHits = false
    private enum StudioFormat: String, CaseIterable, Identifiable { case gguf = "GGUF", mlx = "Apple Silicon MLX"; var id: Self { self } }
    private var onlineAllowed: Bool { !settings.offlineSessionEnforced && settings.securityProfile != .anonCloud }
    private var hardwareRamBytes: UInt64 { UInt64(max(MacHardwareProfile.current.memoryGiB, 1)) * 1_073_741_824 }
    private var dataDirPath: String { Launch.layout.support.path }
    private var modelsDirPath: String { Launch.layout.support.appending(path: "models").path }

    var body: some View {
        Section {
            Toggle("Strict Offline Session", isOn: $settings.offlineSessionEnforced)
                .tip("Blocks Hugging Face lookups and downloads while keeping installed models, cached metadata, and local import usable.")

            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    Picker("Format", selection: $studioFormat) { ForEach(StudioFormat.allCases) { Text($0.rawValue).tag($0) } }
                        .pickerStyle(.segmented).labelsHidden().fixedSize()
                    Spacer(minLength: 4)
                    Button("Readiness") { runOfflineReadinessCheck() }.controlSize(.small).fixedSize()
                        .tip("Verify offline readiness across installed model, engine, Library folders, and datasets.")
                }
                Text("Reusing a pin can reset custom settings. Choose Copy Recipe on that pin. Paste it into a private file, check it and save it before continuing. Keep model files separately.")
                    .font(.caption).fixedSize(horizontal: false, vertical: true)
                TMFlowLayout(spacing: 6) {
                    Button { pickAndInspectLocal(isMLX: studioFormat == .mlx) } label: {
                        Label(studioFormat == .gguf ? "Import GGUF…" : "Import MLX…", systemImage: studioFormat == .gguf ? "doc.badge.plus" : "folder.badge.plus")
                    }.controlSize(.small).fixedSize().disabled(busyAction != nil)
                        .tip("Inspect and pin the selected file or folder in place. Keep the original files there.")
                    Button("Recipe…") { showImportRecipe.toggle() }.controlSize(.small).fixedSize()
                        .tip("Paste a saved recipe to import model details and one profile.")
                    Button { showingDataRecipe = true } label: { Label("Datasets…", systemImage: "cylinder.split.1x2") }.controlSize(.small).fixedSize()
                        .tip("Build Privacy-Shield-scrubbed ChatML, ShareGPT, DPO, or GRPO training JSONL from local chats, files, agent sessions, and playbooks.")
                    Button { showingPowerTools = true } label: { Label("Power Tools…", systemImage: "wand.and.stars") }.controlSize(.small).fixedSize()
                        .tip("Zero-copy Adopt local weights, Apple Silicon MLX LoRA Train, Draft Speed A/B, and routine plan previews (also drivable via MCP).")
                }
            }

            if showImportRecipe {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Paste the recipe JSON. Import replaces a matching pin’s details and any matching profile. It clears the pin’s install and verification status. Model files stay in place.")
                        .font(.caption).fixedSize(horizontal: false, vertical: true)
                    TextEditor(text: $recipeDraft).font(.system(size: 11, design: .monospaced)).frame(height: 64)
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.primary.opacity(0.15)))
                    HStack {
                        Button("Import Recipe") { importRecipeJSON() }.controlSize(.small).disabled(recipeDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        Button("Cancel") { showImportRecipe = false; recipeDraft = "" }.controlSize(.small)
                    }
                }.padding(8).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8))
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    TextField("", text: $repoInput, prompt: Text(studioFormat == .gguf ? "Inspect HF GGUF repo (e.g. Qwen/Qwen3-8B-GGUF)" : "Inspect HF MLX repo (e.g. mlx-community/Qwen3-8B-4bit)"))
                        .labelsHidden().textFieldStyle(.roundedBorder)
                        .disabled(!onlineAllowed || busyAction != nil)
                        .onSubmit { studioFormat == .gguf ? inspectHFRepo() : inspectHFMLXRepo() }
                    Button(busyAction == "inspect" ? "Inspecting…" : "Inspect") { studioFormat == .gguf ? inspectHFRepo() : inspectHFMLXRepo() }
                        .controlSize(.small).fixedSize()
                        .disabled(!onlineAllowed || busyAction != nil || repoInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                HStack(spacing: 6) {
                    TextField("", text: $searchQuery, prompt: Text(studioFormat == .gguf ? "Search supported GGUF repos on Hugging Face" : "Search Apple Silicon MLX repos on Hugging Face"))
                        .labelsHidden().textFieldStyle(.roundedBorder)
                        .disabled(!onlineAllowed || busyAction != nil)
                        .onSubmit { searchHF() }
                    Button(busyAction == "search" ? "Searching…" : "Search") { searchHF() }
                        .controlSize(.small).fixedSize()
                        .disabled(!onlineAllowed || busyAction != nil || searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                if settings.offlineSessionEnforced {
                    Label("Offline Session is on. Import a GGUF file or MLX folder. Turn off Offline Session for Hugging Face lookups.", systemImage: "airplane.circle")
                        .font(.caption).foregroundStyle(.secondary)
                } else if settings.securityProfile == .anonCloud {
                    Label("Hugging Face lookups are paused in Anon only. Switch to Local only or All modes, or import a GGUF file or MLX folder.", systemImage: "hand.raised")
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    Text("Direct HTTPS lookup to huggingface.co. Chat prompts are never sent.")
                        .font(.caption2).foregroundStyle(.secondary)
                }
            }

            if let errorText {
                Label { Text(verbatim: errorText) } icon: { Image(systemName: "exclamationmark.triangle.fill") }
                    .font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            if let statusText {
                Text(verbatim: statusText).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }

            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            let effSearch = BreakUIStore.shared.isActive ? BreakUIStore.shared.hfSearch : searchResults
            let effInspPair = BreakUIStore.shared.isActive ? BreakUIStore.shared.hfInspection : inspection.map { ($0, paretoRanks) }
            let effPinned = BreakUIStore.shared.isActive ? BreakUIStore.shared.pinnedStore : pinnedStore
            #else
            let effSearch = searchResults; let effInspPair = inspection.map { ($0, paretoRanks) }; let effPinned = pinnedStore
            #endif
            if let searchResults = effSearch, !searchResults.hits.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Hugging Face \(studioFormat.rawValue) Results (\(searchResults.hits.count.formatted()))").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    ForEach(searchResults.hits.prefix(showAllHits ? 25 : 6)) { hit in
                        HStack(spacing: 8) {
                            VStack(alignment: .leading, spacing: 1) {
                                HStack(spacing: 5) {
                                    Text(verbatim: hit.repoId).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).tip(hit.repoId)
                                    if hit.gated { StatusPill("Gated", .attention).fixedSize() }
                                }
                                Text("\(hit.downloads.formatted()) \(hit.downloads == 1 ? "download" : "downloads") · \(hit.likes.formatted()) \(hit.likes == 1 ? "like" : "likes")").font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                            }
                            Spacer(minLength: 6)
                            Button("Inspect") { repoInput = hit.repoId; studioFormat == .gguf ? inspectHFRepo() : inspectHFMLXRepo() }
                                .controlSize(.small).fixedSize().disabled(!onlineAllowed || busyAction != nil)
                        }
                    }
                    if !showAllHits && searchResults.hits.count > 6 {
                        Button("+\((searchResults.hits.count - 6).formatted()) more results") { showAllHits = true }.buttonStyle(.link).font(.caption2)
                    }
                }.padding(.vertical, 2)
            }

            if let (insp, ranks) = effInspPair { inspectionCard(insp, ranks: ranks) }
            if let mlx = mlxInspection { mlxInspectionCard(mlx) }
            if let ready = readinessReport { readinessCard(ready) }

            if let snap = downloadProgress, downloadTaskID != nil {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text("Installing model (\(snap.status))…").font(.caption.weight(.semibold))
                        Spacer()
                        Button("Cancel") { cancelActiveDownload() }.controlSize(.mini)
                    }
                    if let p = snap.progress, p.overallTotalBytes > 0 {
                        ProgressView(value: Double(p.overallBytesDownloaded), total: Double(p.overallTotalBytes))
                        Text(verbatim: "\(CloakByteFormat.string(p.overallBytesDownloaded)) of \(CloakByteFormat.string(p.overallTotalBytes)) · \(p.filePath)")
                            .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                    }
                }
            }

            if let store = effPinned, !store.artifacts.isEmpty {
                let q = pinnedFilter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let filtered = q.isEmpty ? store.artifacts : store.artifacts.filter { $0.displayName.lowercased().contains(q) }
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("Pinned Configurations (\(store.artifacts.count.formatted()))").font(.caption.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                        Spacer(minLength: 6)
                        Text("On this Mac").font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    }
                    if store.artifacts.count > 20 {
                        TextField("", text: $pinnedFilter, prompt: Text("Filter \(store.artifacts.count.formatted()) pinned configurations…"))
                            .labelsHidden().textFieldStyle(.roundedBorder).controlSize(.small)
                    }
                    ForEach(filtered.prefix(pinnedLimit)) { art in pinnedArtifactRow(art, store: store) }
                    PagedListFooter(total: filtered.count, visible: $pinnedLimit, step: 20)
                }.padding(.top, 4)
            }
            serverSection
            if let posture = isolationPosture {
                Text("Workspace isolation: \(posture.mechanism)").font(.caption2).foregroundStyle(.tertiary)
            }
        } header: {
            Text("Import & Pin Local Models (GGUF & MLX)")
        } footer: {
            Text("Connected Apps can use the active pin’s limits at setup. A paired phone can list details for pins marked “Files verified”. Taskmarket can suggest those that fit your Mac and task. Pinning sends no model files.")
        }
        .onAppear { loadPinnedStore(); isolationPosture = try? CloakFFI.platformIsolationPosture() }
        .onChange(of: studioFormat) {
            searchSeq += 1
            searchResults = nil
            showAllHits = false
        }
        .sheet(isPresented: $showingDataRecipe) {
            LocalDataRecipeSheet(settings: settings, initialConversations: [], onClose: { showingDataRecipe = false })
        }
        .sheet(isPresented: $showingPowerTools) {
            LocalPowerToolsSheet(settings: settings, discovered: discovered, freeDiskBytes: freeDiskBytes, onAdopted: { loadPinnedStore() }, onClose: { showingPowerTools = false })
        }
    }

    @ViewBuilder
    private func inspectionCard(_ insp: HfRepoInspectionDTO, ranks: [QuantParetoRankDTO]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .top, spacing: 6) {
                    Text(verbatim: insp.repoId).font(.callout.weight(.semibold)).lineLimit(2).truncationMode(.middle).tip(insp.repoId).frame(maxWidth: .infinity, alignment: .leading)
                    if let url = URL(string: insp.browserUrl) { Link("Open HF", destination: url).font(.caption).fixedSize() }
                }
                TMFlowLayout(spacing: 6) {
                    verdictPill(insp.compatibility).fixedSize()
                    if !insp.commitSha.isEmpty { Text(verbatim: "commit \(insp.commitSha.prefix(10))").font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize() }
                }
            }
            if let notice = insp.gatedNotice {
                Text(verbatim: notice).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let reason = insp.compatibility.reason {
                Text(verbatim: reason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if insp.candidates.count > 1 {
                let rankMap = Dictionary(uniqueKeysWithValues: ranks.map { ($0.candidateId, $0) })
                let bestRank = ranks.first(where: \.recommended)
                let currentID = selectedCandidateID ?? insp.selectedCandidateId ?? insp.candidates[0].id
                if let best = bestRank {
                    VStack(alignment: .leading, spacing: 4) {
                        TMFlowLayout(spacing: 6) {
                            StatusPill(best.badge, .ready).fixedSize()
                            if best.candidateId != currentID {
                                Button("Pick \(best.quantLabel)") { selectedCandidateID = best.candidateId; inspectHFRepo(preferredFile: best.candidateId) }
                                    .controlSize(.mini).buttonStyle(.bordered).fixedSize()
                            }
                        }
                        Text(verbatim: best.rationale).font(.caption2).foregroundStyle(.secondary).lineLimit(2).tip(best.rationale)
                    }
                }
                Picker("GGUF variant", selection: Binding(
                    get: { currentID },
                    set: { next in selectedCandidateID = next; inspectHFRepo(preferredFile: next) }
                )) {
                    ForEach(insp.candidates) { c in
                        let r = rankMap[c.id]
                        let tag = r.map { " [\($0.badge)]" } ?? ""
                        Text(verbatim: "\(c.quantLabel)\(tag) · \(c.filename)\(c.splitShardCount > 1 ? " (\(c.splitShardCount) shards)" : "")").tag(c.id)
                    }
                }.controlSize(.small)
            }
            if let art = insp.selectedArtifact {
                VStack(alignment: .leading, spacing: 2) {
                    if let bytes = art.resourceEstimate.downloadBytesKnown {
                        Text("Download size: \(CloakByteFormat.string(bytes))\(art.resourceEstimate.hasMissingFileSizes ? " (partial sizes)" : "")\(art.splitShardCount > 1 ? " · \(art.splitShardCount) split shards" : "")\(art.hasMmprojSibling ? " + vision mmproj" : "")")
                            .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    }
                    Text(art.resourceEstimate.fitSummary).font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    Text("Performance: \(art.resourceEstimate.performanceStatus)").font(.caption2).foregroundStyle(.tertiary)
                    if let stats = insp.inspectStats {
                        Text("Bounded inspection: \(stats.requestsUsed) Range request\(stats.requestsUsed == 1 ? "" : "s") · \(CloakByteFormat.string(stats.bytesFetched)) read")
                            .font(.caption2).foregroundStyle(.tertiary).monospacedDigit()
                    }
                    appleSiliconLoraPlanDisclosure(weightBytes: art.resourceEstimate.downloadBytesKnown ?? (4 * 1_073_741_824), contextLen: art.ggufMetadata?.contextLength ?? 4096)
                }
                HStack(spacing: 8) {
                    if let cand = insp.candidates.first(where: { $0.id == (selectedCandidateID ?? insp.selectedCandidateId) }), !cand.downloadSpecs.isEmpty, insp.compatibility.isInstallable, !insp.gated {
                        Button("Install & Pin GGUF") { startInstallAndPin(artifact: art, specs: cand.downloadSpecs) }
                            .controlSize(.small).buttonStyle(.borderedProminent)
                            .disabled(startingDownload || downloadTaskID != nil || !onlineAllowed)
                    } else if insp.compatibility.isInstallable {
                        Button("Pin Metadata Only") { pinArtifactOnly(art) }
                            .controlSize(.small)
                    }
                }
            }
        }
        .padding(8)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder
    private func pinnedArtifactRow(_ art: ModelArtifactDTO, store: PinnedArtifactStoreDTO) -> some View {
        let isActive = store.activeArtifactId == art.artifactId
        let sameName = store.artifacts.contains { $0.displayName == art.displayName && $0.artifactId != art.artifactId }
        let pinLabel = sameName ? "\(art.displayName)\n\(art.artifactId)" : art.displayName
        let history = store.evaluations.filter { $0.artifactId == art.artifactId }
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .top, spacing: 6) {
                Text(verbatim: pinLabel).font(.callout.weight(isActive ? .semibold : .medium)).lineLimit(sameName ? nil : 2)
                    .fixedSize(horizontal: false, vertical: true).tip(pinLabel).frame(maxWidth: .infinity, alignment: .leading)
                Button(role: .destructive) { removePin(art.artifactId) } label: { Label("Remove pin \(pinLabel)", systemImage: "trash").labelStyle(.iconOnly) }
                    .controlSize(.mini).buttonStyle(.borderless).fixedSize().help("Remove pinned configuration")
            }
            TMFlowLayout(spacing: 6) {
                verdictPill(art.compatibility).fixedSize()
                if isActive { StatusPill("Active for Connected Apps", .ready).fixedSize() }
                if !isActive {
                    Button("Set Active") { setActivePin(art.artifactId) }.controlSize(.mini).fixedSize()
                        .accessibilityLabel("Set Active, \(pinLabel)")
                }
                Button("Copy Recipe") { copyRecipeToClipboard(art) }.controlSize(.mini).fixedSize()
                    .accessibilityLabel("Copy Recipe for \(pinLabel)")
            }
            Text(art.badgeText).font(.caption2.weight(.medium)).foregroundStyle(art.filesVerified ? .green : .secondary)
            Text(art.resourceEstimate.fitSummary).font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            if !history.isEmpty {
                DisclosureGroup("Previous checks (\(history.count)) · Server unknown") {
                    ForEach(history.reversed()) { run in
                        Text(verbatim: "\(run.recordedAt) · \(run.suiteVersion) · Recorded profile \(run.profileId)")
                            .font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                        checkDetails(run)
                    }
                }
            }
        }
        .padding(8)
        .background(Color.primary.opacity(isActive ? 0.06 : 0.03), in: RoundedRectangle(cornerRadius: 8))
    }

    private func verdictPill(_ verdict: CompatibilityVerdictDTO) -> StatusPill {
        let tone: Tone = switch verdict.status { case "supported": .ready; case "experimental", "metadataIncomplete": .attention; default: .off }
        return StatusPill(verdict.label, tone)
    }
    private func runStudioTask<T: Sendable>(
        busyKey: String? = nil, provisioning: Bool = false, clearMessages: Bool = true,
        work: @escaping @Sendable () throws -> T, onSuccess: @escaping @MainActor (T) -> Void
    ) {
        if let busyKey { busyAction = busyKey }; if clearMessages { errorText = nil; statusText = nil }
        if provisioning { Launch.networkMonitor.beginProvisioning() }
        Task.detached(priority: .userInitiated) {
            defer { if provisioning { Task { @MainActor in Launch.networkMonitor.endProvisioning() } } }
            do { let value = try work(); await MainActor.run { if busyKey != nil { busyAction = nil }; onSuccess(value) } }
            catch { await MainActor.run { if busyKey != nil { busyAction = nil }; errorText = error.localizedDescription } }
        }
    }
    private func loadPinnedStore() { let dir = dataDirPath; Task.detached(priority: .utility) { let s = try? CloakFFI.listPinnedArtifacts(dataDir: dir); await MainActor.run { pinnedStore = s } } }

    private func pickAndInspectLocal(isMLX: Bool) {
        let panel = NSOpenPanel()
        panel.title = isMLX ? "Inspect and Pin an MLX Folder" : "Inspect and Pin a GGUF File"
        panel.canChooseFiles = !isMLX; panel.canChooseDirectories = isMLX; panel.allowsMultipleSelection = false
        if !isMLX, let ggufType = UTType(filenameExtension: "gguf") { panel.allowedContentTypes = [ggufType] }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let ram = hardwareRamBytes, free = freeDiskBytes, dir = dataDirPath
        runStudioTask(busyKey: "local") {
            let art = isMLX ? try CloakFFI.inspectLocalMLX(dir: url.path, hostRamBytes: ram, hostFreeDiskBytes: free)
                            : try CloakFFI.inspectLocalGGUF(at: url.path, hostRamBytes: ram, hostFreeDiskBytes: free)
            return (art, try CloakFFI.pinArtifact(art, dataDir: dir))
        } onSuccess: { art, store in pinnedStore = store; statusText = "Inspected and pinned \(art.displayName). Keep the original files in place." }
    }

    private func inspectHFRepo(preferredFile: String? = nil) {
        let ref = repoInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !ref.isEmpty, onlineAllowed, busyAction == nil else { return }
        inspectSeq += 1
        let seq = inspectSeq
        let profile = settings.securityProfile.rawValue, offline = settings.offlineSessionEnforced, ram = hardwareRamBytes, free = freeDiskBytes
        runStudioTask(busyKey: "inspect", provisioning: true) {
            let res = try CloakFFI.inspectHFRepo(repoRef: ref, preferredFile: preferredFile, securityProfile: profile, offlineSessionEnforced: offline, hostRamBytes: ram, hostFreeDiskBytes: free)
            let ranked = (try? CloakFFI.rankGGUFPareto(candidates: res.candidates, hostRamBytes: ram, hostFreeDiskBytes: free)) ?? []
            return (res, ranked)
        } onSuccess: { res, ranked in
            guard seq == inspectSeq else { return }
            inspection = res; paretoRanks = ranked; selectedCandidateID = res.selectedCandidateId
        }
    }

    private func searchHF() {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty, onlineAllowed, busyAction == nil else { return }
        searchSeq += 1
        let seq = searchSeq
        let profile = settings.securityProfile.rawValue, offline = settings.offlineSessionEnforced, isMLX = studioFormat == .mlx
        runStudioTask(busyKey: "search", provisioning: true, clearMessages: false) {
            isMLX ? try CloakFFI.searchHFMLX(query: q, limit: 8, securityProfile: profile, offlineSessionEnforced: offline)
                  : try CloakFFI.searchHFGGUF(query: q, limit: 8, securityProfile: profile, offlineSessionEnforced: offline)
        } onSuccess: { if seq == searchSeq { searchResults = $0 } }
    }

    @ViewBuilder
    private func mlxInspectionCard(_ insp: HfMlxInspectionDTO) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .top, spacing: 6) {
                    Text(verbatim: insp.repoId).font(.callout.weight(.semibold)).lineLimit(2).truncationMode(.middle).tip(insp.repoId).frame(maxWidth: .infinity, alignment: .leading)
                    if let url = URL(string: insp.browserUrl) { Link("Open HF", destination: url).font(.caption).fixedSize() }
                }
                TMFlowLayout(spacing: 6) {
                    verdictPill(insp.compatibility).fixedSize()
                    StatusPill("MLX Snapshot", .off).fixedSize()
                    if !insp.commitSha.isEmpty { Text(verbatim: "commit \(insp.commitSha.prefix(10))").font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize() }
                }
            }
            if let notice = insp.gatedNotice { Text(verbatim: notice).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
            if let reason = insp.compatibility.reason { Text(verbatim: reason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            if let art = insp.artifact {
                if let bytes = art.resourceEstimate.downloadBytesKnown {
                    Text("Download size: \(CloakByteFormat.string(bytes)) · \(art.splitShardCount.formatted()) \(art.splitShardCount == 1 ? "shard" : "shards")").font(.caption).foregroundStyle(.secondary).monospacedDigit()
                }
                Text(art.resourceEstimate.fitSummary).font(.caption).foregroundStyle(.secondary).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                appleSiliconLoraPlanDisclosure(weightBytes: art.resourceEstimate.downloadBytesKnown ?? (4 * 1_073_741_824), contextLen: art.mlxMetadata?.maxPositionEmbeddings ?? 4096)
                HStack(spacing: 8) {
                    if !insp.downloadSpecs.isEmpty && insp.compatibility.isInstallable && !insp.gated {
                        Button("Install & Pin MLX") { startInstallAndPin(artifact: art, specs: insp.downloadSpecs) }
                            .controlSize(.small).buttonStyle(.borderedProminent).disabled(startingDownload || downloadTaskID != nil || !onlineAllowed)
                    } else if insp.compatibility.isInstallable {
                        Button("Pin Metadata Only") { pinArtifactOnly(art) }.controlSize(.small)
                    }
                }
            }
        }.padding(8).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder
    private func readinessCard(_ r: OfflineReadinessReportDTO) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .top, spacing: 6) {
                Text(r.summary).font(.caption.weight(.semibold)).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                StatusPill(r.readyOffline ? "Ready Offline" : "Action Needed", r.readyOffline ? .ready : .attention).fixedSize()
            }
            ForEach(r.items) { item in
                Label { Text(verbatim: "\(item.label): \(item.detail)") } icon: { Image(systemName: item.ready ? "checkmark.circle.fill" : "exclamationmark.circle") }
                    .font(.caption2).foregroundStyle(item.ready ? Color.green : Color.orange).fixedSize(horizontal: false, vertical: true)
            }
        }.padding(8).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8))
    }

    private func inspectHFMLXRepo() {
        let ref = repoInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !ref.isEmpty, onlineAllowed, busyAction == nil else { return }
        inspectSeq += 1
        let seq = inspectSeq
        inspection = nil; let profile = settings.securityProfile.rawValue, offline = settings.offlineSessionEnforced, ram = hardwareRamBytes, free = freeDiskBytes
        runStudioTask(busyKey: "inspect", provisioning: true) {
            try CloakFFI.inspectHFMLXRepo(repoRef: ref, securityProfile: profile, offlineSessionEnforced: offline, hostRamBytes: ram, hostFreeDiskBytes: free)
        } onSuccess: { if seq == inspectSeq { mlxInspection = $0 } }
    }

    private struct Diagnostic {
        let id = UUID()
        let target: String
        let reference: ExecutionProfileDTO?
        var result: Result<EvaluationRunDTO, Error>?
    }

    private func runDiagnostic(_ target: DiscoveredLocalModel, reference: ExecutionProfileDTO? = nil) {
        let request = Diagnostic(target: target.serverLabel, reference: reference)
        diagnostic = request
        let hardware = MacHardwareProfile.current.summaryBadge, dir = dataDirPath
        runStudioTask(busyKey: "diagnostic", clearMessages: false) {
            Result {
                if let reference {
                    return try CloakFFI.runExtendedEval(
                        baseURL: target.baseURL.absoluteString, modelID: target.modelID, artifactID: "",
                        profile: reference, hardwareSummary: hardware, dataDir: dir, persist: false
                    ).run
                }
                return try CloakFFI.smokeCheckLoopback(
                    baseURL: target.baseURL.absoluteString, modelID: target.modelID, artifactID: "",
                    hardwareSummary: hardware, dataDir: dir, persist: false
                ).run
            }
        } onSuccess: { result in
            if diagnostic?.id == request.id { diagnostic?.result = result }
        }
    }

    private func checkDetails(_ run: EvaluationRunDTO) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(run.checks) { check in
                if check.id == "sampled_perf" && check.outcome == "passed" {
                    Text(verbatim: "\(check.title) · \(check.detail)")
                } else if check.outcome == "passed" {
                    Text(verbatim: "\(check.title) · Passed · \(check.durationMs) ms")
                } else {
                    Text(verbatim: "\(check.title) · \(check.outcome.capitalized) — \(check.detail)")
                }
            }
            if let rate = run.tokPerSec {
                Text("Recorded estimate · \(rate.formatted(.number.precision(.fractionLength(1)))) tok/s")
            }
        }.font(.caption).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func serverChecks(_ first: DiscoveredLocalModel?) -> some View {
        let profiles = pinnedStore?.profiles ?? []
        if let first {
            Text("Checks send sample prompts to the first model. Results are temporary and don’t verify pinned files.").font(.caption)
            TMFlowLayout(spacing: 6) {
                Button("Quick Smoke Check") { runDiagnostic(first) }
                if !profiles.isEmpty {
                    Menu("Extended Bench") {
                        ForEach(profiles, id: \.referenceLabel) { profile in
                            Button("Run with reference \(profile.referenceLabel)") { runDiagnostic(first, reference: profile) }
                        }
                    }
                }
            }.disabled(busyAction != nil)
            Text(profiles.isEmpty ? "Extended Bench needs a saved profile for reference." :
                    "Extended Bench uses the chosen profile for reference only. Cloak doesn’t load it or apply its settings.")
                .font(.caption).foregroundStyle(.secondary)
        }
        if let diagnostic {
            Text(verbatim: "\(diagnostic.reference == nil ? "Quick Smoke Check" : "Extended Bench") · Requested \(diagnostic.target)")
                .font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true)
            if let profile = diagnostic.reference {
                Text(verbatim: "Reference only · \(profile.referenceLabel)").font(.caption).fixedSize(horizontal: false, vertical: true)
            }
            switch diagnostic.result {
            case nil: ProgressView("Checking…")
            case .success(let run): checkDetails(run)
            case .failure(let error): Text(verbatim: "Check failed. \(error.localizedDescription)").foregroundStyle(.red)
            }
        } else if busyAction == "diagnostic" {
            ProgressView("Finishing the previous check. Its results will be discarded.")
        }
    }

    private var serverSection: some View {
        var seen = Set<String>()
        let targets = discovered.filter { seen.insert($0.id).inserted }
        let first = targets.first { $0.id == firstTarget?.id }
        let second = targets.first { $0.id == secondTarget?.id }
        return DisclosureGroup("Check and compare server models") {
            VStack(alignment: .leading, spacing: 8) {
                Text("These servers may forward prompts off this Mac.").font(.caption).foregroundStyle(.secondary)
                serverPicker("First", selection: $firstTarget, targets: targets)
                serverChecks(first)
                Divider()
                serverPicker("Second", selection: $secondTarget, targets: targets)
                TextField("Comparison prompt", text: $comparePrompt).textFieldStyle(.roundedBorder)
                if let first, let second {
                    let repeated = first.endpointLabel == second.endpointLabel && first.modelID == second.modelID
                    Button(repeated ? "Run twice on the same model" : "Compare responses") { runComparison(first, second) }
                        .disabled(busyAction != nil || comparePrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                } else {
                    Text("Refresh the local server list below or choose another model.").font(.caption)
                }
                if busyAction == "compare" {
                    ProgressView(comparison == nil ? "Finishing the previous comparison. Its results will be discarded." : "Comparing…")
                }
                switch comparison?.result {
                case .success(let report):
                    comparisonAnswer("First", report.baseline)
                    comparisonAnswer("Second", report.candidate)
                case .failure(let error):
                    Text(verbatim: "Comparison failed. \(error.localizedDescription) Check the servers and try again.").foregroundStyle(.red)
                case nil: EmptyView()
                }
            }
            .controlSize(.small)
        }
        .onChange(of: targets.map(\.id), initial: true) {
            if firstTarget == nil, let first = targets.first {
                firstTarget = first
                secondTarget = targets.dropFirst().first ?? first
            }
        }
        .onChange(of: [first?.id, second?.id, comparePrompt]) { comparison = nil }
        .onChange(of: first?.id) { diagnostic = nil }
        .onChange(of: pinnedStore?.profiles) {
            if let saved = diagnostic?.reference, pinnedStore?.profiles.contains(saved) != true { diagnostic = nil }
        }
        .onDisappear {
            diagnostic = nil
            comparison = nil
        }
    }

    private func serverPicker(_ title: String, selection: Binding<DiscoveredLocalModel?>, targets: [DiscoveredLocalModel]) -> some View {
        HStack(alignment: .top) {
            Menu(title) {
                ForEach(targets) { model in
                    Button(model.serverLabel) { selection.wrappedValue = model }
                }
            }.fixedSize().disabled(targets.isEmpty)
            if let model = selection.wrappedValue {
                let available = targets.contains { $0.id == model.id }
                Text(verbatim: available ? model.serverLabel : "Unavailable · \(model.serverLabel)")
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func comparisonAnswer(_ title: String, _ side: CompareSideResultDTO) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(verbatim: "\(title) · Requested \(side.label)").font(.caption.weight(.semibold))
            if side.outcome == "passed" { Text(verbatim: side.reply).textSelection(.enabled) }
            else { Text(verbatim: side.error ?? "No answer returned. Check the server and try again.").foregroundStyle(.red) }
        }.fixedSize(horizontal: false, vertical: true)
    }

    private func runComparison(_ first: DiscoveredLocalModel, _ second: DiscoveredLocalModel) {
        let request = UUID(), prompt = comparePrompt
        comparison = (request, nil)
        runStudioTask(busyKey: "compare", clearMessages: false) {
            Result {
                try CloakFFI.compareProfiles(
                    prompt: prompt, baselineLabel: first.serverLabel, baselineArtifactID: "",
                    baselineBaseURL: first.baseURL.absoluteString, baselineModelID: first.modelID, baselineFingerprint: "",
                    candidateLabel: second.serverLabel, candidateArtifactID: "",
                    candidateBaseURL: second.baseURL.absoluteString, candidateModelID: second.modelID, candidateFingerprint: ""
                )
            }
        } onSuccess: { result in
            if comparison?.id == request { comparison?.result = result }
        }
    }

    private func runOfflineReadinessCheck() {
        let active = pinnedStore?.artifacts.first(where: { $0.artifactId == pinnedStore?.activeArtifactId }) ?? pinnedStore?.artifacts.first(where: \.filesVerified)
        readinessReport = try? CloakFFI.checkOfflineReadiness(
            workflowName: "Offline Local Chat & Connected Apps", securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced, hasVerifiedLocalModel: active?.filesVerified == true,
            activeModelLabel: active?.displayName, localEngineAvailable: true, ragFolderCount: settings.localContextOptions.approvedFolders.count,
            requiresRagFolders: false, offlineDatasetCount: OfflineDataManager.shared.downloadedLevel.values.filter { $0 > 0 }.count, requiresOfflineDataset: false
        )
    }

    private func copyRecipeToClipboard(_ art: ModelArtifactDTO) {
        statusText = nil
        do {
            let json = try CloakFFI.exportModelRecipeJSON(artifactID: art.artifactId, sourceDeviceLabel: MacHardwareProfile.current.summaryBadge, dataDir: dataDirPath)
            let copied = Clipboard.copy(json)
            errorText = copied ? nil : "Couldn’t copy the recipe. Try Copy Recipe again before changing the pin."
            if copied { statusText = "Paste the recipe for \(art.displayName) into a private file. Check it before saving. It includes one profile and no model files." }
        } catch { errorText = "Couldn’t export the recipe. \(error.localizedDescription)" }
    }
    private func importRecipeJSON() {
        let raw = recipeDraft.trimmingCharacters(in: .whitespacesAndNewlines); guard !raw.isEmpty else { return }
        do { pinnedStore = try CloakFFI.importModelRecipeJSON(raw, dataDir: dataDirPath); showImportRecipe = false; recipeDraft = ""; statusText = "Imported model details and one profile. Model files are unchanged." }
        catch { errorText = error.localizedDescription }
    }
    private func pinArtifactOnly(_ artifact: ModelArtifactDTO) {
        let dir = dataDirPath; runStudioTask(clearMessages: false) { try CloakFFI.pinArtifact(artifact, dataDir: dir) } onSuccess: { pinnedStore = $0; statusText = "Pinned metadata for \(artifact.displayName). No model files downloaded." }
    }

    private func startInstallAndPin(artifact: ModelArtifactDTO, specs: [ModelFileSpecDTO]) {
        guard !startingDownload, downloadTaskID == nil, onlineAllowed else { return }
        startingDownload = true
        errorText = nil
        statusText = nil
        let mdir = modelsDirPath, ddir = dataDirPath, secProfile = settings.securityProfile.rawValue, offlineEnf = settings.offlineSessionEnforced
        Launch.networkMonitor.beginProvisioning()
        Task.detached(priority: .userInitiated) {
            defer { Task { @MainActor in startingDownload = false; Launch.networkMonitor.endProvisioning() } }
            do {
                let started = try CloakFFI.startCustomModelDownload(modelsDir: mdir, modelID: artifact.artifactId, files: specs, securityProfile: secProfile, offlineSessionEnforced: offlineEnf)
                await MainActor.run { downloadTaskID = started.taskId; startingDownload = false }
                while true {
                    try await Task.sleep(for: .milliseconds(400))
                    let snap = try CloakFFI.pollCustomModelDownload(taskID: started.taskId)
                    await MainActor.run { downloadProgress = snap }
                    if snap.status == "completed" {
                        let installed = artifact.markedInstalled(localDir: URL(filePath: mdir).appending(path: artifact.artifactId).path, installedAt: ISO8601DateFormatter().string(from: .now))
                        let store = try CloakFFI.pinArtifact(installed, dataDir: ddir)
                        await MainActor.run { pinnedStore = store; downloadTaskID = nil; downloadProgress = nil; statusText = "Pinned \(artifact.displayName) with its installed files." }
                        break
                    } else if snap.status == "cancelled" || snap.status == "failed" {
                        await MainActor.run { downloadTaskID = nil; downloadProgress = nil; errorText = snap.error ?? (snap.status == "cancelled" ? "Download cancelled." : "Download failed.") }
                        break
                    }
                }
            } catch { await MainActor.run { downloadTaskID = nil; downloadProgress = nil; errorText = error.localizedDescription } }
        }
    }

    private func cancelActiveDownload() { if let tid = downloadTaskID { _ = try? CloakFFI.cancelCustomModelDownload(taskID: tid) } }

    private func setActivePin(_ id: String) { let dir = dataDirPath; runStudioTask(clearMessages: false) { try CloakFFI.setActivePinnedArtifact(id: id, dataDir: dir) } onSuccess: { pinnedStore = $0; statusText = "Selected the active pin for Connected Apps setup. Choose your Chat model separately." } }
    private func removePin(_ id: String) { let dir = dataDirPath; runStudioTask(clearMessages: false) { try CloakFFI.removePinnedArtifact(id: id, dataDir: dir) } onSuccess: { pinnedStore = $0 } }

    @ViewBuilder
    private func appleSiliconLoraPlanDisclosure(weightBytes: UInt64, contextLen: UInt32) -> some View {
        if let plan = try? CloakFFI.estimateAppleSiliconLoraPlan(
            modelWeightBytes: weightBytes, contextLength: contextLen, hostRamBytes: hardwareRamBytes, residentChatBytes: 4 * 1_073_741_824
        ) {
            DisclosureGroup("Apple Silicon MLX QLoRA Fit (\(plan.fits ? "Fits" : "Tight"))", isExpanded: $showLoraPlan) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(plan.summary).font(.caption2).foregroundStyle(plan.fits ? Color.secondary : .orange).fixedSize(horizontal: false, vertical: true)
                    Text("Weights \(CloakByteFormat.string(plan.baseWeightsBytes)) · LoRA r=\(plan.recommendedRank) \(CloakByteFormat.string(plan.loraAdaptersBytes)) · AdamW \(CloakByteFormat.string(plan.optimizerStatesBytes)) · Activations \(CloakByteFormat.string(plan.activationsKvBytes))")
                        .font(.caption2.monospacedDigit()).foregroundStyle(.tertiary)
                    HStack(spacing: 6) {
                        Text(plan.mlxCommand).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(2).textSelection(.enabled)
                        Spacer(minLength: 4)
                        CopyButton("Copy MLX LoRA Command", side: 20, text: plan.mlxCommand)
                    }
                }.padding(.top, 2)
            }.font(.caption2.weight(.semibold))
        }
    }
}
