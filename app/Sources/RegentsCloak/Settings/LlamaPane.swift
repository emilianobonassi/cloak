import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import SwiftUI

struct LlamaPane: View {
    @Bindable var settings: AppSettings
    let downloads: [ModelDownload]
    let adapterDownloads: [String: ModelDownload]
    let rewording: Manifest.Model
    enum UpdateCheckState: Equatable { case idle, upToDate, updatesAvailable(Int), incomplete, failed }
    enum ListRefreshState: Equatable { case idle, upToDate, added(Int), notice(String) }
    struct PreviewState {
        var checkingUpdates = false, updateState: UpdateCheckState = .idle
        var refreshingList = false, listRefreshState: ListRefreshState = .idle
        var newModelIDs: [String] = []
    }
    var preview: PreviewState? = nil
    var onOpenSwarm: (() -> Void)? = nil

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var discovered: [DiscoveredLocalModel] = []
    @State private var scanningServers = false
    @State private var scanServersTask: Task<Void, Never>?
    @State private var lastScannedAt: Date?
    @State private var customEndpointDraft = ""
    @State private var customEndpointError: String?
    @State private var showMoreModels = false
    @State private var ggufBadges: [String: [String]] = [:]
    @State private var updatesByModel: [String: PublisherChange] = [:]
    @State private var updateCheck: Task<Void, Never>?
    @State private var updateCheckState: UpdateCheckState = .idle
    @State private var refreshingList = false
    @State private var refreshListTask: Task<Void, Never>?
    @State private var refreshMatrixTask: Task<Void, Never>?
    @State private var listRefreshState: ListRefreshState = .idle
    @State private var newlyAddedModelIDs: [String] = []
    @State private var extraMatrixModels: [EvaluatedMatrixModelDTO] = []
    @State private var baselineMatrixModelIDs: Set<String> = []
    @State private var overridesReport: UserModelOverridesReport?
    @State private var trackedVmlxDownload = false
    @State private var requestedModel: String?
    @State private var freeDiskBytes: UInt64? = MacHardwareProfile.availableDiskBytes(at: Launch.layout.support)
    @State private var matrixResolution: MachineMatrixResolutionDTO?
    @ScaledMetric(relativeTo: .body) private var roleSymbolWidth: CGFloat = 16
    private static let featuredAvailableTopID = "qwen4-35b-a3b-ud-q3"

    private static func ranked(_ models: [ModelDownload], prioritizeFeatured: Bool = false) -> [ModelDownload] {
        func statusRank(_ s: TestedModelRecord.QualificationStatus?) -> Int {
            switch s { case .verifiedDefault: 0; case .verifiedAlternative: 1; case .evaluationCandidate: 2; case .experimentalEngine: 3; case nil: 4 }
        }
        func roleRank(_ r: LocalModelRole?) -> Int {
            switch r { case .everyday: 0; case .fastSmall: 1; case .codingTools: 2; case .science: 3; case .specialist: 4; case nil: 5 }
        }
        return models.sorted { l, r in
            if l.fits != r.fits { return l.fits }
            if prioritizeFeatured && l.fits && r.fits {
                let lf = l.model.name == featuredAvailableTopID, rf = r.model.name == featuredAvailableTopID
                if lf != rf { return lf }
            }
            let lr = LocalModelCatalog.builtInRecord(for: l.model.name), rr = LocalModelCatalog.builtInRecord(for: r.model.name)
            if statusRank(lr?.status) != statusRank(rr?.status) { return statusRank(lr?.status) < statusRank(rr?.status) }
            if roleRank(lr?.role) != roleRank(rr?.role) { return roleRank(lr?.role) < roleRank(rr?.role) }
            if (lr?.highlightBadge != nil) != (rr?.highlightBadge != nil) { return lr?.highlightBadge != nil }
            return l.model.memory < r.model.memory
        }
    }

    var body: some View {
        let hardware = MacHardwareProfile.current
        let chipTier: LocalChipTier = switch hardware.tier { case .base: .base; case .pro: .pro; case .max: .max; case .ultra: .ultra }
        let guidance = hardware.localModelGuidance
        let chatDownloads = Self.ranked(downloads.filter { !$0.rewords })
        let rewriterDownload = downloads.first(where: \.rewords)
        let bestDownload = chatDownloads.first { $0.fits && $0.model.name == guidance.recommendedBuiltInID }
            ?? chatDownloads.first { $0.fits && $0.model.engine == .vmlx } ?? chatDownloads.first(where: \.fits)
        let externalSelection = settings.externalLocalSelection
        let chosenBuiltIn = settings.answerModel.flatMap { id in chatDownloads.contains { $0.model.name == id } ? id : nil } ?? bestDownload?.model.name
        let chosenDownload = chatDownloads.first { $0.model.name == chosenBuiltIn } ?? bestDownload
        let best = bestDownload?.model.name
        let hosts = downloads.flatMap(\.hosts).reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        let bullets = [
            "Downloads fetch verified weights straight from \(hosts.joined(separator: " and ")), which sees this Mac's IP address.",
            "Download size, working memory (weights + KV cache + runtime buffers), and tested Cloak context are listed separately.",
            "Inkling 2 Mini JANGH2 measured on M4 Max 48 GB: 74.1 tok/s lean (5.6 GB RSS; ~10.3 GB peak autoregressive, ~12.9 GB peak with DSpark MTP on ≥24 GB).",
            "Prompt rewriting always uses \(rewording.label) separately from your Local chat model.",
        ]

        Form {
            tasksSection(hardware: hardware, chipTier: chipTier, chatDownloads: chatDownloads, externalSelection: externalSelection, chosenBuiltIn: chosenBuiltIn)
            let hasMLXActivity = chatDownloads.contains { $0.model.engine == .vmlx && ($0.state == .installed || $0.isUnderWay) }
            let managedMlxReady = MacHardwareProfile.supportsManagedMlxServe
                && Launch.supervisor.manifest.pack(.mlxServe) != nil
                && Launch.supervisor.runtimePacks.state(for: .mlxServe).isReady
            if let vmlxPack = Launch.supervisor.manifest.pack(.vmlx) {
                let vmlxState = Launch.supervisor.runtimePacks.state(for: .vmlx)
                let needsVmlx = hasMLXActivity && !vmlxState.isReady && !(settings.preferredMlxEngine == .managedMlxServe && managedMlxReady)
                if vmlxState.isBusy || trackedVmlxDownload || needsVmlx {
                    vmlxRuntimeBanner(pack: vmlxPack, state: vmlxState, hasModel: hasMLXActivity)
                }
            }
            if MacHardwareProfile.supportsManagedMlxServe,
               let mlxServePack = Launch.supervisor.manifest.pack(.mlxServe) {
                let mlxState = Launch.supervisor.runtimePacks.state(for: .mlxServe)
                let isStale: Bool = if case .stalePin = mlxState { true } else { false }
                if hasMLXActivity || mlxState.isBusy || isStale || mlxState.isReady || settings.preferredMlxEngine == .managedMlxServe {
                    mlxServeRuntimeBanner(pack: mlxServePack, state: mlxState)
                }
            } else if settings.preferredMlxEngine == .managedMlxServe {
                Section {
                    HStack(alignment: .center, spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Label("Managed mlx-serve is unavailable on this Mac", systemImage: "exclamationmark.triangle.fill")
                                .font(.callout.weight(.medium)).foregroundStyle(.orange)
                            Text("Managed mlx-serve requires Apple Silicon, macOS 26.2 or later, and a signed mlx-serve runtime pack. Cloak will not silently switch engines.")
                                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 8)
                        Button("Switch to vmlx-worker") {
                            settings.preferredMlxEngine = .vmlxWorker
                            Launch.supervisor.unloadLocalModels()
                        }.controlSize(.small)
                    }.padding(.vertical, 2)
                } header: { Text("Apple Silicon MLX Engine") }
            }
            let pinnedSet = Set(settings.pinnedLocalModels)
            let installedModels = chatDownloads.filter { $0.state == .installed || ($0.isReplacing && $0.verification != nil) }
            let installedIDs = Set(installedModels.map(\.model.name))
            let availableModels = Self.ranked(chatDownloads.filter { !installedIDs.contains($0.model.name) }, prioritizeFeatured: true)
            let effCheckingUpdates = preview?.checkingUpdates ?? (updateCheck != nil)
            let effUpdateState = preview?.updateState ?? publisherState(for: installedModels)
            let effRefreshingList = preview?.refreshingList ?? refreshingList
            let effListRefreshState = preview?.listRefreshState ?? listRefreshState
            let effNewIDs = preview?.newModelIDs ?? newlyAddedModelIDs
            let newSet = Set(effNewIDs)
            let currentVersion = "v\(Launch.manifest.release)"

            Section {
                if installedModels.isEmpty {
                    Text("No built-in models downloaded yet. Pick a recommended model above or install one below.")
                        .font(.callout).foregroundStyle(.secondary)
                } else {
                    let pinnedInstalled = installedModels.filter { pinnedSet.contains($0.model.name) }
                    let otherInstalled = installedModels.filter { !pinnedSet.contains($0.model.name) }
                    ForEach(pinnedInstalled, id: \.model.name) { modelRow($0, chosenBuiltIn: chosenBuiltIn, externalSelection: externalSelection, best: best, pinned: true, isNew: false) }
                    if !pinnedInstalled.isEmpty && !otherInstalled.isEmpty { Divider().opacity(0.45) }
                    ForEach(otherInstalled, id: \.model.name) { modelRow($0, chosenBuiltIn: chosenBuiltIn, externalSelection: externalSelection, best: best, pinned: false, isNew: false) }
                }
            } header: {
                HStack(spacing: 6) {
                    Text("Installed Models")
                    if !installedModels.isEmpty {
                        Text("\(installedModels.count)").font(.caption2.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary)
                            .padding(.horizontal, 6).padding(.vertical, 1).background(Color.primary.opacity(0.06), in: Capsule())
                    }
                    InfoButton("About Model", hint: bullets.joined(separator: " ")) { BulletNote("Local Models", bullets: bullets) }
                    Spacer(minLength: 6)
                    if effCheckingUpdates {
                        HStack(spacing: 4) { ProgressView().controlSize(.mini); Text("Checking…").font(.caption).foregroundStyle(.secondary) }
                    } else if effUpdateState == .upToDate {
                        HStack(spacing: 3) {
                            Image(systemName: "checkmark.circle.fill").font(.caption2).foregroundStyle(.green)
                            Text("No changes reported").font(.caption).foregroundStyle(.secondary)
                        }
                    } else if case .updatesAvailable(let count) = effUpdateState {
                        HStack(spacing: 3) {
                            Image(systemName: "info.circle").font(.caption2)
                            Text("Publisher changes (\(count))").font(.caption.weight(.medium))
                        }
                    } else if effUpdateState == .incomplete {
                        Text("Check incomplete").font(.caption).foregroundStyle(.orange)
                            .tip("Publisher file hashes were unavailable for some files.")
                    } else if effUpdateState == .failed {
                        Text("Check failed").font(.caption).foregroundStyle(.orange)
                            .tip("Couldn’t check publisher information. Try Check Updates again.")
                    }
                    Text(currentVersion).font(.caption2.monospacedDigit()).foregroundStyle(.tertiary)
                        .tip("Cloak \(currentVersion)\(matrixResolution.map { " · Catalog \($0.matrixRevision)" } ?? "")")
                    if settings.securityProfile == .privateCloud {
                        Button("Check Updates") { checkModelUpdates(manual: true) }
                            .buttonStyle(.borderless).font(.caption).disabled(installedModels.isEmpty || effCheckingUpdates || settings.offlineSessionEnforced)
                            .tip(settings.offlineSessionEnforced ? "Paused while Strict Offline Session is on." : "Compare the publisher’s files on Hugging Face with the versions in this Cloak release.")
                    }
                }
            }.onChange(of: installedIDs) { clearPublisherCheck() }

            if !availableModels.isEmpty || !extraMatrixModels.isEmpty {
                let newlyAddedDownloads = effNewIDs.compactMap { id in availableModels.first { $0.model.name == id } }
                let pinnedAvailable = availableModels.filter { !newSet.contains($0.model.name) && pinnedSet.contains($0.model.name) }
                let otherAvailable = availableModels.filter { !newSet.contains($0.model.name) && !pinnedSet.contains($0.model.name) }
                Section {
                    let rowTransition: AnyTransition = reduceMotion ? .identity : .asymmetric(insertion: .move(edge: .top).combined(with: .opacity), removal: .opacity)
                    ForEach(extraMatrixModels) { entry in
                        NewMatrixModelRow(entry: entry).transition(rowTransition)
                    }
                    ForEach(newlyAddedDownloads, id: \.model.name) { download in
                        modelRow(download, chosenBuiltIn: chosenBuiltIn, externalSelection: externalSelection, best: best, pinned: pinnedSet.contains(download.model.name), isNew: true)
                            .transition(rowTransition)
                    }
                    if (!extraMatrixModels.isEmpty || !newlyAddedDownloads.isEmpty) && (!pinnedAvailable.isEmpty || !otherAvailable.isEmpty) { Divider().opacity(0.45) }
                    ForEach(pinnedAvailable, id: \.model.name) { modelRow($0, chosenBuiltIn: chosenBuiltIn, externalSelection: externalSelection, best: best, pinned: true, isNew: false) }
                    if !pinnedAvailable.isEmpty && !otherAvailable.isEmpty { Divider().opacity(0.45) }
                    ForEach(otherAvailable, id: \.model.name) { modelRow($0, chosenBuiltIn: chosenBuiltIn, externalSelection: externalSelection, best: best, pinned: false, isNew: false) }
                } header: {
                    let countBadge = Text("\(availableModels.count + extraMatrixModels.count)").font(.caption2.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary)
                        .padding(.horizontal, 6).padding(.vertical, 1).background(Color.primary.opacity(0.06), in: Capsule()).fixedSize()
                    let refreshBtn = Button { refreshAvailableList() } label: {
                        HStack(spacing: 4) {
                            if effRefreshingList { ProgressView().controlSize(.mini); Text("Refreshing…") }
                            else { Image(systemName: "arrow.clockwise").font(.caption2); Text("Refresh List") }
                        }
                    }
                    .buttonStyle(.borderless).font(.caption).fixedSize().disabled(effRefreshingList)
                    .tip("Check for newly approved models compatible with this Mac.")
                    let statusBadge = Group {
                        if !effRefreshingList {
                            if effListRefreshState == .upToDate {
                                Label("List unchanged", systemImage: "checkmark.circle").font(.caption).foregroundStyle(.secondary).fixedSize()
                            } else if case .added(let count) = effListRefreshState {
                                Text("+\(count) new").font(.caption.weight(.medium)).foregroundStyle(.tint).fixedSize()
                            }
                        }
                    }
                    let rankedLabel = Text(verbatim: "Ranked for \(hardware.summaryBadge)").font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 6) {
                            Text("Available to Install").fixedSize()
                            countBadge; refreshBtn; statusBadge
                            Spacer(minLength: 6)
                            rankedLabel
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 6) { Text("Available to Install").fixedSize(); countBadge; Spacer(minLength: 4); refreshBtn; statusBadge }
                            rankedLabel
                        }
                    }
                    if !effRefreshingList, case .notice(let message) = effListRefreshState {
                        Text(verbatim: message).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                } footer: {
                    HStack(spacing: 4) {
                        Text("Open-source engines run every model on this Mac.")
                        InfoButton("Engines") {
                            LinkNote(text: "[vmlx-swift](https://github.com/osaurus-ai/vmlx-swift) (pinned 52fdb628 · RAM-only KV cache) · [nanoattention](https://github.com/justrach/nanoattention) (v0.3.4 · Zig + Metal · DFlash 2) · [llama.cpp](https://github.com/ggml-org/llama.cpp) (GGUF & prompt rewriter).")
                        }
                    }
                }
            }

            if hardware.isM5OrNewer || hardware.canRunInkling2Small { smallQuantsSection(hardware: hardware, guidance: guidance) }
            LocalModelStudioSection(settings: settings, discovered: discovered, freeDiskBytes: freeDiskBytes)
            if let onOpenSwarm {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Label("Model Swarm", systemImage: "arrow.trianglehead.branch").font(.callout.weight(.semibold))
                            Spacer(minLength: 6)
                            Button("Open Swarm") { onOpenSwarm() }.controlSize(.small).fixedSize()
                        }
                        Text("Browse witnessed OpenFace & Pirate Face swarms, join Spotlight seeding targets, verify .torrent or magnet links offline, and share verified models with an explicit 1 MiB/s cap.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }.padding(.vertical, 2)
                } header: { Text("Swarm & Seeding") }
            } else {
                ModelSharingSection(settings: settings, chatDownloads: chatDownloads)
            }
            localServersSection(externalSelection: externalSelection)

            Section {
                LabeledContent("Depth") {
                    Picker("Depth", selection: $settings.localReasoningEffort) {
                        ForEach(LocalReasoningEffort.allCases) { Text($0.title).tag($0) }
                    }.pickerStyle(.segmented).labelsHidden().fixedSize()
                }
            } header: { Text("Thinking") } footer: { Text(settings.localReasoningEffort.detail) }

            testingSection(hardware: hardware, chipTier: chipTier)

            if externalSelection == nil, let adapter = chosenDownload?.model.unfilteredLora, let adapterDownload = adapterDownloads[adapter.name] {
                UnfilteredAdapterSection(settings: settings, adapter: adapter, download: adapterDownload)
            }
            if let rewriterDownload {
                Section {
                    ModelRow(download: rewriterDownload, chosen: false, best: false, selectable: false) {}
                } header: { Text("Prompt Rewriter") } footer: {
                    Text("Rewrites prompts on this Mac before Private Cloud, Anon Inference, Connected Apps and agents send them over Tor.")
                }
            }
            userOverridesSection
        }
        .onAppear { refresh(); refreshMatrix(); scanLocalServers(); inspectInstalledGGUFs(); loadUserOverrides(); if settings.securityProfile == .privateCloud && !settings.offlineSessionEnforced { checkModelUpdates(manual: false) } }
        .onReturn { refresh(); refreshMatrix(); scanLocalServers(); inspectInstalledGGUFs(); loadUserOverrides() }
        .onDisappear {
            clearPublisherCheck()
            refreshListTask?.cancel(); refreshListTask = nil; refreshingList = false
            refreshMatrixTask?.cancel(); refreshMatrixTask = nil
            scanServersTask?.cancel(); scanServersTask = nil; scanningServers = false
        }
        .onChange(of: settings.securityProfile == .privateCloud && !settings.offlineSessionEnforced) { _, allowed in
            if !allowed {
                clearPublisherCheck()
                refreshListTask?.cancel(); refreshListTask = nil; refreshingList = false
            }
        }
        .onChange(of: downloads.map(\.state)) { refresh(); inspectInstalledGGUFs() }
        .onChange(of: Launch.supervisor.runtimePacks.state(for: .vmlx).isBusy, initial: true) { _, busy in if busy { trackedVmlxDownload = true } }
    }

    private func tasksSection(
        hardware: MacHardwareProfile, chipTier: LocalChipTier, chatDownloads: [ModelDownload],
        externalSelection: AppSettings.ExternalLocalSelection?, chosenBuiltIn: String?
    ) -> some View {
        Section {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            let effMatrix = BreakUIStore.shared.isActive ? BreakUIStore.shared.matrixResolution : matrixResolution
            let effBadge = BreakUIStore.shared.hardwareBadgeOverride ?? hardware.summaryBadge(freeDiskBytes: freeDiskBytes)
            #else
            let effMatrix = matrixResolution; let effBadge = hardware.summaryBadge(freeDiskBytes: freeDiskBytes)
            #endif
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: "cpu").foregroundStyle(.tint).accessibilityHidden(true)
                    Text("Recommended").font(.subheadline.weight(.semibold)).lineLimit(1).layoutPriority(1)
                    Spacer(minLength: 6)
                    Text(effBadge).font(.caption2.weight(.medium)).foregroundStyle(.secondary).monospacedDigit()
                        .lineLimit(1).minimumScaleFactor(0.85).truncationMode(.tail)
                        .padding(.horizontal, 7).padding(.vertical, 2).background(Color.primary.opacity(0.06), in: Capsule())
                        .tip(effMatrix.map { "Matrix \($0.matrixRevision) · \($0.matchedTierLabel) · \($0.recommendedModels.count) recommended of \($0.allowedModels.count) allowed\($0.diskConstrainedIds.isEmpty ? "" : " · \($0.diskConstrainedIds.count) constrained by free disk")" } ?? hardware.summaryBadge)
                }
                Text(effMatrix?.guidance ?? LocalModelCatalog.hardwareGuidance(memoryGiB: hardware.memoryGiB, chipTier: chipTier, chipGeneration: hardware.generation))
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }.padding(.vertical, 2)

            ForEach([LocalModelRole.everyday, .fastSmall, .codingTools, .science]) { role in
                ForEach(LocalModelCatalog.recommendedList(for: role, memoryGiB: hardware.memoryGiB, chipTier: chipTier, chipGeneration: hardware.generation)) { rec in
                    let matching = rec.builtInModelName.flatMap { name in chatDownloads.first { $0.model.name == name } }
                    let isSelected = externalSelection == nil && matching?.model.name == chosenBuiltIn
                    let requirement = matching.flatMap { chatRequirement(for: $0, selected: isSelected) }
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: role.symbol).foregroundStyle(.tint).frame(width: roleSymbolWidth).padding(.top, 2).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 3) {
                            TMFlowLayout(spacing: 6) {
                                Text(verbatim: role.title).font(.callout.weight(.semibold))
                                Text(verbatim: "· \(rec.name)").font(.callout).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                                if let highlight = rec.highlightBadge {
                                    Text(verbatim: highlight).font(.caption2.weight(.semibold)).foregroundStyle(.tint)
                                        .padding(.horizontal, 6).padding(.vertical, 1).background(.tint.opacity(0.14), in: Capsule()).fixedSize()
                                } else { Self.statusPill(rec.status) }
                            }
                            Text(verbatim: rec.resourceSummary).font(.caption).foregroundStyle(.secondary).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                            if role == .science {
                                Text(verbatim: rec.usedFor).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                            if let requirement {
                                Text(requirement).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            } else if let matching, matching.fits, case .stopped = matching.state,
                               let reason = matching.blocked.map(DownloadSection.text) ?? DownloadSection.note(matching) {
                                Text(reason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                            if !rec.capabilities.badges.isEmpty {
                                TMFlowLayout(spacing: 4) {
                                    ForEach(rec.capabilities.badges, id: \.self) { pill in
                                        Text(pill).font(.caption2).foregroundStyle(.secondary).padding(.horizontal, 5).padding(.vertical, 1).background(Color.primary.opacity(0.05), in: Capsule()).fixedSize()
                                    }
                                }.padding(.top, 1)
                            }
                        }
                        Spacer(minLength: 6)
                        if let matching, matching.fits {
                            if matching.state == .installed {
                                if case .mismatch = matching.verification {
                                    StatusPill("Repair below", .blocked)
                                } else {
                                    if isSelected {
                                        Image(systemName: "checkmark").foregroundStyle(.tint).accessibilityLabel("Installed and selected")
                                    } else {
                                        Button("Use") { selectModel(matching.model.name) }.controlSize(.small).fixedSize()
                                    }
                                    Button("Chat") {
                                        if isSelected { requestedModel = nil }
                                        else { selectModel(matching.model.name) }
                                        AppDelegate.current?.openNewChat(mode: .llama)
                                    }.controlSize(.small).fixedSize().disabled(requirement != nil)
                                        .tip(requirement ?? "Open Local Chat with \(rec.name).")
                                }
                            } else if matching.isUnderWay {
                                StatusPill(matching.stateWord.text, matching.stateWord.tone)
                            } else {
                                Button(matching.hasTransfer ? matching.resumeTitle : "Install") { installRecommendation(matching) }
                                    .controlSize(.small).fixedSize().buttonStyle(.cloakProminent).disabled(matching.blocked != nil)
                            }
                        } else if let url = rec.repositoryURL {
                            Link(destination: url) { Label("Open on Hugging Face", systemImage: "arrow.up.right.square").labelStyle(.iconOnly) }.help("View \(rec.repo) on Hugging Face")
                        }
                    }.padding(.vertical, 1)
                }
            }
        } header: { Text("Recommended for This Mac") } footer: { Text("Tailored to \(hardware.summaryBadge). Photos and Coding tools tags show only once Cloak has tested them end to end.") }
    }

    private func smallQuantsSection(hardware: MacHardwareProfile, guidance: MacHardwareProfile.ModelGuidance) -> some View {
        Section {
            ForEach(MacHardwareProfile.verifiedInkling2SmallQuants) { quant in
                let fits = hardware.memoryGiB >= quant.minRAMGiB, isTopPick = guidance.recommendedSmallQuant?.id == quant.id
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: fits ? "checkmark.circle.fill" : "exclamationmark.circle").foregroundStyle(fits ? .green : .secondary).padding(.top, 2).accessibilityLabel(fits ? "Fits" : "Too large")
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(quant.title).fontWeight(isTopPick ? .semibold : .regular)
                            if fits && isTopPick { StatusPill("Best fit", .ready) } else if !fits { StatusPill("Needs \(quant.minRAMGiB) GB", .off) }
                        }
                        Text("\(quant.engine) · \(String(format: "%.1f", quant.sizeGB)) GB · \(quant.highlight)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 6)
                    Link(destination: quant.url) { Label("Open on Hugging Face", systemImage: "arrow.up.right.square").labelStyle(.iconOnly) }.help("Open \(quant.repo) on Hugging Face")
                }.opacity(fits ? 1.0 : 0.78)
            }
        } header: { Text("Inkling 2 Small") } footer: {
            HStack(spacing: 4) {
                Text("Needs 192 GB or more. Run it in a server app, then choose it under Local Servers.")
                InfoButton("About Inkling 2 Small", note: "Inkling 2 Small uses 17B of its 594B parameters at a time (384 experts). On 192–512 GB Macs, serve a version above with oMLX, mlx-serve or llama-server on this Mac. On 16–128 GB Macs, use Inkling 2 Mini.")
            }
        }
    }

    private func localServersSection(externalSelection: AppSettings.ExternalLocalSelection?) -> some View {
        Section {
            if let ext = externalSelection, !discovered.contains(where: { $0.baseURL == ext.baseURL && $0.modelID == ext.modelID }) {
                HStack(spacing: 8) {
                    Image(systemName: "largecircle.fill.circle").foregroundStyle(.tint).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: ext.displayName).fontWeight(.medium).lineLimit(2).truncationMode(.middle).tip(ext.modelID)
                        Text(verbatim: ext.serverName).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer(); StatusPill("Not running", .attention).fixedSize()
                }.tip(ext.baseURL.absoluteString)
            }
            if scanningServers && discovered.isEmpty {
                HStack(spacing: 8) { StatusPill("Scanning", .working); Text("Looking for server apps on this Mac…").font(.callout).foregroundStyle(.secondary) }.frame(minHeight: 26, alignment: .leading)
            } else if discovered.isEmpty {
                HStack(spacing: 4) {
                    Text("No server apps running on this Mac.").font(.callout).foregroundStyle(.secondary)
                    InfoButton("Servers Checked", note: "Splash on port 8000, TensorFold on 8080, mlx-serve on 11234, LM Studio on 1234, Ollama on 11434, oMLX, mlx-exl3, and Darkbloom Local.")
                }.frame(minHeight: 26, alignment: .leading)
            } else {
                ForEach(discovered) { model in
                    let selected = externalSelection?.baseURL == model.baseURL && externalSelection?.modelID == model.modelID
                    let caps = LocalModelCatalog.externalCapabilities(server: model.server, modelID: model.modelID)
                    let serverTitle = model.serverVersion.map { "\(model.server.rawValue) \($0)" } ?? model.server.rawValue
                    Button { settings.selectExternalLocal(model) } label: {
                        HStack(alignment: .top, spacing: 8) {
                            Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                                .foregroundStyle(selected ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                                .padding(.top, 2).accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(verbatim: model.displayName)
                                    .fontWeight(selected ? .semibold : .regular)
                                    .lineLimit(2).truncationMode(.middle).tip(model.modelID)
                                TMFlowLayout(spacing: 5) {
                                    Text(verbatim: serverTitle).font(.caption).foregroundStyle(.secondary).fixedSize()
                                    if let health = model.healthStatus?.lowercased(), health.contains("warm") || health.contains("load") {
                                        StatusPill(health.contains("load") ? "Loading…" : "Warming…", .attention).fixedSize()
                                    }
                                    // Always render security/trust/caveat badges first and never hide behind overflow.
                                    ForEach(model.caveatBadges, id: \.self) { caveat in
                                        let isWarning = caveat.localizedCaseInsensitiveContains("upgrade")
                                            || caveat.localizedCaseInsensitiveContains("unverified")
                                            || caveat.localizedCaseInsensitiveContains("greedy")
                                            || caveat.localizedCaseInsensitiveContains("disk")
                                            || caveat.localizedCaseInsensitiveContains("lossy")
                                        Text(verbatim: caveat)
                                            .font(.caption2.weight(.medium))
                                            .foregroundStyle(isWarning ? Color.orange : .secondary)
                                            .padding(.horizontal, 5).padding(.vertical, 1)
                                            .background((isWarning ? Color.orange : Color.primary).opacity(0.10), in: Capsule())
                                            .fixedSize()
                                    }
                                    ForEach(caps.badges, id: \.self) { pill in
                                        Text(verbatim: pill).font(.caption2.weight(.medium)).foregroundStyle(pill == "Photos" ? Color.accentColor : .secondary)
                                            .padding(.horizontal, 5).padding(.vertical, 1).background((pill == "Photos" ? Color.accentColor : Color.primary).opacity(0.08), in: Capsule()).fixedSize()
                                    }
                                }
                            }
                            Spacer(minLength: 4)
                            if selected { Image(systemName: "checkmark").font(.callout.weight(.semibold)).foregroundStyle(.tint).accessibilityLabel("Selected") }
                        }.contentShape(.rect)
                    }
                    .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : []).tip(model.baseURL.absoluteString)
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    TextField("Custom loopback server", text: $customEndpointDraft, prompt: Text("Add loopback server (e.g. 127.0.0.1:8001 for oMLX / mlx-exl3)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).controlSize(.small)
                        .onSubmit { addCustomLoopbackEndpoint() }
                    Button("Add") { addCustomLoopbackEndpoint() }
                        .controlSize(.small).fixedSize()
                        .disabled(customEndpointDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || settings.customLocalServerEndpoints.count >= 8)
                }
                if let customEndpointError {
                    Text(verbatim: customEndpointError).font(.caption2).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                }
                if !settings.customLocalServerEndpoints.isEmpty {
                    TMFlowLayout(spacing: 5) {
                        ForEach(settings.customLocalServerEndpoints, id: \.self) { endpoint in
                            HStack(spacing: 4) {
                                Text(verbatim: endpoint).font(.caption2.monospaced()).foregroundStyle(.secondary)
                                Button {
                                    settings.removeCustomLocalServerEndpoint(endpoint)
                                    scanLocalServers()
                                } label: {
                                    Image(systemName: "xmark.circle.fill").font(.caption2)
                                }
                                .buttonStyle(.plain).foregroundStyle(.secondary)
                                .accessibilityLabel("Remove \(endpoint)")
                            }
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(Color.primary.opacity(0.06), in: Capsule()).fixedSize()
                        }
                    }
                }
            }.padding(.top, 2)
        } header: {
            HStack(spacing: 6) {
                Text("Local Servers"); Spacer()
                if scanningServers { ProgressView().controlSize(.mini) }
                else if let lastScannedAt { Text("Checked \(lastScannedAt.formatted(date: .omitted, time: .standard))").font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
                if externalSelection != nil { Button("Use Built-in") { settings.selectExternalLocal(nil) }.buttonStyle(.borderless).font(.caption).fixedSize() }
                Button { scanLocalServers() } label: { Label("Refresh", systemImage: "arrow.clockwise") }
                    .buttonStyle(.borderless).accessibilityLabel("Refresh local server models").disabled(scanningServers).tip("Look for server apps running on this Mac.")
            }
        } footer: { Text("Choose a server app's model for Local chats. Cloak can't check how that app handles your data.") }
    }

    private func testingSection(hardware: MacHardwareProfile, chipTier: LocalChipTier) -> some View {
        let catalogExtras = LocalModelCatalog.records.filter { $0.builtInModelName == nil }
        return Section {
            DisclosureHeader(title: "More Models", isExpanded: $showMoreModels) {
                Text("\(catalogExtras.count) models").font(.caption).foregroundStyle(.secondary).monospacedDigit()
            }
            if showMoreModels {
                ForEach(catalogExtras) { rec in
                    let fits = rec.fits(memoryGiB: hardware.memoryGiB)
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: rec.role.symbol).foregroundStyle(fits ? .secondary : .tertiary).frame(width: roleSymbolWidth).padding(.top, 2).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(rec.name).font(.callout.weight(.medium))
                                Self.statusPill(rec.status)
                                if !fits { StatusPill("Needs \(rec.minMacRAMGiB) GB", .off) }
                                else if let bwNote = rec.bandwidthNote(chipTier: chipTier) { Text(bwNote).font(.caption2).foregroundStyle(.secondary) }
                            }
                            Text("\(rec.role.title) · \(rec.resourceSummary) · \(rec.engine)").font(.caption).foregroundStyle(.secondary).monospacedDigit()
                            Text(rec.evidence).font(.caption).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 6)
                        if let url = rec.repositoryURL { Link(destination: url) { Label("Open on Hugging Face", systemImage: "arrow.up.right.square").labelStyle(.iconOnly) }.help("View \(rec.repo) on Hugging Face") }
                    }.opacity(fits ? 1.0 : 0.78).padding(.vertical, 3)
                }
            }
        } header: { Text("Testing") } footer: { Text("Each model is tested for speed, memory and reliability before it joins Built-in Models.") }
    }

    private var userOverridesSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 6) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Custom model overrides (`models.user.toml`)").font(.callout).fixedSize(horizontal: false, vertical: true)
                    Text("Configure custom local GGUFs, draft models, KV quant, or MoE ratios.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                TMFlowLayout(spacing: 6) {
                    Button("Reload") { loadUserOverrides() }.controlSize(.small).fixedSize()
                    Button("Edit models.user.toml") { openUserOverridesFile() }.controlSize(.small).fixedSize()
                }
            }
            if let rep = overridesReport, !rep.overrides.isEmpty {
                Text(verbatim: "Loaded \(rep.overrides.count) custom override\(rep.overrides.count == 1 ? "" : "s"): \(rep.overrides.map(\.id).joined(separator: ", "))")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let diags = overridesReport?.diagnostics, !diags.isEmpty {
                ForEach(Array(diags.prefix(6).enumerated()), id: \.offset) { _, d in
                    Label {
                        Text(verbatim: "Line \(d.line) (\(d.key)): \(d.message)")
                    } icon: {
                        Image(systemName: d.severity == "error" ? "exclamationmark.triangle.fill" : "info.circle")
                    }
                        .font(.caption).foregroundStyle(d.severity == "error" ? .orange : .secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
        } header: { Text("Advanced") }
    }

    private func inspectInstalledGGUFs() {
        let targets: [(String, [String])] = downloads.filter { !$0.rewords && $0.state == .installed }.map { m in
            let dir = Launch.layout.model(m.model)
            return (m.model.name, m.model.files.filter { $0.path.lowercased().hasSuffix(".gguf") }.map { dir.appending(path: $0.path).path })
        }
        Task.detached(priority: .utility) {
            var found: [String: [String]] = [:]
            for (name, paths) in targets { for p in paths { if let meta = try? CloakFFI.inspectGGUF(at: p) { for b in meta.displayBadges where !(found[name]?.contains(b) ?? false) { found[name, default: []].append(b) } } } }
            let result = found; await MainActor.run { ggufBadges = result }
        }
    }
    private func installRecommendation(_ download: ModelDownload) {
        let name = download.model.name, previous = settings.answerModel, external = settings.externalLocalSelection
        requestedModel = name
        download.start {
            if requestedModel == name && settings.answerModel == previous && settings.externalLocalSelection == external {
                selectModel(name)
            }
        }
    }

    private func selectModel(_ name: String) {
        requestedModel = nil
        settings.selectExternalLocal(nil)
        settings.answerModel = name
    }

    private func vmlxRuntimeBanner(pack: Manifest.RuntimePack, state: RuntimePackManager.PackState, hasModel: Bool) -> some View {
        let offline = settings.effectiveSecurityProfile == .localOnly
        let sizeText = CloakByteFormat.string(pack.archiveSize)
        let isStale: Bool = if case .stalePin = state { true } else { false }
        return Section {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .center, spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        if state.isReady {
                            Label("Apple Silicon MLX runtime verified & ready", systemImage: "checkmark.seal.fill")
                                .font(.callout.weight(.medium)).foregroundStyle(.green)
                            Text("SHA-256 verified against this build’s notarized manifest.")
                                .font(.caption).foregroundStyle(.secondary)
                        } else {
                            Label(isStale ? "Apple Silicon MLX runtime update required" : "Apple Silicon MLX runtime required", systemImage: state.isBusy ? "arrow.down.circle" : "cpu")
                                .font(.callout.weight(.medium)).foregroundStyle(state.isBusy ? Color.primary : .orange)
                            Text(isStale ? "Update the MLX engine to match this Cloak release." : "MLX models need the signed vMLX engine (\(sizeText)) to chat.")
                                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            if offline && !state.isBusy { Text(settings.offlineSessionEnforced ? "Strict Offline Session blocks engine downloads." : "Local only blocks engine downloads.").font(.caption) }
                        }
                        DownloadSourceLink(url: pack.archiveURL)
                    }
                    Spacer(minLength: 8)
                    if state.isBusy {
                        Button("Cancel") { Launch.supervisor.runtimePacks.cancel(.vmlx) }.controlSize(.small)
                    } else {
                        if state.isReady || !hasModel { Button("Dismiss") { trackedVmlxDownload = false }.controlSize(.small) }
                        if !state.isReady {
                            let action = if case .failed = state { "Retry" } else { isStale ? "Update" : "Install" }
                            Button("\(action) \(sizeText)") {
                                trackedVmlxDownload = true
                                Launch.supervisor.runtimePacks.startDownload(.vmlx)
                            }.buttonStyle(.cloakProminent).controlSize(.small).disabled(offline)
                        }
                    }
                }
                RuntimePackStateDetail(state: state, subject: "vMLX")
            }.padding(.vertical, 2)
        } header: { Text("Apple Silicon MLX Engine") }
    }

    private func mlxServeRuntimeBanner(pack: Manifest.RuntimePack, state: RuntimePackManager.PackState) -> some View {
        let offline = settings.effectiveSecurityProfile == .localOnly
        let sizeText = CloakByteFormat.string(pack.archiveSize)
        let isStale: Bool = if case .stalePin = state { true } else { false }
        let engineBinding = Binding<ManagedMlxEnginePreference>(
            get: { settings.preferredMlxEngine },
            set: { next in
                guard settings.preferredMlxEngine != next else { return }
                settings.preferredMlxEngine = next
                Launch.supervisor.unloadLocalModels()
            }
        )
        return Section {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .center, spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        if state.isReady {
                            Label("Managed mlx-serve runtime verified (macOS 26.2+)", systemImage: "checkmark.seal.fill")
                                .font(.callout.weight(.medium)).foregroundStyle(.green)
                            Text("SHA-256 verified against this build’s notarized manifest (Seatbelt-confined, RAM-only).")
                                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        } else {
                            Label(isStale ? "Managed mlx-serve update required" : "Optional managed mlx-serve runtime", systemImage: state.isBusy ? "arrow.down.circle" : "cpu")
                                .font(.callout.weight(.medium)).foregroundStyle(state.isBusy ? Color.primary : .orange)
                            Text("Optional Apple Silicon macOS 26.2+ engine (\(sizeText)). Default stays vmlx-worker until selected.")
                                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            if offline && !state.isBusy {
                                Text(settings.offlineSessionEnforced ? "Strict Offline Session blocks engine downloads." : "Local only blocks engine downloads.")
                                    .font(.caption)
                            }
                        }
                        DownloadSourceLink(url: pack.archiveURL)
                    }
                    Spacer(minLength: 8)
                    if state.isBusy {
                        Button("Cancel") { Launch.supervisor.runtimePacks.cancel(.mlxServe) }.controlSize(.small)
                    } else if !state.isReady {
                        let action = if case .failed = state { "Retry" } else { isStale ? "Update" : "Install" }
                        Button("\(action) \(sizeText)") {
                            Launch.supervisor.runtimePacks.startDownload(.mlxServe)
                        }.buttonStyle(.cloakProminent).controlSize(.small).disabled(offline)
                    }
                }
                if state.isReady || settings.preferredMlxEngine == .managedMlxServe {
                    Divider().opacity(0.45)
                    Picker("MLX engine", selection: engineBinding) {
                        ForEach(ManagedMlxEnginePreference.allCases) { option in
                            Text(option.title).tag(option)
                        }
                    }
                    .pickerStyle(.menu)
                    .accessibilityLabel("Preferred Apple Silicon MLX engine")
                    if settings.preferredMlxEngine == .managedMlxServe {
                        Text("Opt-in Seatbelt-confined engine · RAM-only (no SSD cache) · strict model ID verification · Unfiltered LoRA requires vmlx-worker.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
                RuntimePackStateDetail(state: state, subject: "mlx-serve")
            }.padding(.vertical, 2)
        } header: { Text("Managed mlx-serve (Optional · macOS 26.2+)") }
    }

    private func chatRequirement(for download: ModelDownload, selected: Bool) -> String? {
        if !download.fits || download.state != .installed { return nil }
        if case .mismatch = download.verification { return nil }
        let activeLora = settings.unfilteredLocal ? download.model.unfilteredLora : nil
        if download.model.engine == .vmlx {
            if settings.preferredMlxEngine == .managedMlxServe {
                if let reason = Launch.supervisor.managedMlxServeBlockReason(for: download.model, lora: activeLora) {
                    return reason
                }
            } else if Launch.supervisor.manifest.pack(.vmlx) != nil,
                      !Launch.supervisor.runtimePacks.state(for: .vmlx).isReady {
                return "Finish installing the Apple Silicon MLX engine to chat."
            }
        }
        if let adapter = activeLora,
           adapterDownloads[adapter.name]?.state != .installed {
            let instruction = "In Behavior, install the adapter or turn off Unfiltered."
            return selected ? instruction : "Select this model first. " + instruction
        }
        return nil
    }

    private func modelRow(_ download: ModelDownload, chosenBuiltIn: String?, externalSelection: AppSettings.ExternalLocalSelection?, best: String?, pinned: Bool, isNew: Bool) -> some View {
        let selected = externalSelection == nil && download.model.name == chosenBuiltIn
        let selectModel = { self.selectModel(download.model.name) }
        return ModelRow(download: download, chosen: selected, best: download.model.name == best,
                        pinned: pinned, onTogglePin: { settings.togglePinnedLocalModel(download.model.name) },
                        ggufBadges: ggufBadges[download.model.name] ?? [], updateInfo: updatesByModel[download.model.name],
                        isNew: isNew, chatRequirement: chatRequirement(for: download, selected: selected), onOpenChat: {
            selectModel()
            AppDelegate.current?.openNewChat(mode: .llama)
        }, choose: selectModel)
    }
    private func publisherState(for installed: [ModelDownload]) -> UpdateCheckState {
        guard !installed.isEmpty, settings.securityProfile == .privateCloud, !settings.offlineSessionEnforced else { return .idle }
        let count = installed.count { updatesByModel[$0.model.name] != nil }
        return count == 0 || updateCheckState == .incomplete ? updateCheckState : .updatesAvailable(count)
    }
    private func clearPublisherCheck() {
        updateCheck?.cancel()
        updateCheck = nil
        updatesByModel = [:]
        updateCheckState = .idle
    }
    private func checkModelUpdates(manual: Bool) {
        guard settings.securityProfile == .privateCloud, !settings.offlineSessionEnforced, updateCheck == nil else { return }
        let profile = settings.securityProfile.rawValue, modelsDir = Launch.layout.support.appending(path: "models").path, started = ContinuousClock.now
        updatesByModel = [:]; updateCheckState = .idle
        updateCheck = Task.detached(priority: .utility) {
            let outcome = Result {
                let reports = try CloakFFI.checkModelUpdates(profile: profile, modelsDir: modelsDir)
                let incomplete = reports.isEmpty || reports.contains { $0.upstreamSha256.isEmpty }
                return (changes: try PublisherChange.group(reports), incomplete: incomplete)
            }
            if manual {
                let elapsed = started.duration(to: .now)
                if elapsed < .milliseconds(450) { try? await Task.sleep(for: .milliseconds(450) - elapsed) }
            }
            await MainActor.run {
                if Task.isCancelled { return }
                updateCheck = nil
                guard settings.securityProfile.rawValue == profile, !settings.offlineSessionEnforced else { return }
                switch outcome {
                case .success(let result):
                    updatesByModel = result.changes
                    updateCheckState = result.incomplete ? .incomplete : .upToDate
                case .failure: updateCheckState = .failed
                }
            }
        }
    }
    private func hardwareMatrixContext() -> (ramGiB: UInt32, tier: UInt8, diskGiB: UInt32?, dir: String) {
        let hw = MacHardwareProfile.current
        let tier: UInt8 = switch hw.tier { case .base: 0; case .pro: 1; case .max: 2; case .ultra: 3 }
        let diskGiB = freeDiskBytes.map { UInt32(min($0 / 1_000_000_000, UInt64(UInt32.max))) }
        return (UInt32(hw.memoryGiB), tier, diskGiB, Launch.layout.support.path)
    }
    private func refreshAvailableList() {
        guard !refreshingList else { return }
        refresh(); loadUserOverrides()
        let ctx = hardwareMatrixContext(), profile = settings.securityProfile.rawValue, offline = settings.offlineSessionEnforced, started = ContinuousClock.now
        let known = Array(baselineMatrixModelIDs.union(downloads.map(\.model.name)).union(extraMatrixModels.map(\.model.id)))
        let builtInNames = Set(downloads.map(\.model.name))
        let reduce = reduceMotion
        refreshingList = true
        refreshListTask?.cancel()
        refreshListTask = Task.detached(priority: .utility) {
            let res = try? CloakFFI.refreshModelMatrix(dataDir: ctx.dir, profile: profile, offlineSession: offline, platform: "macos", ramGiB: ctx.ramGiB, backend: "metal", chipTier: ctx.tier, freeDiskGiB: ctx.diskGiB, knownModelIds: known)
            let elapsed = started.duration(to: .now)
            if elapsed < .milliseconds(450) { try? await Task.sleep(for: .milliseconds(450) - elapsed) }
            await MainActor.run {
                refreshingList = false
                refreshListTask = nil
                guard !Task.isCancelled,
                      settings.securityProfile.rawValue == profile,
                      settings.offlineSessionEnforced == offline else { return }
                if let res {
                    matrixResolution = res.resolution
                    baselineMatrixModelIDs.formUnion(res.resolution.allowedModels.map(\.model.id))
                    let addedSet = Set(res.addedModelIds)
                    let newBuiltIn = res.addedModelIds.filter { builtInNames.contains($0) && !newlyAddedModelIDs.contains($0) }
                    let existingExtra = Set(extraMatrixModels.map(\.model.id))
                    let newExtra = res.resolution.allowedModels.filter { addedSet.contains($0.model.id) && !builtInNames.contains($0.model.id) && ($0.model.builtInModelName.map { !builtInNames.contains($0) } ?? true) && !existingExtra.contains($0.model.id) }
                    let totalNew = newBuiltIn.count + newExtra.count
                    let apply = {
                        if !newBuiltIn.isEmpty { newlyAddedModelIDs.insert(contentsOf: newBuiltIn, at: 0) }
                        if !newExtra.isEmpty { extraMatrixModels.insert(contentsOf: newExtra, at: 0) }
                        listRefreshState = switch res.status {
                        case "offline": .notice("Offline · Using local list")
                        case "updated": totalNew > 0 ? .added(totalNew) : .notice("List updated")
                        case "upToDate": .upToDate
                        default: .notice("Refresh unavailable · Using local list")
                        }
                    }
                    if reduce { apply() } else { withAnimation(.spring(response: 0.38, dampingFraction: 0.84), apply) }
                } else { listRefreshState = .notice("Refresh unavailable · Using local list") }
            }
        }
    }
    private func loadUserOverrides() { overridesReport = try? CloakFFI.loadUserModelOverrides() }
    private func openUserOverridesFile() {
        let rep = try? CloakFFI.loadUserModelOverrides()
        let url = rep?.path.map { URL(filePath: $0) } ?? FileManager.default.homeDirectoryForCurrentUser.appending(path: ".config/regents-cloak/models.user.toml")
        if !FileManager.default.fileExists(atPath: url.path) {
            try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            let tpl = "# Regents Cloak custom local model overrides\n# [models.my-custom-gguf]\n# display_name = \"My Custom Model\"\n# gguf_path = \"/path/to/model.gguf\"\n# ctx_size = 16384\n# cache_type_k = \"q8_0\"\n# cache_type_v = \"q8_0\"\n# pinned = true\n"
            try? Data(tpl.utf8).write(to: url, options: .atomic)
        }
        NSWorkspace.shared.open(url); loadUserOverrides()
    }
    private func refresh() { freeDiskBytes = MacHardwareProfile.availableDiskBytes(at: Launch.layout.support); downloads.forEach { $0.refreshAsync() }; adapterDownloads.values.forEach { $0.refreshAsync() } }
    private func refreshMatrix() {
        let ctx = hardwareMatrixContext()
        refreshMatrixTask?.cancel()
        refreshMatrixTask = Task.detached(priority: .utility) {
            let res = try? CloakFFI.resolveModelMatrix(dataDir: ctx.dir, platform: "macos", ramGiB: ctx.ramGiB, backend: "metal", chipTier: ctx.tier, freeDiskGiB: ctx.diskGiB)
            await MainActor.run {
                guard !Task.isCancelled else { return }
                matrixResolution = res
                if let res { baselineMatrixModelIDs.formUnion(res.allowedModels.map(\.model.id)) }
            }
        }
    }
    private static func statusPill(_ status: TestedModelRecord.QualificationStatus) -> StatusPill {
        let tone: Tone = switch status { case .verifiedDefault, .verifiedAlternative: .ready; case .evaluationCandidate: .off; case .experimentalEngine: .attention }
        return StatusPill(status.badge, tone)
    }
    private func addCustomLoopbackEndpoint() {
        let raw = customEndpointDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty else { return }
        if settings.addCustomLocalServerEndpoint(raw) {
            customEndpointDraft = ""
            customEndpointError = nil
            scanLocalServers()
        } else {
            customEndpointError = "Only numeric local http://127.0.0.1:<port> or http://[::1]:<port> servers are allowed (up to 8)."
        }
    }
    private func scanLocalServers() {
        guard !scanningServers else { return }
        let custom = settings.customLocalServerEndpoints
        scanningServers = true
        scanServersTask?.cancel()
        scanServersTask = Task {
            let found = await LocalServerDiscovery.discover(customEndpoints: custom)
            guard !Task.isCancelled else { return }
            discovered = found
            lastScannedAt = .now
            scanningServers = false
            scanServersTask = nil
        }
    }
}

private struct UnfilteredAdapterSection: View {
    @Bindable var settings: AppSettings; let adapter: Manifest.Model.Adapter; let download: ModelDownload
    var body: some View {
        let size = DownloadSection.text(download.total)
        let repoURL = adapter.repositoryURL ?? URL(string: "https://huggingface.co/AtomicChat/Inkling-2-Mini-Uncensored-GGUF")!
        Section {
            Toggle("Unfiltered", isOn: Binding(get: { settings.unfilteredLocal }, set: { on in
                settings.unfilteredLocal = on; if on, download.state != .installed, !download.isUnderWay { download.start() }
            }))
            if settings.unfilteredLocal && download.state != .installed {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        if download.isUnderWay {
                            ProgressView(value: Double(download.done), total: Double(max(download.total, 1))).controlSize(.small).accessibilityLabel("Download")
                            Text("\(DownloadSection.status(download.state)) \(DownloadSection.text(download.done)) of \(size)").font(.callout).foregroundStyle(.secondary).monospacedDigit()
                            Spacer(); Button("Pause") { download.pause() }.controlSize(.small)
                        } else {
                            Text(DownloadSection.note(download) ?? "Adapter download required (\(size)).").font(.callout).foregroundStyle(.secondary)
                            Spacer(); Button(download.done > 0 ? "Continue" : "Download") { download.start() }.controlSize(.small).disabled(download.blocked != nil)
                        }
                    }
                    DownloadSourceLink(url: adapter.file.url)
                }
            }
        } header: { Text("Behavior") } footer: {
            Text("An optional \(size) uncensored add-on from [Hugging Face](\(repoURL.absoluteString)). It stops refusals, with about 1.5% lower accuracy.")
        }
    }
}

private struct NewMatrixModelRow: View {
    let entry: EvaluatedMatrixModelDTO
    var body: some View {
        let m = entry.model
        LabeledContent {
            HStack(spacing: 4) {
                Text(String(format: "%.1f GB", m.downloadGB)).monospacedDigit().foregroundStyle(.secondary).padding(.trailing, 4)
                if let url = URL(string: "https://huggingface.co/\(m.repo)") {
                    SymbolButton("Open on Hugging Face", symbol: "arrow.up.right.square") { NSWorkspace.shared.open(url) }.overhanging()
                }
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(verbatim: m.displayName).lineLimit(2).truncationMode(.middle)
                    Text("NEW").font(.system(size: 9, weight: .bold)).foregroundStyle(.white)
                        .padding(.horizontal, 5).padding(.vertical, 1.5).background(Color.accentColor, in: Capsule()).fixedSize()
                    InfoButton(m.displayName, note: "\(m.runtime) · \(m.license) · rev \(m.revision.prefix(8))\n\n\(m.summary)")
                }
                Text(verbatim: "\(entry.fitNote) · \(m.contextTokens / 1000)K ctx").font(.caption).foregroundStyle(.secondary).monospacedDigit()
            }
        }
        .padding(.horizontal, 8).padding(.vertical, 5)
        .background(Color.accentColor.opacity(0.05), in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.accentColor.opacity(0.65), lineWidth: 1))
    }
}

private struct OpenFaceSelection: Codable, Identifiable, Sendable {
    let id, mirrorUrl, repoType, repoId, revision, subset: String
    let partIndex, partTotal: Int64
    let archiveOnly: Bool
    let trustPolicyVersion: String
    let infohashV1, infohashV2, manifestSha256, signedPayloadSha256: String

    var title: String {
        [repoType.capitalized, subset, partTotal > 0 ? "Part \(partIndex) of \(partTotal)" : ""]
            .filter { !$0.isEmpty }.joined(separator: " · ")
    }
    var archiveURL: URL? {
        let prefix = repoType == "dataset" ? "datasets/" : ""
        return URL(string: "https://huggingface.co/\(prefix)\(repoId)/tree/\(revision)")
    }
    var torrentURL: URL? { URL(string: "\(mirrorUrl)/api/v1/torrents/\(infohashV2.lowercased()).torrent") }
}

private struct OpenFaceDownloadRequest: Encodable, Sendable {
    let dataDir: String
    let securityProfile: String
    let selection: OpenFaceSelection
    let includePatterns: [String]
    let useP2p: Bool
    let allowDht: Bool
    let torSocksProxy: String?
    let viaTor: Bool
    let offlineSessionEnforced: Bool
    let explicitP2pConsent: Bool
}

private struct OpenFaceSnapshotSyncDTO: Decodable, Sendable {
    let fromCache: Bool
    let notModified: Bool
    let staleFallback: Bool
    let sourceUrl: String
    let viaTor: Bool
    let cachePath: String
    let fetchedAt: String
    let totalEntries: Int
    let verifiedEntries: Int
    let rejectedEntries: Int
}

private struct Sha256FindResponseDTO: Decodable, Sendable {
    struct OpenFaceHit: Decodable, Identifiable, Sendable {
        let source: String
        let repoId: String
        let repoType: String
        let revision: String
        let filePath: String
        let sizeBytes: UInt64
        let sha256: String
        let infohashV1: String
        let infohashV2: String
        let license: String?
        let locallyVerifiedWitnesses: Int
        var id: String { "\(repoId):\(revision):\(filePath):\(sha256)" }
    }
    struct PirateFaceHit: Decodable, Identifiable, Sendable {
        let sha256: String
        let repoId: String
        let path: String
        let revision: String?
        let infohash: String?
        var id: String { "\(repoId):\(revision ?? ""):\(path):\(sha256)" }
    }
    let openfaceHits: [OpenFaceHit]
    let piratefaceHits: [PirateFaceHit]
    var piratefaceStatus: String? = nil
    var piratefaceError: String? = nil
}

private struct PirateFaceHomeDTO: Decodable, Sendable {
    struct Spotlight: Decodable, Identifiable, Sendable {
        let repoId: String
        let infohash: String
        let magnet: String
        let license: String?
        let seeders: UInt64
        let targetSeeders: UInt64
        let progressPct: UInt8
        let sizeBytes: UInt64
        let seedingEligible: Bool
        let openfaceWitnessVerified: Bool
        var isOfficialOrg: Bool? = nil
        var typosquatOf: String? = nil
        var id: String { "\(repoId):\(infohash)" }
    }
    struct NeedsSeeder: Decodable, Identifiable, Sendable {
        let repoId: String
        let requestCount: UInt64
        var id: String { repoId }
    }
    struct Maker: Decodable, Identifiable, Sendable {
        let repoId: String
        let author: String
        let name: String
        let license: String?
        let paramLabel: String
        let sizeBytes: UInt64
        let sizeLabel: String
        let format: String
        let revision: String
        let seeders: UInt64
        let leechers: UInt64
        let trackerSeeders: UInt64
        let dhtSeeders: UInt64
        let hfBacked: Bool
        let openfaceWitnessVerified: Bool
        var isOfficialOrg: Bool? = nil
        var typosquatOf: String? = nil
        var id: String { "\(repoId):\(revision)" }
    }
    let apiBase: String
    let viaTor: Bool
    let spotlights: [Spotlight]
    let needsSeeders: [NeedsSeeder]
    let makers: [Maker]
    let note: String
}

private struct PirateFaceLookupDTO: Decodable, Sendable {
    struct FileRef: Decodable, Identifiable, Sendable {
        let path: String
        let sha256: String
        var id: String { "\(path):\(sha256)" }
    }
    struct QuantSummary: Decodable, Identifiable, Sendable {
        let quantId: String
        let label: String
        let revision: String
        let fileCount: Int
        let weightFiles: [String]
        let pickleWarningFiles: [String]
        let hasPythonCode: Bool
        var id: String { quantId }
    }
    let apiBase: String
    let repoId: String
    let revision: String
    let source: String
    let status: String
    let license: String?
    let seeders: UInt64
    let leechers: UInt64
    let infohash: String
    let magnet: String
    let torrentUrl: String?
    let hfBacked: Bool
    let activeQuant: String?
    let files: [FileRef]
    let quants: [QuantSummary]
    let pickleWarningFiles: [String]
    let hasPythonCode: Bool
    let pythonWarningFiles: [String]
    let seedingEligible: Bool
    let openfaceWitnessVerified: Bool
    let note: String
    var manifestFingerprint: String? = nil
    var isOfficialOrg: Bool? = nil
    var typosquatOf: String? = nil
}

private struct ModelShareStatusDTO: Decodable {
    struct Posture: Decodable { let platform, sandboxMode, detail: String; let sandboxEnforced: Bool }
    struct Caps: Decodable { let engineName, engineVersion: String; let disableUploadCompiled: Bool; let hybridV1V2Interop: Bool? }
    struct FsProbe: Decodable {
        let probed: Bool
        let supportsSparseFiles: Bool
        let supportsHardLinks: Bool
        let warning: String?
    }
    struct Install: Decodable, Identifiable {
        let installId, artifactId, groupId, runtimeViewDir: String
        let repoId, licenseSpdx: String?; let totalBytes: UInt64
        var id: String { installId }
        var identity: String { [repoId, installId].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.joined(separator: "\n") }
    }
    struct Coord: Decodable { let policyEpoch: UInt64; let installs: [String: Install]? }
    struct Transfer: Decodable, Identifiable, Sendable {
        let id, kind, repoId, infohashV1, phase: String; let installId, infohashV2, error: String?
        let downloadedBytes, uploadedBytes, totalBytes, downloadSpeedBps, uploadSpeedBps: UInt64; let livePeers: Int
        var selection: OpenFaceSelection?
        var includePatterns: [String]? = nil
    }
    let posture: Posture; let capabilities: Caps; let coordinator: Coord; var liveTransfers: [Transfer]?; let workerBinaryAvailable: Bool?
    var seedBlocks: [String: String]? = nil
    var fsProbe: FsProbe? = nil
}
private struct OpenFaceBrowseDTO: Decodable, Sendable {
    struct Stats: Decodable, Sendable { let verified_repos, endangered_count, active_swarm_seeders: UInt64 }
    struct File: Decodable, Sendable {
        let path, sha256, url: String
        let size: UInt64
    }
    struct Item: Decodable, Identifiable, Sendable {
        let repoId, repoType, revision, upstreamUrl, infohashV1, infohashV2, health, trustBadge, summary, torrentUrl: String
        let license, seedingDenialReason: String?; let totalSizeBytes, seederCount, trackerSeeders: UInt64
        let fileCount, locallyVerifiedWitnesses: Int; let formats, pickleWarningFiles: [String]; let hasTorrentBlob, seedingEligible: Bool
        var hasPythonCode: Bool? = nil
        var pythonWarningFiles: [String]? = nil
        var verifiedWitnessLabels: [String]? = nil
        var selection: OpenFaceSelection?
        var files: [File]?
        var downloadIssue: String?
        var validSignatureCount: Int?
        var isOfficialOrg: Bool? = nil
        var typosquatOf: String? = nil
        var id: String { selection?.id ?? "\(repoType):\(repoId):\(revision):\(infohashV1):\(torrentUrl)" }
        var issue: String? {
            if let downloadIssue { return downloadIssue }
            if selection == nil || fileCount == 0 || files?.count != fileCount {
                return "Browse a mirror with complete file details."
            }
            return nil
        }

        // A chat model may use only part of an archive. Every required file must
        // match the built-in source URL (including commit and remote path), size and hash.
        func containsChatFiles(_ required: [Manifest.Model.File]) -> Bool {
            guard issue == nil, repoType == "model", !required.isEmpty, let files else { return false }
            return required.allSatisfy { pin in
                files.contains { $0.url == pin.url.absoluteString && $0.size == pin.size && $0.sha256 == pin.sha256 }
            }
        }
    }
    let mirrorUrl, note: String; let total: UInt64; let stats: Stats?; let items: [Item]
    var nextOffset: UInt64? = nil
    var hasMore: Bool? = nil
}
private struct LocalTorrentInspectDTO: Decodable {
    struct Tor: Decodable {
        let name, infohashV1, rawInfoSha256, totalBytesDecimal, trustBadge: String
        let infohashV2: String?; let isHybridV2: Bool?; let paddingFileCount: Int?; let fileCount: Int
        let pickleWarningFiles: [String]?; let installPermitted: Bool
    }
    struct Mag: Decodable { let infohashV1, trustBadge, note: String; let infohashV2, displayName: String?; let isHybridV2: Bool? }
    let kind: String; let torrent: Tor?; let magnet: Mag?
}
private struct HfCacheExportDTO: Decodable, Sendable {
    let hubDir: String
    let repoCacheDir: String
    let blobsDir: String
    let snapshotPath: String
    let repoId: String
    let revision: String
    let filesWritten: Int
    let totalBytes: UInt64
    let cowClones: Int
    let atomicCopies: Int
    let refUpdated: Bool
}
private struct DiscoveredModelRootDTO: Decodable, Identifiable, Sendable {
    let label: String
    let path: String
    var id: String { path }
}
private struct CrossSeedMatchedFileDTO: Codable, Identifiable, Sendable {
    let manifestPath: String
    let localPath: String
    let sizeBytes: UInt64
    let sha256: String
    var id: String { "\(manifestPath):\(sha256)" }
}
private struct CrossSeedRepoMatchDTO: Decodable, Identifiable, Sendable {
    let repoId: String
    let repoType: String
    let revision: String
    let infohashV1: String
    let infohashV2: String
    let license: String?
    let isOfficialOrg: Bool
    let typosquatOf: String?
    let seedingEligible: Bool
    let seedingDenialReason: String?
    let fullMatch: Bool
    let alreadyInstalled: Bool
    let matchedFiles: [CrossSeedMatchedFileDTO]
    let matchedBytes: UInt64
    let totalFiles: Int
    let totalBytes: UInt64
    var id: String { "\(infohashV2):\(revision)" }
}
private struct CrossSeedScanStatsDTO: Decodable, Sendable {
    let filesVisited: Int
    let sizeCandidates: Int
    let filesHashed: Int
    let cacheHits: Int
    let bytesHashed: UInt64
    let matchedRepos: Int
    let fullRepos: Int
    let matchedBytes: UInt64
}
private struct CrossSeedScanResultDTO: Decodable, Sendable {
    let matches: [CrossSeedRepoMatchDTO]
    let stats: CrossSeedScanStatsDTO
    let scannedDirs: [String]
}
private struct CrossSeedIngestDTO: Decodable, Sendable {
    let installId: String
    let repoId: String
    let revision: String
    let infohashV1: String
    let filesIngested: Int
    let totalBytes: UInt64
    let cowClones: Int
    let atomicCopies: Int
    let seedingEligible: Bool
}

#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
enum BreakUIFixtureMode: String, CaseIterable, Identifiable {
    case live = "Live", demo = "Demo", worst = "Worst case", empty = "Empty", one = "One", many = "1,000 rows"
    var id: Self { self }
}
#endif

struct ModelSharingSection: View {
    private static let livePhases: Set<String> = ["checking", "starting", "downloading", "verifying", "seeding", "stopping"]
    private static let stoppablePhases: Set<String> = ["checking", "starting", "downloading", "seeding"]
    private static let downloadActivePhases: Set<String> = ["checking", "starting", "downloading", "verifying", "stopping"]
    private static let breakUIModeKey = "sh.regents.cloak.dev.modelShare.breakUIMode"
    private static let openFaceOnionURL = "http://khhesi4kbuidv7rxsrvxhzfltwpfycnfhqu6ss2tlml347o7xlu5krid.onion"

    @Bindable var settings: AppSettings
    let chatDownloads: [ModelDownload]
    let standalonePage: Bool
    @State private var expanded: Bool
    @State private var status: ModelShareStatusDTO?
    @State private var statusSeq = 0
    @State private var mirrorURL = "https://openface.co"
    @State private var useTorControlPlane = false
    @State private var offlineSnapshotOnly = false
    @State private var snapshotSyncing = false
    @State private var snapshotInfo: OpenFaceSnapshotSyncDTO?
    @State private var snapshotSeq = 0
    @State private var searchQuery = ""
    @State private var healthFilter = "all"
    @State private var safeOnly = true
    @State private var officialOnly = false
    @State private var browseResult: OpenFaceBrowseDTO?
    @State private var browseState = SwarmBrowseState<OpenFaceBrowseDTO.Item>()
    @State private var installsLimit = 8
    @State private var selectedQuantByItem: [String: String] = [:]
    @State private var pendingP2PIncludePatterns: [String] = []
    @State private var actionMessage: String?
    @State private var actionError: String?
    @State private var inspectInput = ""
    @State private var inspectResult: LocalTorrentInspectDTO?
    @State private var sha256FindResult: Sha256FindResponseDTO?
    @State private var sha256OnlineLoading = false
    @State private var lastInspectedSha256 = ""
    @State private var inspectError: String?
    @State private var inspectSeq = 0
    @State private var pendingP2PItem: OpenFaceSelection?
    @State private var checking: [String: OpenFaceSelection] = [:]
    @State private var startingSeedIDs = Set<String>()
    @State private var stoppingIDs = Set<String>()
    @State private var stoppingAll = false
    @State private var dismissed = Set<String>()
    @State private var verifyingChat: String?
    @State private var failedChat: String?
    @State private var pendingSeed: ModelShareStatusDTO.Install?
    @State private var pirateFaceHome: PirateFaceHomeDTO?
    @State private var pirateFaceLoading = false
    @State private var pirateFaceSeq = 0
    @State private var pirateFaceError: String?
    @State private var pirateFaceState = SwarmPirateFaceLookupState<PirateFaceLookupDTO>()
    @State private var startingPirateFaceRepos = Set<String>()
    @State private var exportingHfInstallIDs = Set<String>()
    @State private var crossSeedExpanded = false
    @State private var crossSeedRoots: [DiscoveredModelRootDTO] = []
    @State private var crossSeedSelectedPaths = Set<String>()
    @State private var crossSeedCustomDir = ""
    @State private var crossSeedLoadingRoots = false
    @State private var crossSeedScanning = false
    @State private var crossSeedScanSeq = 0
    @State private var crossSeedScanResult: CrossSeedScanResultDTO?
    @State private var crossSeedIngestingV2 = Set<String>()
    @State private var crossSeedError: String?
    @State private var confirmExternalURL: URL?
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private let pinnedBreakUIMode: Bool
    @State private var breakUIMode: BreakUIFixtureMode
    init(settings: AppSettings, chatDownloads: [ModelDownload] = [], initialExpanded: Bool = false, standalonePage: Bool = false, initialBreakUIMode: BreakUIFixtureMode? = nil) {
        self._settings = Bindable(wrappedValue: settings)
        self.chatDownloads = chatDownloads
        self.standalonePage = standalonePage
        self._expanded = State(initialValue: standalonePage || initialExpanded)
        self.pinnedBreakUIMode = initialBreakUIMode != nil
        let saved = UserDefaults.standard.string(forKey: Self.breakUIModeKey).flatMap(BreakUIFixtureMode.init(rawValue:)) ?? .live
        self._breakUIMode = State(initialValue: initialBreakUIMode ?? saved)
    }
    #else
    init(settings: AppSettings, chatDownloads: [ModelDownload] = [], initialExpanded: Bool = false, standalonePage: Bool = false) {
        self._settings = Bindable(wrappedValue: settings)
        self.chatDownloads = chatDownloads
        self.standalonePage = standalonePage
        self._expanded = State(initialValue: standalonePage || initialExpanded)
    }
    #endif

    private var p2pModeAllowed: Bool { settings.securityProfile == .privateCloud && !settings.offlineSessionEnforced }
    private var httpsModeAllowed: Bool { !settings.offlineSessionEnforced && settings.securityProfile != .anonCloud }
    private var torControlPlaneAllowed: Bool { !settings.offlineSessionEnforced && settings.securityProfile != .localOnly }
    private var torSocketAvailable: Bool { Launch.supervisor.torSocket != nil }
    private var mirrorIsOnion: Bool { mirrorURL.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().contains(".onion") }
    private var effectiveControlPlaneTor: Bool { useTorControlPlane || mirrorIsOnion || settings.securityProfile == .anonCloud }
    private var effectiveTorProxy: String? { effectiveControlPlaneTor ? Launch.supervisor.torSocket : nil }
    private var canQueryControlPlane: Bool {
        !settings.offlineSessionEnforced && (effectiveControlPlaneTor ? (torControlPlaneAllowed && torSocketAvailable) : httpsModeAllowed)
    }
    private var canBrowseCatalog: Bool { offlineSnapshotOnly || canQueryControlPlane }
    private var activeStatus: ModelShareStatusDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if breakUIMode != .live { return Self.syntheticStatus(mode: breakUIMode) }
        #endif
        return status
    }
    private var activeBrowse: OpenFaceBrowseDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if breakUIMode != .live { return Self.syntheticBrowse(mode: breakUIMode) }
        #endif
        return browseResult
    }
    private var activeInspect: LocalTorrentInspectDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if breakUIMode == .worst { return Self.syntheticWorstInspect() }
        #endif
        return inspectResult
    }
    private var activeSnapshotInfo: OpenFaceSnapshotSyncDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if breakUIMode != .live { return Self.syntheticSnapshotInfo(mode: breakUIMode) }
        #endif
        return snapshotInfo
    }
    private var activePirateFaceHome: PirateFaceHomeDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if breakUIMode != .live { return Self.syntheticPirateFaceHome(mode: breakUIMode) }
        #endif
        return pirateFaceHome
    }
    private var isLiveFixtureMode: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        return breakUIMode == .live
        #else
        return true
        #endif
    }
    private var currentBrowseQueryKey: SwarmBrowseQueryKey {
        SwarmBrowseQueryKey(
            mirrorURL: mirrorURL,
            useTorControlPlane: useTorControlPlane,
            offlineSnapshotOnly: offlineSnapshotOnly,
            searchQuery: searchQuery,
            healthFilter: healthFilter,
            safeOnly: safeOnly,
            officialOnly: officialOnly
        )
    }
    private var effectiveCrossSeedDirs: [String] {
        var dirs = crossSeedRoots.map(\.path).filter { crossSeedSelectedPaths.contains($0) }
        let custom = crossSeedCustomDir.trimmingCharacters(in: .whitespacesAndNewlines)
        if !custom.isEmpty && !dirs.contains(custom) {
            dirs.append(custom)
        }
        return dirs
    }
    private var activePirateFaceLookup: PirateFaceLookupDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if breakUIMode != .live { return Self.syntheticPirateFaceLookup(mode: breakUIMode) }
        #endif
        return pirateFaceState.lookup
    }
    private var hasActiveTransfers: Bool {
        !checking.isEmpty
            || !startingPirateFaceRepos.isEmpty
            || !startingSeedIDs.isEmpty
            || (status?.liveTransfers ?? []).contains { Self.livePhases.contains($0.phase) }
    }

    private func quantFitLabel(bytes: UInt64) -> String {
        guard bytes > 0 else { return "" }
        let ramBytes = Double(max(MacHardwareProfile.current.memoryGiB, 1)) * 1_073_741_824.0
        return Double(bytes) * 1.25 <= ramBytes ? " · Fits Mac" : " · Exceeds RAM"
    }

    private func openFaceQuantOptions(in files: [OpenFaceBrowseDTO.File]) -> [SwarmQuantOption] {
        SwarmClientLogic.groupGGUFQuantOptions(files.map { SwarmQuantFileInput(path: $0.path, sizeBytes: $0.size) })
    }

    private func pirateFaceQuantOptions(in files: [PirateFaceLookupDTO.FileRef]) -> [SwarmQuantOption] {
        SwarmClientLogic.groupGGUFQuantOptions(files.map { SwarmQuantFileInput(path: $0.path, sizeBytes: 0) })
    }

    private func isHexSha256(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count == 64 else { return false }
        return trimmed.utf8.allSatisfy { b in
            (b >= 48 && b <= 57) || (b >= 65 && b <= 70) || (b >= 97 && b <= 102)
        }
    }

    private func isPirateFaceInProgress(repoId: String, infohash: String) -> Bool {
        if startingPirateFaceRepos.contains(repoId) {
            return true
        }
        if !infohash.isEmpty && inProgress(infohash) {
            return true
        }
        return (activeStatus?.liveTransfers ?? []).contains {
            $0.repoId == repoId && $0.kind != "seed" && Self.downloadActivePhases.contains($0.phase)
        }
    }

    private func fmtBytes(_ b: UInt64) -> String { CloakByteFormat.string(b) }
    private func plural(_ n: UInt64, _ s: String, _ p: String) -> String { "\(n.formatted()) \(n == 1 ? s : p)" }
    private func pluralInt(_ n: Int, _ s: String, _ p: String) -> String { "\(n.formatted()) \(n == 1 ? s : p)" }
    private func friendlyKind(_ kind: String) -> String {
        switch kind { case "download-https": "HTTPS"; case "download-p2p": "P2P · No-Upload"; case "seed": "P2P upload · read-only copy"; default: kind }
    }
    private func phaseLabel(_ t: ModelShareStatusDTO.Transfer) -> (String, Tone) {
        switch t.phase {
        case "verifying": return ("Verifying SHA-256…", .working)
        case "stopping": return ("Stopping…", .attention)
        case "completed": return (t.kind == "seed" ? "Completed" : "Verified", .ready)
        case "failed", "stopped": return (t.phase.capitalized, .off)
        default: return (t.phase.capitalized, .working)
        }
    }

    private var peerIssue: String? {
        if !p2pModeAllowed { return "P2P requires All modes." }
        if activeStatus?.posture.sandboxEnforced != true || activeStatus?.workerBinaryAvailable != true {
            return "P2P requires the confined transfer helper."
        }
        return nil
    }

    private func inProgress(_ hash: String) -> Bool {
        checking.values.contains { $0.infohashV1 == hash } || (activeStatus?.liveTransfers ?? []).contains {
            $0.infohashV1 == hash && $0.kind != "seed" && Self.downloadActivePhases.contains($0.phase)
        }
    }

    private func isSeedActive(_ installId: String) -> Bool {
        startingSeedIDs.contains(installId) || (activeStatus?.liveTransfers ?? []).contains {
            $0.kind == "seed" && $0.installId == installId && Self.livePhases.contains($0.phase)
        }
    }

    private func upsertLiveTransfer(_ transfer: ModelShareStatusDTO.Transfer) {
        guard var current = status else { return }
        var list = current.liveTransfers ?? []
        list.removeAll { $0.id == transfer.id }
        list.insert(transfer, at: 0)
        current.liveTransfers = list
        status = current
        dismissed.remove(transfer.id)
    }

    @ViewBuilder
    private func chatMatch(_ item: OpenFaceBrowseDTO.Item) -> some View {
        if let match = chatDownloads.first(where: { item.containsChatFiles($0.model.files) }) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Matches \(match.model.label) · \(match.model.engine.rawValue) · \(fmtBytes(UInt64(match.total))) on disk · \(fmtBytes(match.model.memory)) model memory")
                if !match.fits { Text("This Mac does not meet the model requirements.") }
                else if match.state != .installed { Text("Install in Local Models to reuse matching files.") }
                else if settings.externalLocalSelection == nil && settings.answerModel == match.model.name {
                    StatusPill("Selected for chat", .ready)
                } else if verifyingChat == item.id {
                    TMFlowLayout(spacing: 6) {
                        ProgressView("Verifying SHA-256…").controlSize(.small)
                        Button("Cancel") { verifyingChat = nil }.fixedSize()
                    }.task {
                        let previous = settings.answerModel, external = settings.externalLocalSelection
                        let verified = (try? await match.installedFilesMatchPins()) == true
                        if verifyingChat == item.id {
                            verifyingChat = nil
                            if !Task.isCancelled {
                                if !verified { failedChat = item.id }
                                else if match.state == .installed && settings.answerModel == previous && settings.externalLocalSelection == external {
                                    settings.selectExternalLocal(nil)
                                    settings.answerModel = match.model.name
                                }
                            }
                        }
                    }
                } else {
                    if failedChat == item.id { Text("Local files failed verification. Repair the model in Local Models.") }
                    Button(failedChat == item.id ? "Retry verification" : "Use for Chat") {
                        failedChat = nil
                        verifyingChat = item.id
                    }.fixedSize().help("Verify and select the installed copy. This does not download the archive.")
                }
            }.font(.caption).controlSize(.small).fixedSize(horizontal: false, vertical: true)
        } else {
            Text("Archive only · No matching built-in chat model").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder
    private func openFaceSourceLinks(_ choice: OpenFaceSelection) -> some View {
        if let url = choice.archiveURL { DownloadSourceLink(url: url) }
        if let url = choice.torrentURL { DownloadSourceLink(url: url) }
    }

    @ViewBuilder
    private func orgTrustBadges(isOfficial: Bool?, typosquatOf: String?) -> some View {
        if isOfficial == true {
            StatusPill("Official Org", .ready).fixedSize()
                .help("Published under an official upstream organization allowlisted in OpenFace v0.4.0.")
        }
        if let target = typosquatOf?.trimmingCharacters(in: .whitespacesAndNewlines), !target.isEmpty {
            StatusPill("Caution: Looks like \(target)", .attention).fixedSize()
                .help("Organization name closely resembles official org \(target). Verify the publisher before downloading or running.")
        }
    }

    @ViewBuilder
    private func openFaceItemRow(_ item: OpenFaceBrowseDTO.Item) -> some View {
        let active = inProgress(item.infohashV1)
        let peerReason = item.locallyVerifiedWitnesses == 0 ? "P2P requires an approved OpenFace signature." : peerIssue
        let extraFmts = max(0, item.formats.count - 4)
        let cleanHealth = item.health.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanLicense = item.license?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let pyFiles = item.pythonWarningFiles ?? []
        let hasPy = item.hasPythonCode == true || !pyFiles.isEmpty
        let witnessLabels = (item.verifiedWitnessLabels ?? []).filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        let quantOptions = openFaceQuantOptions(in: item.files ?? [])
        let selectedQuant = selectedQuantByItem[item.id] ?? ""
        let includePatterns = SwarmClientLogic.includePatterns(forSelectedOptionID: selectedQuant, in: quantOptions)
        VStack(alignment: .leading, spacing: 5) {
            Text(verbatim: item.repoId).font(.caption.weight(.semibold))
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            if item.issue == nil && quantOptions.count >= 2 {
                Picker("Quant", selection: Binding(
                    get: { selectedQuantByItem[item.id] ?? "" },
                    set: { selectedQuantByItem[item.id] = $0 }
                )) {
                    Text(verbatim: "All files (\(fmtBytes(item.totalSizeBytes)))").tag("")
                    ForEach(quantOptions) { opt in
                        Text(verbatim: "\(opt.displayName) · \(fmtBytes(opt.totalBytes))\(quantFitLabel(bytes: opt.totalBytes))").tag(opt.id)
                    }
                }
                .controlSize(.small)
                .font(.caption)
                .accessibilityLabel("Select quantization for \(item.repoId)")
            }
            TMFlowLayout(spacing: 6) {
                Text(fmtBytes(item.totalSizeBytes)).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                if item.issue == nil, let choice = item.selection {
                    Button("HTTPS") {
                        startDownload(choice, includePatterns: includePatterns, useP2P: false)
                    }.controlSize(.small).fixedSize().disabled(active || !httpsModeAllowed)
                        .accessibilityLabel("Download \(item.repoId) at \(choice.revision) over HTTPS")
                    Button("P2P") {
                        pendingP2PIncludePatterns = includePatterns
                        pendingP2PItem = choice
                    }.controlSize(.small).fixedSize().disabled(active || peerReason != nil)
                        .accessibilityLabel("Review P2P download for \(item.repoId) at \(choice.revision)")
                }
            }
            if let choice = item.selection {
                Text(verbatim: "\(choice.title) · \(choice.revision)").font(.caption.monospaced()).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let reason = item.issue {
                Text(verbatim: reason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else if let choice = item.selection {
                openFaceSourceLinks(choice)
                if active { Text("A transfer for these files is in progress.").font(.caption).fixedSize(horizontal: false, vertical: true) }
                else if let peerReason { Text(verbatim: peerReason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                chatMatch(item)
                let allFiles = item.files ?? []
                let shownFiles = Array(allFiles.prefix(25))
                DisclosureGroup(pluralInt(item.fileCount, "file", "files")) {
                    LazyVStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(shownFiles.enumerated()), id: \.offset) { _, file in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: "\(file.path) · \(plural(file.size, "byte", "bytes"))").textSelection(.enabled)
                                if let url = URL(string: file.url) { DownloadSourceLink(url: url) }
                                Text(verbatim: "SHA-256 \(file.sha256)").font(.caption2.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                            }
                        }
                        if allFiles.count > shownFiles.count {
                            Text("+\((allFiles.count - shownFiles.count).formatted()) more files in verified torrent manifest")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                    }.fixedSize(horizontal: false, vertical: true)
                }.font(.caption)
            }
            TMFlowLayout(spacing: 6) {
                orgTrustBadges(isOfficial: item.isOfficialOrg, typosquatOf: item.typosquatOf)
                if cleanHealth.isEmpty { Text("Availability unknown").font(.caption2).foregroundStyle(.secondary).fixedSize() }
                else { StatusPill(cleanHealth.capitalized, cleanHealth.lowercased() == "endangered" ? .attention : .ready).fixedSize() }
                if !item.pickleWarningFiles.isEmpty { StatusPill("Caution: Pickle (\(item.pickleWarningFiles.count.formatted()))", .attention).fixedSize() }
                if hasPy {
                    StatusPill("Caution: Python code (\(max(1, pyFiles.count).formatted()))", .attention).fixedSize()
                        .help(pyFiles.isEmpty ? "Repository includes Python files (trust_remote_code risk)." : pyFiles.prefix(6).joined(separator: "\n"))
                }
                Text(verbatim: "License: \(cleanLicense.isEmpty ? "Unspecified (download-only)" : cleanLicense)")
                    .font(.caption2).foregroundStyle(item.seedingEligible ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: SwarmClientLogic.seederClarityLabel(item.seederCount)).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                Group {
                    if item.locallyVerifiedWitnesses > 0 {
                        Text(verbatim: pluralInt(item.locallyVerifiedWitnesses, "approved witness", "approved witnesses"))
                            .help(witnessLabels.isEmpty ? "Verified locally against Cloak's approved OpenFace Ed25519 keys." : "Approved witnesses: \(witnessLabels.joined(separator: ", "))")
                    } else if (item.validSignatureCount ?? 0) > 0 {
                        Text("Valid signature · Unapproved signer")
                    } else {
                        Text("No verified signature")
                    }
                }
                .font(.caption2.monospacedDigit()).foregroundStyle(item.locallyVerifiedWitnesses > 0 ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                .fixedSize(horizontal: false, vertical: true)
                if !item.formats.isEmpty {
                    Text(verbatim: item.formats.prefix(4).joined(separator: ", ") + (extraFmts > 0 ? " +\(extraFmts.formatted())" : ""))
                        .font(.caption2.monospaced()).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
                }
            }
        }.padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
    }

    @ViewBuilder
    private var devFixtureBar: some View {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        VStack(alignment: .leading, spacing: 4) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    Text("Dev UI Test:").font(.caption2.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                    Picker("Fixture", selection: $breakUIMode) {
                        ForEach(BreakUIFixtureMode.allCases) { Text($0.rawValue).tag($0) }
                    }.pickerStyle(.segmented).labelsHidden().controlSize(.mini)
                }
                HStack(spacing: 6) {
                    Text("Dev UI Test:").font(.caption2.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                    Picker("Fixture", selection: $breakUIMode) {
                        ForEach(BreakUIFixtureMode.allCases) { Text($0.rawValue).tag($0) }
                    }.pickerStyle(.menu).labelsHidden().controlSize(.small)
                    Spacer(minLength: 0)
                }
            }
        }.padding(6).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
        #endif
    }

    @ViewBuilder
    private var postureAndSpotlightBlock: some View {
        devFixtureBar
        if let st = activeStatus {
            VStack(alignment: .leading, spacing: 6) {
                TMFlowLayout(spacing: 6) {
                    StatusPill(st.posture.sandboxEnforced && st.workerBinaryAvailable == true ? "P2P helper available" : "P2P helper unavailable", st.posture.sandboxEnforced && st.workerBinaryAvailable == true ? .ready : .off).fixedSize()
                    StatusPill("\(st.capabilities.engineName) \(st.capabilities.engineVersion)", .off).fixedSize()
                    if st.capabilities.hybridV1V2Interop == true { StatusPill("BEP-52 Hybrid v1+v2", .off).fixedSize() }
                    if let live = st.liveTransfers, live.contains(where: { Self.stoppablePhases.contains($0.phase) }) {
                        Button(stoppingAll ? "Stopping…" : "Stop All") { stopTransfer(id: nil) }
                            .controlSize(.mini).fixedSize().tint(.red).disabled(stoppingAll)
                    }
                }
                if let warn = st.fsProbe?.warning, !warn.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Label {
                        Text(verbatim: warn)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill")
                    }
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
                Text("HTTPS gets files from the listed Hugging Face revision. P2P exposes your IP to peers and trackers and requires separate consent. Seeding stays off until you choose to share.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        } else {
            Text("Loading confined transfer worker posture…").font(.caption).foregroundStyle(.secondary)
        }
        if standalonePage {
            pirateFaceSpotlightBlock
        }
    }

    @ViewBuilder
    private var pirateFaceSpotlightBlock: some View {
        VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 6) {
                Label("Swarm Spotlight & Seeding Campaigns", systemImage: "flame.fill")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tint)
                StatusPill("OpenFace + Pirate Face", .ready).fixedSize()
                if effectiveControlPlaneTor {
                    StatusPill(torSocketAvailable ? "Tor Control Plane" : "Tor Stopped", torSocketAvailable ? .ready : .attention).fixedSize()
                }
            }
            Text("Rescue endangered open-weight models (<3 seeders) or rally live Pirate Face Spotlight swarms toward 100 → 1,000+ seeders. Cloak verifies every SHA-256 inside OS confinement with uploads disabled during download.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            TMFlowLayout(spacing: 6) {
                Button(pirateFaceLoading ? "Loading Spotlight…" : "Load Live Spotlight") {
                    loadPirateFaceHome()
                }
                .controlSize(.small)
                .fixedSize()
                .disabled(pirateFaceLoading || !canQueryControlPlane)
                Button("Browse Endangered (<3)") {
                    applyBrowsePreset(health: "endangered", safeOnly: true)
                }
                .controlSize(.small)
                .fixedSize()
                .disabled(!canBrowseCatalog)
                Button("Browse All Verified Swarms") {
                    applyBrowsePreset(health: "all", safeOnly: nil)
                }
                .controlSize(.small)
                .fixedSize()
                .disabled(!canBrowseCatalog)
            }
            if effectiveControlPlaneTor && !settings.offlineSessionEnforced {
                if !torControlPlaneAllowed {
                    Text("Tor catalog routing is disabled in Local-only mode. Switch to Anon Net or All modes for Tor, or switch to openface.co / Local Snapshot.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } else if !torSocketAvailable {
                    InlineStartTorBanner(
                        message: "Start Tor to load live Spotlight campaigns or .onion catalog mirrors over Tor.",
                        settings: settings
                    )
                }
            }
            if let pfErr = pirateFaceError ?? pirateFaceState.lastError {
                Text(verbatim: pfErr)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let pf = activePirateFaceHome {
                if !pf.spotlights.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(pf.spotlights.prefix(4)) { sp in
                            let cleanLic = sp.license?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                            VStack(alignment: .leading, spacing: 4) {
                                Text(verbatim: sp.repoId)
                                    .font(.caption.weight(.semibold))
                                    .fixedSize(horizontal: false, vertical: true)
                                    .textSelection(.enabled)
                                ProgressView(value: Double(sp.progressPct), total: 100.0)
                                    .controlSize(.mini)
                                TMFlowLayout(spacing: 6) {
                                    orgTrustBadges(isOfficial: sp.isOfficialOrg, typosquatOf: sp.typosquatOf)
                                    Text(verbatim: "\(sp.seeders.formatted()) / \(sp.targetSeeders.formatted()) seeders (\(sp.progressPct)%)")
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                        .fixedSize()
                                    if sp.sizeBytes > 0 {
                                        Text(verbatim: fmtBytes(sp.sizeBytes))
                                            .font(.caption2.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                            .fixedSize()
                                    }
                                    StatusPill(
                                        sp.openfaceWitnessVerified ? "OpenFace Witnessed" : "Pirate Face · SHA-256",
                                        sp.openfaceWitnessVerified ? .ready : .off
                                    ).fixedSize()
                                    Text(verbatim: cleanLic.isEmpty ? "License unspecified" : cleanLic)
                                        .font(.caption2)
                                        .foregroundStyle(sp.seedingEligible ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                                        .fixedSize()
                                    Button("Inspect Quants") {
                                        inspectPirateFaceRepo(repoId: sp.repoId, quant: nil, licenseHint: sp.license)
                                    }
                                    .controlSize(.mini)
                                    .fixedSize()
                                    .disabled(pirateFaceState.isLoading || !canQueryControlPlane)
                                }
                            }
                            .padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                        }
                    }
                }
                if !pf.needsSeeders.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Needs Seeders (Community Requests)")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.secondary)
                        TMFlowLayout(spacing: 6) {
                            ForEach(pf.needsSeeders.prefix(6)) { item in
                                Button {
                                    inspectPirateFaceRepo(repoId: item.repoId, quant: nil, licenseHint: nil)
                                } label: {
                                    Text(verbatim: "\(item.repoId) · \(item.requestCount.formatted())")
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                }
                                .controlSize(.mini)
                                .disabled(pirateFaceState.isLoading || !canQueryControlPlane)
                            }
                        }
                    }
                }
                Text(verbatim: pf.note)
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if pirateFaceState.isLoading {
                ProgressView("Inspecting Pirate Face quants…").controlSize(.small)
            }
            if let pfLookup = activePirateFaceLookup {
                pirateFaceLookupCard(pfLookup)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder
    private func pirateFaceLookupCard(_ lookup: PirateFaceLookupDTO) -> some View {
        let quantOptions = pirateFaceQuantOptions(in: lookup.files)
        let cleanLic = (lookup.license ?? pirateFaceState.licenseHint ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let includePatterns = SwarmClientLogic.includePatterns(forSelectedOptionID: pirateFaceState.selectedOptionID, in: quantOptions)
        let downloadPin = SwarmPirateFaceDownloadPin(
            repoId: lookup.repoId,
            expectedRevision: lookup.revision,
            expectedInfohash: lookup.infohash,
            expectedManifestFingerprint: lookup.manifestFingerprint,
            quant: lookup.activeQuant,
            includePatterns: includePatterns,
            licenseHint: lookup.license ?? pirateFaceState.licenseHint
        )
        let active = isPirateFaceInProgress(repoId: lookup.repoId, infohash: lookup.infohash)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 6) {
                Text(verbatim: lookup.repoId)
                    .font(.caption.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Spacer(minLength: 4)
                Button("Close") {
                    pirateFaceState.close()
                }
                .buttonStyle(.borderless)
                .font(.caption2)
                .fixedSize()
            }
            Text(verbatim: "rev \(String(lookup.revision.prefix(12))) · \(plural(lookup.seeders, "seeder", "seeders")) · \(plural(lookup.leechers, "leecher", "leechers")) · \(pluralInt(lookup.files.count, "file", "files"))")
                .font(.caption2.monospaced())
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            TMFlowLayout(spacing: 6) {
                orgTrustBadges(isOfficial: lookup.isOfficialOrg, typosquatOf: lookup.typosquatOf)
                StatusPill(
                    lookup.openfaceWitnessVerified ? "OpenFace Witnessed" : "Pirate Face · SHA-256 Verified",
                    lookup.openfaceWitnessVerified ? .ready : .off
                ).fixedSize()
                if !lookup.pickleWarningFiles.isEmpty {
                    StatusPill("Caution: Pickle (\(lookup.pickleWarningFiles.count.formatted()))", .attention).fixedSize()
                }
                if lookup.hasPythonCode {
                    StatusPill("Caution: Python code (\(max(1, lookup.pythonWarningFiles.count).formatted()))", .attention).fixedSize()
                }
                Text(verbatim: "License: \(cleanLic.isEmpty ? "Unspecified (download-only)" : cleanLic)")
                    .font(.caption2)
                    .foregroundStyle(lookup.seedingEligible ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if lookup.quants.count > 1 {
                let effectiveQuantBinding = Binding<String>(
                    get: {
                        if !pirateFaceState.selectedQuantID.isEmpty && lookup.quants.contains(where: { $0.quantId == pirateFaceState.selectedQuantID }) {
                            return pirateFaceState.selectedQuantID
                        }
                        return lookup.activeQuant ?? lookup.quants.first?.quantId ?? ""
                    },
                    set: { pirateFaceState.selectedQuantID = $0 }
                )
                HStack(spacing: 6) {
                    Picker("Quant set", selection: effectiveQuantBinding) {
                        ForEach(lookup.quants) { q in
                            Text(verbatim: "\(q.label) (\(q.quantId))").tag(q.quantId)
                        }
                    }
                    .controlSize(.small)
                    .font(.caption)
                    Button("Load Quant") {
                        let chosen = effectiveQuantBinding.wrappedValue
                        inspectPirateFaceRepo(
                            repoId: lookup.repoId,
                            quant: chosen.isEmpty ? nil : chosen,
                            licenseHint: lookup.license ?? pirateFaceState.licenseHint
                        )
                    }
                    .controlSize(.mini)
                    .fixedSize()
                    .disabled(pirateFaceState.isLoading || !canQueryControlPlane)
                }
            }
            if quantOptions.count >= 2 {
                Picker("Select GGUF quant", selection: $pirateFaceState.selectedOptionID) {
                    Text(verbatim: "All files (\(lookup.files.count.formatted()))").tag("")
                    ForEach(quantOptions) { opt in
                        Text(verbatim: opt.displayName).tag(opt.id)
                    }
                }
                .controlSize(.small)
                .font(.caption)
            }
            TMFlowLayout(spacing: 6) {
                if lookup.hfBacked {
                    Button("HTTPS") {
                        startPirateFaceDownload(pin: downloadPin, useP2P: false)
                    }
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(active || !httpsModeAllowed)
                }
                Button("P2P") {
                    pirateFaceState.pendingP2P = downloadPin
                }
                .controlSize(.small)
                .fixedSize()
                .disabled(active || peerIssue != nil)
                if let peerReason = peerIssue {
                    Text(verbatim: peerReason)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Text(verbatim: lookup.note)
                .font(.caption2)
                .foregroundStyle(.tertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
    }

    @ViewBuilder
    private var openFaceBrowserBlock: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !standalonePage { Text("OpenFace").font(.caption.weight(.semibold)) }
            HStack(spacing: 6) {
                TextField("Search OpenFace", text: $searchQuery, prompt: Text(offlineSnapshotOnly ? "Search local verified snapshot (zero egress)" : "Search models"))
                    .labelsHidden().textFieldStyle(.roundedBorder).font(.caption).multilineTextAlignment(.leading)
                    .onSubmit { if canBrowseCatalog && !browseState.isLoadingInitial { browseOpenFace(append: false) } }
                Button(browseState.isLoadingInitial ? "Loading…" : (offlineSnapshotOnly ? "Search Local" : "Browse")) { browseOpenFace(append: false) }
                    .controlSize(.small).fixedSize().disabled(browseState.isLoadingInitial || !canBrowseCatalog)
            }
            TMFlowLayout(spacing: 8) {
                Picker("Swarm health", selection: $healthFilter) {
                    Text("All health").tag("all"); Text("Endangered").tag("endangered"); Text("Vulnerable").tag("vulnerable")
                }.labelsHidden().controlSize(.small).fixedSize()
                Toggle("Hide pickle & Python code", isOn: $safeOnly).toggleStyle(.checkbox).controlSize(.small).fixedSize()
                    .help("Hide repositories with legacy Python pickle files (.bin/.pt/.pkl/.ckpt) or executable Python code (.py)")
                Toggle("Official orgs only", isOn: $officialOnly).toggleStyle(.checkbox).controlSize(.small).fixedSize()
                    .help("Filter to verified upstream model organizations (Qwen, Meta, DeepSeek, Mistral, Google, Hugging Face, etc.)")
            }
            TMFlowLayout(spacing: 6) {
                Button("openface.co") {
                    mirrorURL = "https://openface.co"
                    offlineSnapshotOnly = false
                    if settings.securityProfile != .anonCloud {
                        useTorControlPlane = false
                    }
                }.controlSize(.mini).fixedSize()
                Button("Tor .onion") {
                    mirrorURL = Self.openFaceOnionURL
                    useTorControlPlane = true
                    offlineSnapshotOnly = false
                }.controlSize(.mini).fixedSize()
                Button("Local Snapshot") {
                    offlineSnapshotOnly = true
                }.controlSize(.mini).fixedSize()
                Toggle("Route via Tor", isOn: $useTorControlPlane)
                    .toggleStyle(.checkbox)
                    .controlSize(.small)
                    .fixedSize()
                    .help("Route OpenFace catalog and snapshot fetches through Cloak Tor (socks5h://). BitTorrent P2P never routes over Tor.")
                Button(snapshotSyncing ? "Syncing…" : "Sync Snapshot") {
                    syncOpenFaceSnapshot(forceRefresh: true, offlineOnly: false)
                }
                .controlSize(.mini)
                .fixedSize()
                .disabled(snapshotSyncing || !canQueryControlPlane)
                .help("Download or revalidate OpenFace's gzipped Ed25519-verified catalog snapshot for zero-query-leak offline search.")
            }
            if let snap = activeSnapshotInfo {
                let tags = [
                    "\(snap.verifiedEntries.formatted()) verified",
                    snap.rejectedEntries > 0 ? "\(snap.rejectedEntries.formatted()) rejected" : nil,
                    snap.notModified ? "Up to date (304)" : nil,
                    snap.staleFallback ? "Stale cache fallback" : nil,
                    snap.viaTor ? "via Tor" : nil,
                ].compactMap { $0 }.joined(separator: " · ")
                Text(verbatim: "Local snapshot: \(tags)")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !offlineSnapshotOnly {
                HStack(spacing: 6) {
                    Text("Mirror:").font(.caption2).foregroundStyle(.secondary).fixedSize()
                    TextField("Mirror", text: $mirrorURL, prompt: Text("https://openface.co"))
                        .labelsHidden().textFieldStyle(.roundedBorder).font(.caption2.monospaced()).multilineTextAlignment(.leading)
                        .onSubmit { if canBrowseCatalog && !browseState.isLoadingInitial { browseOpenFace(append: false) } }
                    if mirrorURL.trimmingCharacters(in: .whitespacesAndNewlines) != "https://openface.co" {
                        Button("Reset") {
                            mirrorURL = "https://openface.co"
                            if settings.securityProfile != .anonCloud {
                                useTorControlPlane = false
                            }
                        }.controlSize(.mini).fixedSize()
                    }
                }
            }
            if !canBrowseCatalog {
                if settings.offlineSessionEnforced {
                    Text("Strict Offline Session is active. Click Local Snapshot above to search your cached Ed25519-verified catalog with zero network egress.")
                        .font(.caption).fixedSize(horizontal: false, vertical: true)
                } else if effectiveControlPlaneTor && !torControlPlaneAllowed {
                    Text("Tor catalog routing is disabled in Local-only mode. Switch to Anon Net or All modes for Tor, or switch to openface.co / Local Snapshot.")
                        .font(.caption).fixedSize(horizontal: false, vertical: true)
                } else if effectiveControlPlaneTor && !torSocketAvailable {
                    InlineStartTorBanner(
                        message: "Start Tor to query .onion or Tor-routed catalog mirrors, or switch to Local Snapshot.",
                        settings: settings
                    )
                } else {
                    Text("Browsing and downloads require Local-only or All modes with Offline off, or Tor / Local Snapshot.")
                        .font(.caption).fixedSize(horizontal: false, vertical: true)
                }
            }
            if let res = activeBrowse {
                if let s = res.stats {
                    Text("Mirror reports \(plural(s.verified_repos, "indexed repo", "indexed repos")) · \(plural(s.active_swarm_seeders, "active seeder", "active seeders")) · \(s.endangered_count.formatted()) endangered (0–2 seeders)")
                        .font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                if res.items.isEmpty {
                    let hint = (safeOnly || officialOnly || healthFilter != "all") ? " Try turning off Official orgs only, showing pickle/Python files, or switching health to All." : ""
                    let q = searchQuery.trimmingCharacters(in: .whitespaces)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(verbatim: "No listings on this page matched\(q.isEmpty ? "" : " \"\(q)\"").\(hint)")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        if isLiveFixtureMode && browseState.hasMoreBackendPages {
                            Button(browseState.isLoadingMore ? "Loading next page…" : "Load next page") {
                                browseOpenFace(append: true)
                            }
                            .buttonStyle(.borderless)
                            .font(.caption2)
                            .fixedSize()
                            .disabled(browseState.isBusy || !canBrowseCatalog)
                        }
                    }
                    .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                } else {
                    let shown = isLiveFixtureMode ? browseState.visibleCount : min(browseState.visibleLimit, res.items.count)
                    let summaryText: String = if isLiveFixtureMode {
                        browseState.paginationSummaryText
                    } else if res.total > UInt64(res.items.count) {
                        "Showing \(shown.formatted()) of \(res.items.count.formatted()) loaded (\(res.total.formatted()) total matches)"
                    } else {
                        "Showing \(shown.formatted()) of \(res.items.count.formatted()) \(res.items.count == 1 ? "match" : "matches")"
                    }
                    ForEach(res.items.prefix(shown)) { item in openFaceItemRow(item) }
                    TMFlowLayout(spacing: 8) {
                        Text(verbatim: summaryText)
                            .font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                        if res.items.count > shown {
                            Button("Show more") { browseState.visibleLimit += SwarmBrowseState<OpenFaceBrowseDTO.Item>.visibleStep }
                                .buttonStyle(.borderless).font(.caption2).fixedSize()
                        } else if isLiveFixtureMode && browseState.hasMoreBackendPages {
                            Button(browseState.isLoadingMore ? "Loading more…" : "Load more") { browseOpenFace(append: true) }
                                .buttonStyle(.borderless).font(.caption2).fixedSize()
                                .disabled(browseState.isBusy || !canBrowseCatalog)
                        }
                        if browseState.visibleLimit > 8 && res.items.count > 8 {
                            Button("Show less") { browseState.visibleLimit = 8 }.buttonStyle(.borderless).font(.caption2).fixedSize()
                        }
                    }
                }
                Text(verbatim: res.note).font(.caption2).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder
    private var activeAndCommittedBlock: some View {
        let transfers = (activeStatus?.liveTransfers ?? []).filter { !dismissed.contains($0.id) }
        let waiting = checking.values.filter { choice in
            !transfers.contains { ($0.phase == "checking" || $0.phase == "starting") && $0.selection?.id == choice.id }
        }
        ForEach(waiting.sorted { $0.id < $1.id }) { choice in
            VStack(alignment: .leading, spacing: 4) {
                ProgressView { Text(verbatim: "Checking files for \(choice.repoId)…") }.controlSize(.small)
                openFaceSourceLinks(choice)
            }
        }
        if !transfers.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                if !standalonePage { Text("Transfers").font(.caption.weight(.semibold)) }
                ForEach(transfers) { t in
                    let isLive = Self.livePhases.contains(t.phase)
                    let canStop = Self.stoppablePhases.contains(t.phase)
                    let isStopping = t.phase == "stopping" || stoppingIDs.contains(t.id) || (stoppingAll && canStop)
                    let (badgeText, badgeTone) = phaseLabel(t)
                    let pct = t.totalBytes > 0 ? min(1.0, max(0.0, Double(t.downloadedBytes) / Double(t.totalBytes))) : 0.0
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: t.repoId).font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                        if t.kind == "seed", let id = t.installId, id != t.repoId {
                            Text(verbatim: id).font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        TMFlowLayout(spacing: 6) {
                            Text(friendlyKind(t.kind)).font(.caption2).foregroundStyle(.secondary).fixedSize()
                            StatusPill(badgeText, badgeTone).fixedSize()
                            if isStopping {
                                Button("Stopping…") {}.controlSize(.mini).fixedSize().disabled(true)
                            } else if canStop {
                                Button("Stop") { stopTransfer(id: t.id) }.controlSize(.mini).fixedSize()
                            } else if !isLive {
                                Button("Dismiss") { dismissed.insert(t.id) }.controlSize(.mini).fixedSize()
                            }
                        }
                        if let choice = t.selection {
                            let retryPatterns = SwarmClientLogic.retryIncludePatterns(from: t.includePatterns)
                            Text(verbatim: "\(choice.title) · \(choice.revision)").font(.caption.monospaced()).textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                            if !retryPatterns.isEmpty {
                                Text(verbatim: "Quant filter: \(retryPatterns.joined(separator: ", "))")
                                    .font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                            openFaceSourceLinks(choice)
                            if t.phase == "checking" || t.phase == "starting" { ProgressView("Checking the listing and torrent…").controlSize(.small) }
                            if t.phase == "failed" && httpsModeAllowed && !inProgress(choice.infohashV1) {
                                if t.kind == "download-https" {
                                    Button("Retry HTTPS") { startDownload(choice, includePatterns: retryPatterns, useP2P: false) }.controlSize(.small).fixedSize()
                                } else if peerIssue == nil {
                                    Button("Retry P2P") {
                                        pendingP2PIncludePatterns = retryPatterns
                                        pendingP2PItem = choice
                                    }.controlSize(.small).fixedSize()
                                }
                            }
                        } else {
                            let persistedPatterns = SwarmClientLogic.retryIncludePatterns(from: t.includePatterns)
                            if !persistedPatterns.isEmpty {
                                Text(verbatim: "Quant filter: \(persistedPatterns.joined(separator: ", "))")
                                    .font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        if t.kind != "seed" && t.totalBytes > 0 && (t.phase == "downloading" || t.phase == "verifying") {
                            ProgressView(value: pct).controlSize(.mini)
                        }
                        let downRate = t.downloadSpeedBps > 0 ? " · ↓\(fmtBytes(t.downloadSpeedBps))/s" : ""
                        let upRate = t.uploadSpeedBps > 0 ? " · ↑\(fmtBytes(t.uploadSpeedBps))/s" : ""
                        let bytes = t.kind == "seed" ? "\(fmtBytes(t.uploadedBytes)) uploaded\(upRate)" : "↓\(fmtBytes(t.downloadedBytes)) / \(fmtBytes(t.totalBytes)) · ↑\(fmtBytes(t.uploadedBytes))\(downRate)\(upRate)"
                        Text(verbatim: "\(bytes) · \(pluralInt(t.livePeers, "peer", "peers"))")
                            .font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        if let err = t.error, !err.isEmpty {
                            Text(verbatim: err).font(.caption2).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                        }
                    }.padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                }
            }
        }
        if let installs = activeStatus?.coordinator.installs, !installs.isEmpty {
            let canSeed = p2pModeAllowed && (activeStatus?.posture.sandboxEnforced ?? false) && (activeStatus?.workerBinaryAvailable == true)
            let blocks = activeStatus?.seedBlocks ?? [:]
            let sorted = Array(installs.values).sorted(by: { $0.installId < $1.installId })
            let shown = min(installsLimit, sorted.count)
            VStack(alignment: .leading, spacing: 6) {
                Text("Verified local bundles · \(sorted.count.formatted())").font(.caption.weight(.semibold))
                ForEach(sorted.prefix(shown)) { inst in
                    let lic = inst.licenseSpdx?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    let meta = [lic.isEmpty ? nil : lic, fmtBytes(inst.totalBytes)].compactMap { $0 }.joined(separator: " · ")
                    let blockReason = blocks[inst.installId]?.trimmingCharacters(in: .whitespacesAndNewlines)
                    let seedActive = isSeedActive(inst.installId)
                    let seedStarting = startingSeedIDs.contains(inst.installId)
                    let exportingHf = exportingHfInstallIDs.contains(inst.installId)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: inst.identity).font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: meta).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                            Button { NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: inst.runtimeViewDir) } label: {
                                Label("Reveal", systemImage: "folder")
                            }.buttonStyle(.borderless).controlSize(.mini).fixedSize().help("Reveal verified runtime folder in Finder")
                            Button(exportingHf ? "Exporting…" : "Export to HF Cache") {
                                exportInstallToHfCache(installID: inst.installId)
                            }
                            .controlSize(.mini).fixedSize().disabled(exportingHf || !isLiveFixtureMode)
                            .help("Export verified files into your Hugging Face cache (~/.cache/huggingface/hub) using zero-extra-space APFS clones so vllm, transformers, and mlx work offline.")
                            Button(seedStarting ? "Starting…" : (seedActive ? "Seeding" : "Seed (1 MiB/s)")) { pendingSeed = inst }
                                .controlSize(.mini).fixedSize().disabled(!canSeed || seedActive || (blockReason != nil && !blockReason!.isEmpty))
                                .accessibilityLabel("Seed \(inst.identity) at up to 1 MiB/s")
                        }
                        if let blockReason, !blockReason.isEmpty {
                            Text(verbatim: blockReason).font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                        }
                    }.padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                }
                PagedListFooter(total: sorted.count, visible: $installsLimit, step: 12, noun: "bundles", style: .borderless)
            }
        }
    }

    @ViewBuilder
    private var crossSeedBlock: some View {
        DisclosureGroup("Cross-Seed Local Weights (Zero-Copy APFS)", isExpanded: $crossSeedExpanded) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Scan opt-in local AI caches (Hugging Face, Ollama, LM Studio, llama.cpp, ComfyUI, ModelScope, or an external drive) by exact SHA-256 against your local OpenFace snapshot. Complete permissive-license matches stage into Cloak using isolated APFS copy-on-write clones (0 extra disk blocks, never linked to writable caches). Seeding stays OFF until you start it.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if activeSnapshotInfo == nil {
                    Text("Sync Local Snapshot above first so Cloak can match your local weights offline with zero network egress.")
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
                if crossSeedLoadingRoots {
                    ProgressView("Discovering local AI model folders…").controlSize(.small)
                } else if crossSeedRoots.isEmpty {
                    Text("No standard local AI cache folders found yet. Enter a custom folder path below or click Refresh Folders.")
                        .font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(crossSeedRoots) { root in
                            Toggle(isOn: Binding(
                                get: { crossSeedSelectedPaths.contains(root.path) },
                                set: { checked in
                                    if checked { crossSeedSelectedPaths.insert(root.path) }
                                    else { crossSeedSelectedPaths.remove(root.path) }
                                }
                            )) {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(verbatim: root.label).font(.caption.weight(.medium))
                                    Text(verbatim: root.path).font(.caption2.monospaced()).foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                            .toggleStyle(.checkbox).controlSize(.small)
                        }
                    }
                }
                HStack(spacing: 6) {
                    TextField("Extra folder", text: $crossSeedCustomDir, prompt: Text("Optional extra folder (e.g. /Volumes/Models)"))
                        .labelsHidden().textFieldStyle(.roundedBorder).font(.caption2.monospaced()).multilineTextAlignment(.leading)
                    Button("Refresh Folders") { loadCrossSeedRoots() }
                        .controlSize(.mini).fixedSize().disabled(crossSeedLoadingRoots || !isLiveFixtureMode)
                    Button(crossSeedScanning ? "Scanning…" : "Scan Selected (Offline)") { scanCrossSeedDirs() }
                        .controlSize(.mini).fixedSize()
                        .disabled(crossSeedScanning || !isLiveFixtureMode || effectiveCrossSeedDirs.isEmpty)
                }
                if let err = crossSeedError {
                    Text(verbatim: err).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                }
                if let res = crossSeedScanResult {
                    Text(verbatim: "Scanned \(pluralInt(res.stats.filesVisited, "file", "files")) · \(res.stats.filesHashed.formatted()) hashed · \(res.stats.cacheHits.formatted()) cached · \(pluralInt(res.stats.fullRepos, "complete match", "complete matches"))")
                        .font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if res.matches.isEmpty {
                        Text("No verified OpenFace model weights matched in the selected folders.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    } else {
                        ForEach(res.matches.prefix(15)) { m in
                            let ingesting = crossSeedIngestingV2.contains(m.infohashV2)
                            let cleanLic = m.license?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                            VStack(alignment: .leading, spacing: 4) {
                                Text(verbatim: m.repoId).font(.caption.weight(.semibold))
                                    .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                                TMFlowLayout(spacing: 6) {
                                    orgTrustBadges(isOfficial: m.isOfficialOrg, typosquatOf: m.typosquatOf)
                                    StatusPill(
                                        m.fullMatch ? "Complete (\(m.matchedFiles.count)/\(m.totalFiles))" : "Partial (\(m.matchedFiles.count)/\(m.totalFiles))",
                                        m.fullMatch ? .ready : .off
                                    ).fixedSize()
                                    Text(verbatim: "\(fmtBytes(m.matchedBytes)) · \(cleanLic.isEmpty ? "License unspecified" : cleanLic)")
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(m.seedingEligible ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                                        .fixedSize()
                                    if m.alreadyInstalled {
                                        StatusPill("In Cloak Bundles", .ready).fixedSize()
                                    } else if m.fullMatch && m.seedingEligible {
                                        Button(ingesting ? "Staging…" : "Stage CoW Copy") {
                                            ingestCrossSeedMatch(m)
                                        }
                                        .controlSize(.mini).fixedSize().disabled(ingesting || !isLiveFixtureMode)
                                        .help("Clone verified files into Cloak's isolated bundle store via APFS copy-on-write and verify exact SHA-256 & hybrid infohash.")
                                    } else if !m.fullMatch {
                                        Text("Partial match (complete repo required)").font(.caption2).foregroundStyle(.secondary)
                                    } else {
                                        Text(verbatim: m.seedingDenialReason ?? "Not eligible for seeding")
                                            .font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            }
                            .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                        }
                    }
                }
            }
            .padding(.top, 4)
        }
        .font(.caption.weight(.medium))
    }

    @ViewBuilder
    private var inspectAndLinksBlock: some View {
        if let msg = actionMessage { Text(verbatim: msg).font(.caption).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true) }
        if let err = actionError { Text(verbatim: err).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }

        HStack(spacing: 6) {
            TextField("", text: $inspectInput, prompt: Text("Inspect local .torrent, magnet: URI, or 64-char file SHA-256 (offline)"))
                .labelsHidden().textFieldStyle(.roundedBorder).font(.caption).multilineTextAlignment(.leading)
                .onSubmit { if !inspectInput.trimmingCharacters(in: .whitespaces).isEmpty { runOfflineInspect() } }
            Button("Inspect") { runOfflineInspect() }.controlSize(.small).fixedSize().disabled(inspectInput.trimmingCharacters(in: .whitespaces).isEmpty)
        }
        if let err = inspectError { Text(verbatim: err).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
        if let found = sha256FindResult {
            let banner = SwarmClientLogic.evaluateSha256Banner(
                openfaceHitCount: found.openfaceHits.count,
                piratefaceHitCount: found.piratefaceHits.count,
                statusRaw: found.piratefaceStatus,
                error: found.piratefaceError,
                canQueryControlPlane: canQueryControlPlane
            )
            VStack(alignment: .leading, spacing: 6) {
                ForEach(found.openfaceHits) { hit in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: "OpenFace Snapshot · \(hit.repoId) · \(hit.filePath)")
                            .font(.caption.weight(.medium))
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                        Text(verbatim: "rev \(String(hit.revision.prefix(12))) · \(fmtBytes(hit.sizeBytes)) · \(pluralInt(hit.locallyVerifiedWitnesses, "approved witness", "approved witnesses")) · \(hit.license ?? "Unspecified")")
                            .font(.caption2.monospaced())
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                ForEach(found.piratefaceHits) { hit in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: "Pirate Face · \(hit.repoId) · \(hit.path)")
                            .font(.caption.weight(.medium))
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                        if let rev = hit.revision, !rev.isEmpty {
                            Text(verbatim: "rev \(String(rev.prefix(12)))\(hit.infohash.map { " · ih \($0)" } ?? "")")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                switch banner {
                case .offlineNoLocalMatches(let canOnline):
                    Text("No matches in the local OpenFace snapshot (offline lookup, zero network egress). Sync Snapshot first for offline SHA-256 lookup.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if canOnline && !lastInspectedSha256.isEmpty {
                        Button(sha256OnlineLoading ? "Checking Pirate Face…" : "Search Pirate Face Online") {
                            runSha256Lookup(sha256: lastInspectedSha256, includePirateface: true)
                        }
                        .controlSize(.mini)
                        .fixedSize()
                        .disabled(sha256OnlineLoading)
                    }
                case .offlineWithLocalMatches(let canOnline):
                    if canOnline && !lastInspectedSha256.isEmpty {
                        Button(sha256OnlineLoading ? "Checking Pirate Face…" : "Also Search Pirate Face Online") {
                            runSha256Lookup(sha256: lastInspectedSha256, includePirateface: true)
                        }
                        .controlSize(.mini)
                        .fixedSize()
                        .disabled(sha256OnlineLoading)
                    }
                case .onlineCheckedNoMatches:
                    Text("No provenance matches found in the local OpenFace snapshot or Pirate Face.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                case .onlineMatchesFound:
                    EmptyView()
                case .pirateFaceUnavailable(let err, let canRetry):
                    Text(verbatim: "Pirate Face unavailable: \(err)")
                        .font(.caption)
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                    if canRetry && !lastInspectedSha256.isEmpty {
                        Button(sha256OnlineLoading ? "Retrying Pirate Face…" : "Retry Pirate Face") {
                            runSha256Lookup(sha256: lastInspectedSha256, includePirateface: true)
                        }
                        .controlSize(.mini)
                        .fixedSize()
                        .disabled(sha256OnlineLoading)
                    }
                case .pirateFacePolicyDenied(let err):
                    Text(verbatim: "Pirate Face online lookup blocked: \(err)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
        }
        if let res = activeInspect {
            VStack(alignment: .leading, spacing: 3) {
                if let t = res.torrent {
                    let byteCount = UInt64(t.totalBytesDecimal)
                    let sizeStr = byteCount.map { "\(fmtBytes($0)) (\(plural($0, "byte", "bytes")))" } ?? "\(t.totalBytesDecimal) B"
                    Text(verbatim: "\(t.name) · \(pluralInt(t.fileCount, "file", "files")) · \(sizeStr) · \(t.isHybridV2 == true ? "Hybrid v1+v2" : "BitTorrent v1") · Inspect Only")
                        .font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                    Text(verbatim: "infohash_v1: \(t.infohashV1)").font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    if let v2 = t.infohashV2 { Text(verbatim: "infohash_v2: \(v2)").font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled) }
                    if let p = t.pickleWarningFiles, !p.isEmpty {
                        let head = p.prefix(3).joined(separator: ", ")
                        let extra = p.count > 3 ? " +\((p.count - 3).formatted()) more" : ""
                        Text(verbatim: "Caution: contains \(pluralInt(p.count, "pickle file", "pickle files")) (\(head)\(extra))")
                            .font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true).help(p.joined(separator: "\n"))
                    }
                } else if let m = res.magnet {
                    Text(verbatim: "\(m.displayName ?? "Magnet URI") · \(m.isHybridV2 == true ? "Hybrid v1+v2" : "v1") · Inspect Only")
                        .font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                    Text(verbatim: "infohash_v1: \(m.infohashV1)").font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    if let v2 = m.infohashV2 { Text(verbatim: "infohash_v2: \(v2)").font(.caption2.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled) }
                    Text(verbatim: m.note).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }.padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
        }
        VStack(alignment: .leading, spacing: 2) {
            ForEach(["https://openface.co", "https://pirateface.co", "https://github.com/openface-ai/openface", "https://github.com/pirateface/pirateface_cli", "https://github.com/TheFreeIntelligenceCompany/modeltorrent", "https://github.com/ikatson/rqbit"], id: \.self) { raw in
                if let url = URL(string: raw) {
                    Button {
                        confirmExternalURL = url
                    } label: {
                        Text(verbatim: raw)
                            .font(.caption2.monospaced())
                            .foregroundStyle(.tint)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Open \(raw) in default browser")
                }
            }
        }
    }

    @ViewBuilder
    private var coreContent: some View {
        if standalonePage {
            Section { postureAndSpotlightBlock } header: { Text("Model Swarm") }
            Section { openFaceBrowserBlock } header: { Text("Browse Decentralized Hugging Face") }
            Section {
                if (activeStatus?.liveTransfers ?? []).filter({ !dismissed.contains($0.id) }).isEmpty
                    && checking.isEmpty
                    && (activeStatus?.coordinator.installs ?? [:]).isEmpty {
                    Text("No active transfers or verified local swarm bundles yet. Browse above, cross-seed existing local weights below, or inspect a local .torrent.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else {
                    activeAndCommittedBlock
                }
                crossSeedBlock
            } header: { Text("Transfers & Verified Local Bundles") }
            Section { inspectAndLinksBlock } header: { Text("Offline Inspect & Ecosystem") }
        } else {
            Section {
                DisclosureGroup(isExpanded: $expanded) {
                    VStack(alignment: .leading, spacing: 10) {
                        postureAndSpotlightBlock
                        openFaceBrowserBlock
                        activeAndCommittedBlock
                        crossSeedBlock
                        inspectAndLinksBlock
                    }.padding(.vertical, 4)
                } label: {
                    HStack(spacing: 6) {
                        Text("Model Sharing (OpenFace + ModelTorrent)")
                        Spacer()
                        Text(p2pModeAllowed ? "HTTPS default · P2P opt-in" : "HTTPS / Offline Inspect")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                }
            } header: { Text("Model Sharing — OpenFace & ModelTorrent") }
        }
    }

    @ViewBuilder
    private func observingBreakUI<V: View>(_ content: V) -> some View {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        content.onChange(of: breakUIMode) { _, mode in
            dismissed.removeAll()
            browseState.visibleLimit = 8
            installsLimit = 8
            if !pinnedBreakUIMode { UserDefaults.standard.set(mode.rawValue, forKey: Self.breakUIModeKey) }
        }
        #else
        content
        #endif
    }

    var body: some View {
        observingBreakUI(
            coreContent
                .onAppear {
                    loadStatus()
                    syncOpenFaceSnapshot(forceRefresh: false, offlineOnly: true)
                }
                .onDisappear { verifyingChat = nil }
                .onChange(of: mirrorURL) { invalidateBrowseIfQueryChanged() }
                .onChange(of: useTorControlPlane) { invalidateBrowseIfQueryChanged() }
                .onChange(of: offlineSnapshotOnly) { invalidateBrowseIfQueryChanged() }
                .onChange(of: searchQuery) { invalidateBrowseIfQueryChanged() }
                .onChange(of: healthFilter) { invalidateBrowseIfQueryChanged() }
                .onChange(of: safeOnly) { invalidateBrowseIfQueryChanged() }
                .onChange(of: officialOnly) { invalidateBrowseIfQueryChanged() }
                .onChange(of: crossSeedExpanded) { _, isOpen in
                    if isOpen && crossSeedRoots.isEmpty && !crossSeedLoadingRoots && isLiveFixtureMode {
                        loadCrossSeedRoots()
                    }
                }
                .onChange(of: inspectInput) {
                    inspectSeq += 1
                    inspectResult = nil
                    sha256FindResult = nil
                    sha256OnlineLoading = false
                    lastInspectedSha256 = ""
                    inspectError = nil
                }
                .onChange(of: expanded) { _, isOpen in if isOpen { loadStatus() } }
                .onChange(of: settings.securityProfile) { loadStatus() }
                .onChange(of: settings.offlineSessionEnforced) { loadStatus() }
                .onChange(of: p2pModeAllowed) { _, allowed in
                    if !allowed {
                        pendingP2PItem = nil
                        pendingP2PIncludePatterns = []
                        pirateFaceState.pendingP2P = nil
                        pendingSeed = nil
                    }
                }
                .task(id: "\(standalonePage || expanded):\(hasActiveTransfers)") {
                    guard (standalonePage || expanded) && hasActiveTransfers else { return }
                    loadStatus()
                    while !Task.isCancelled {
                        try? await Task.sleep(for: .milliseconds(1500))
                        if Task.isCancelled { break }
                        loadStatus()
                    }
                }
        )
        .alert("Join Public BitTorrent Swarm?", isPresented: Binding(get: { pendingP2PItem != nil }, set: { if !$0 { pendingP2PItem = nil; pendingP2PIncludePatterns = [] } })) {
            Button("Cancel", role: .cancel) {
                pendingP2PItem = nil
                pendingP2PIncludePatterns = []
            }
            Button("Download via Confined P2P") {
                if let item = pendingP2PItem {
                    startDownload(item, includePatterns: pendingP2PIncludePatterns, useP2P: true)
                }
                pendingP2PItem = nil
                pendingP2PIncludePatterns = []
            }
        } message: {
            let quantNote = pendingP2PIncludePatterns.isEmpty ? "" : " (selected quant: \(pendingP2PIncludePatterns.joined(separator: ", ")))"
            Text(verbatim: "Downloading \(pendingP2PItem?.repoId ?? "")\(quantNote) at \(pendingP2PItem?.revision ?? "") from \(pendingP2PItem?.mirrorUrl ?? "") over BitTorrent exposes your IP address to public trackers and peers. Cloak runs the worker inside OS confinement with model-payload upload disabled until every file passes full SHA-256 verification. Seeding stays OFF afterward unless you separately enable it.")
        }
        .alert("Join Pirate Face BitTorrent Swarm?", isPresented: Binding(get: { pirateFaceState.pendingP2P != nil }, set: { if !$0 { pirateFaceState.pendingP2P = nil } }), presenting: pirateFaceState.pendingP2P) { pending in
            Button("Cancel", role: .cancel) { pirateFaceState.pendingP2P = nil }
            Button("Download via Confined P2P") {
                startPirateFaceDownload(pin: pending, useP2P: true)
                pirateFaceState.pendingP2P = nil
            }
        } message: { pending in
            let quantNote = pending.includePatterns.isEmpty ? "" : " (selected quant: \(pending.includePatterns.joined(separator: ", ")))"
            Text(verbatim: "Downloading \(pending.repoId)\(quantNote) at \(pending.expectedRevision) from the Pirate Face community swarm over BitTorrent exposes your IP address to public trackers and peers. Cloak verifies every file's SHA-256 inside OS confinement with uploads disabled during download. Seeding stays OFF afterward unless you separately enable it.")
        }
        .alert("Upload this verified model?", isPresented: Binding(get: { pendingSeed != nil }, set: { if !$0 { pendingSeed = nil } }), presenting: pendingSeed) { install in
            Button("Cancel", role: .cancel) {}
            Button("Start Seeding (1 MiB/s Cap)") { startSeed(installID: install.installId) }
        } message: { install in
            Text(verbatim: "\(install.identity)\n\nCloak’s confined worker uploads these public model files from a read-only copy at up to 1 MiB/s. Public BitTorrent peers and trackers can see your IP address. Click Stop or leave All modes to stop within 2 seconds.")
        }
        .sheet(isPresented: Binding(get: { confirmExternalURL != nil }, set: { if !$0 { confirmExternalURL = nil } })) {
            if let url = confirmExternalURL {
                ExternalBrowserConfirmSheet(
                    url: url,
                    onConfirm: { NSWorkspace.shared.open(url) },
                    onClose: { confirmExternalURL = nil }
                )
            }
        }
    }

    private func invokeShareFFI<P: Encodable & Sendable, R: Decodable & Sendable>(
        _ op: String, params: P, priority: TaskPriority = .userInitiated,
        onComplete: @escaping @MainActor (Result<R, Error>) -> Void
    ) {
        Task(priority: priority) {
            do {
                let value: R = try await CloakFFI.invokeDetached(op, params: params)
                await MainActor.run { onComplete(.success(value)) }
            } catch {
                await MainActor.run { onComplete(.failure(error)) }
            }
        }
    }

    private func loadStatus() {
        statusSeq += 1
        let seq = statusSeq
        struct Req: Encodable, Sendable { let dataDir: String }
        invokeShareFFI("models.share_status", params: Req(dataDir: Launch.layout.support.path), priority: .utility) { (res: Result<ModelShareStatusDTO, Error>) in
            guard seq == statusSeq else { return }
            if case .success(let val) = res { status = val } else { actionError = "Could not refresh transfer status." }
        }
    }

    private func clearBrowseAuxState() {
        browseResult = nil
        pendingP2PItem = nil
        pendingP2PIncludePatterns = []
        verifyingChat = nil
        failedChat = nil
        actionError = nil
    }

    private func invalidateBrowse() {
        browseState.invalidate()
        clearBrowseAuxState()
    }

    private func invalidateBrowseIfQueryChanged() {
        if browseState.invalidateIfQueryChanged(current: currentBrowseQueryKey) {
            clearBrowseAuxState()
        }
    }

    private func applyBrowsePreset(health: String, safeOnly newSafeOnly: Bool?) {
        healthFilter = health
        if let newSafeOnly {
            safeOnly = newSafeOnly
        }
        let targetKey = SwarmBrowseQueryKey(
            mirrorURL: mirrorURL,
            useTorControlPlane: useTorControlPlane,
            offlineSnapshotOnly: offlineSnapshotOnly,
            searchQuery: searchQuery,
            healthFilter: health,
            safeOnly: newSafeOnly ?? safeOnly,
            officialOnly: officialOnly
        )
        if canBrowseCatalog {
            browseOpenFace(append: false, overrideQueryKey: targetKey)
        }
    }

    private func browseOpenFace(append: Bool = false, overrideQueryKey: SwarmBrowseQueryKey? = nil) {
        let queryKey = overrideQueryKey ?? currentBrowseQueryKey
        let requestWindow: (seq: Int, offset: Int, limit: Int)
        if append {
            guard let more = browseState.beginLoadMore(for: queryKey) else { return }
            requestWindow = more
        } else {
            clearBrowseAuxState()
            requestWindow = browseState.beginInitialLoad(for: queryKey)
        }
        let seq = requestWindow.seq
        struct Req: Encodable, Sendable {
            let dataDir: String
            let mirrorUrl: String?
            let query: String
            let health: String?
            let safeOnly: Bool
            let officialOnly: Bool
            let limit: Int
            let offset: Int
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let torSocksProxy: String?
            let viaTor: Bool
            let offlineSnapshotOnly: Bool
        }
        let req = Req(
            dataDir: Launch.layout.support.path,
            mirrorUrl: queryKey.mirrorURL,
            query: queryKey.searchQuery,
            health: queryKey.healthFilter == "all" ? nil : queryKey.healthFilter,
            safeOnly: queryKey.safeOnly,
            officialOnly: queryKey.officialOnly,
            limit: requestWindow.limit,
            offset: requestWindow.offset,
            securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            torSocksProxy: effectiveTorProxy,
            viaTor: effectiveControlPlaneTor,
            offlineSnapshotOnly: queryKey.offlineSnapshotOnly
        )
        invokeShareFFI("models.openface_browse", params: req) { (res: Result<OpenFaceBrowseDTO, Error>) in
            switch res {
            case .success(let val):
                guard browseState.applyPage(
                    seq: seq,
                    append: append,
                    pageItems: val.items,
                    total: val.total,
                    backendNextOffset: val.nextOffset,
                    backendHasMore: val.hasMore
                ) else { return }
                browseResult = OpenFaceBrowseDTO(
                    mirrorUrl: val.mirrorUrl,
                    note: val.note,
                    total: browseState.totalMatches,
                    stats: val.stats ?? browseResult?.stats,
                    items: browseState.items,
                    nextOffset: browseState.nextBackendOffset,
                    hasMore: browseState.hasMoreBackendPages
                )
            case .failure(let err):
                guard browseState.fail(seq: seq, message: err.localizedDescription) else { return }
                actionError = err.localizedDescription
            }
        }
    }

    private func syncOpenFaceSnapshot(forceRefresh: Bool, offlineOnly: Bool) {
        snapshotSeq += 1
        let seq = snapshotSeq
        if !offlineOnly {
            snapshotSyncing = true
            actionError = nil
            actionMessage = nil
        }
        struct Req: Encodable, Sendable {
            let dataDir: String
            let mirrorUrl: String?
            let torSocksProxy: String?
            let viaTor: Bool
            let forceRefresh: Bool
            let offlineOnly: Bool
            let securityProfile: String
            let offlineSessionEnforced: Bool
        }
        let req = Req(
            dataDir: Launch.layout.support.path,
            mirrorUrl: mirrorURL,
            torSocksProxy: offlineOnly ? nil : effectiveTorProxy,
            viaTor: offlineOnly ? false : effectiveControlPlaneTor,
            forceRefresh: forceRefresh,
            offlineOnly: offlineOnly,
            securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced
        )
        invokeShareFFI("models.openface_snapshot_sync", params: req, priority: offlineOnly ? .utility : .userInitiated) { (res: Result<OpenFaceSnapshotSyncDTO, Error>) in
            guard seq == snapshotSeq else { return }
            if !offlineOnly {
                snapshotSyncing = false
            }
            switch res {
            case .success(let info):
                snapshotInfo = info
                if !offlineOnly {
                    actionMessage = "Synced local OpenFace snapshot (\(info.verifiedEntries.formatted()) verified entries\(info.notModified ? ", unchanged" : ""))."
                }
            case .failure(let err):
                if !offlineOnly {
                    actionError = err.localizedDescription
                }
            }
        }
    }

    private func loadPirateFaceHome() {
        pirateFaceSeq += 1
        let seq = pirateFaceSeq
        pirateFaceLoading = true
        pirateFaceError = nil
        struct Req: Encodable, Sendable {
            let dataDir: String
            let torSocksProxy: String?
            let viaTor: Bool
            let securityProfile: String
            let offlineSessionEnforced: Bool
        }
        let req = Req(
            dataDir: Launch.layout.support.path,
            torSocksProxy: effectiveTorProxy,
            viaTor: effectiveControlPlaneTor,
            securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced
        )
        invokeShareFFI("models.pirateface_home", params: req) { (res: Result<PirateFaceHomeDTO, Error>) in
            guard seq == pirateFaceSeq else { return }
            pirateFaceLoading = false
            switch res {
            case .success(let val):
                pirateFaceHome = val
            case .failure(let err):
                pirateFaceError = err.localizedDescription
            }
        }
    }

    private func inspectPirateFaceRepo(repoId: String, quant: String?, licenseHint: String?) {
        let seq = pirateFaceState.beginLookup(licenseHint: licenseHint)
        pirateFaceError = nil
        struct Req: Encodable, Sendable {
            let dataDir: String
            let repoId: String
            let quant: String?
            let torSocksProxy: String?
            let viaTor: Bool
            let securityProfile: String
            let offlineSessionEnforced: Bool
        }
        let req = Req(
            dataDir: Launch.layout.support.path,
            repoId: repoId,
            quant: quant,
            torSocksProxy: effectiveTorProxy,
            viaTor: effectiveControlPlaneTor,
            securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced
        )
        invokeShareFFI("models.pirateface_lookup", params: req) { (res: Result<PirateFaceLookupDTO, Error>) in
            switch res {
            case .success(let val):
                let defaultQuant = val.activeQuant ?? val.quants.first?.quantId ?? ""
                pirateFaceState.complete(seq: seq, value: val, defaultQuantID: defaultQuant)
            case .failure(let err):
                pirateFaceState.fail(seq: seq, message: err.localizedDescription)
            }
        }
    }

    private func startPirateFaceDownload(pin: SwarmPirateFaceDownloadPin, useP2P: Bool) {
        guard !startingPirateFaceRepos.contains(pin.repoId) else { return }
        actionError = nil
        actionMessage = nil
        startingPirateFaceRepos.insert(pin.repoId)
        struct Req: Encodable, Sendable {
            let dataDir: String
            let repoId: String
            let quant: String?
            let includePatterns: [String]
            let licenseHint: String?
            let expectedRevision: String
            let expectedInfohash: String
            let expectedManifestFingerprint: String?
            let useP2p: Bool
            let allowDht: Bool
            let torSocksProxy: String?
            let viaTor: Bool
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let explicitP2pConsent: Bool
        }
        let req = Req(
            dataDir: Launch.layout.support.path,
            repoId: pin.repoId,
            quant: pin.quant,
            includePatterns: pin.includePatterns,
            licenseHint: pin.licenseHint,
            expectedRevision: pin.expectedRevision,
            expectedInfohash: pin.expectedInfohash,
            expectedManifestFingerprint: pin.expectedManifestFingerprint,
            useP2p: useP2P,
            allowDht: true,
            torSocksProxy: effectiveTorProxy,
            viaTor: effectiveControlPlaneTor,
            securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            explicitP2pConsent: useP2P
        )
        invokeShareFFI("models.pirateface_download", params: req) { (res: Result<ModelShareStatusDTO.Transfer, Error>) in
            startingPirateFaceRepos.remove(pin.repoId)
            switch res {
            case .success(let transfer):
                upsertLiveTransfer(transfer)
                actionMessage = "Started Pirate Face \(useP2P ? "P2P" : "HTTPS") for \(transfer.repoId)."
            case .failure(let error):
                let code = (error as? CloakFFIError)?.code
                if SwarmClientLogic.isPirateFaceCatalogChangedErrorCode(code) {
                    pirateFaceState.close()
                    actionError = "\(pin.repoId) · Listing changed since you inspected it. Inspect quants again before downloading."
                } else {
                    actionError = code == "pirateface_stopped" ? nil : "\(pin.repoId) · \(error.localizedDescription)"
                }
            }
            loadStatus()
        }
    }

    private func startDownload(_ choice: OpenFaceSelection, includePatterns: [String] = [], useP2P: Bool) {
        guard checking[choice.id] == nil else { return }
        actionError = nil
        actionMessage = nil
        checking[choice.id] = choice
        let request = OpenFaceDownloadRequest(
            dataDir: Launch.layout.support.path,
            securityProfile: settings.securityProfile.rawValue,
            selection: choice,
            includePatterns: includePatterns,
            useP2p: useP2P,
            allowDht: true,
            torSocksProxy: effectiveTorProxy,
            viaTor: effectiveControlPlaneTor || choice.mirrorUrl.lowercased().contains(".onion"),
            offlineSessionEnforced: settings.offlineSessionEnforced,
            explicitP2pConsent: useP2P
        )
        invokeShareFFI("models.openface_download", params: request) { (res: Result<ModelShareStatusDTO.Transfer, Error>) in
            switch res {
            case .success(let transfer):
                upsertLiveTransfer(transfer)
                checking[choice.id] = nil
                actionMessage = "Started \(useP2P ? "P2P" : "HTTPS") for \(transfer.repoId)."
            case .failure(let error):
                checking[choice.id] = nil
                let code = (error as? CloakFFIError)?.code
                if code == "openface_catalog_changed", browseResult?.items.contains(where: { $0.id == choice.id }) == true { invalidateBrowse() }
                actionError = code == "openface_stopped" ? nil : "\(choice.repoId) · \(error.localizedDescription)"
            }
            loadStatus()
        }
    }

    private func startSeed(installID: String) {
        guard !startingSeedIDs.contains(installID) else { return }
        actionError = nil; actionMessage = nil
        startingSeedIDs.insert(installID)
        struct Req: Encodable, Sendable { let dataDir, installId, securityProfile: String; let uploadCapBps: UInt64; let allowDht, offlineSessionEnforced, explicitSeedConsent: Bool }
        let req = Req(dataDir: Launch.layout.support.path, installId: installID, securityProfile: settings.securityProfile.rawValue, uploadCapBps: 1_048_576, allowDht: true, offlineSessionEnforced: settings.offlineSessionEnforced, explicitSeedConsent: true)
        invokeShareFFI("models.share_start_seed", params: req) { (res: Result<ModelShareStatusDTO.Transfer, Error>) in
            switch res {
            case .success(let transfer):
                upsertLiveTransfer(transfer)
                startingSeedIDs.remove(installID)
                actionMessage = "Started seeding \(installID). Uploads use a read-only copy (1 MiB/s cap)."
                loadStatus()
            case .failure(let err):
                startingSeedIDs.remove(installID)
                actionError = err.localizedDescription
                loadStatus()
            }
        }
    }

    private func exportInstallToHfCache(installID: String) {
        guard !exportingHfInstallIDs.contains(installID) else { return }
        actionError = nil; actionMessage = nil
        exportingHfInstallIDs.insert(installID)
        struct Req: Encodable, Sendable {
            let dataDir: String
            let installId: String
            let preserveExistingRef: Bool
        }
        let req = Req(dataDir: Launch.layout.support.path, installId: installID, preserveExistingRef: false)
        invokeShareFFI("models.share_export_hf_cache", params: req) { (res: Result<HfCacheExportDTO, Error>) in
            exportingHfInstallIDs.remove(installID)
            switch res {
            case .success(let exported):
                let modeSummary = exported.cowClones > 0
                    ? "\(pluralInt(exported.cowClones, "APFS clone", "APFS clones")) (0 extra blocks)"
                    : pluralInt(exported.filesWritten, "file", "files")
                actionMessage = "Exported \(exported.repoId) to HF cache (\(modeSummary)): \(exported.snapshotPath)"
            case .failure(let err):
                actionError = "HF cache export failed: \(err.localizedDescription)"
            }
        }
    }

    private func loadCrossSeedRoots() {
        crossSeedLoadingRoots = true
        crossSeedError = nil
        struct Req: Encodable, Sendable {}
        invokeShareFFI("models.cross_seed_roots", params: Req(), priority: .utility) { (res: Result<[DiscoveredModelRootDTO], Error>) in
            crossSeedLoadingRoots = false
            switch res {
            case .success(let roots):
                crossSeedRoots = roots
                if crossSeedSelectedPaths.isEmpty {
                    crossSeedSelectedPaths = Set(roots.map(\.path))
                }
            case .failure(let err):
                crossSeedError = err.localizedDescription
            }
        }
    }

    private func scanCrossSeedDirs() {
        let dirs = effectiveCrossSeedDirs
        guard !dirs.isEmpty else { return }
        crossSeedScanSeq += 1
        let seq = crossSeedScanSeq
        crossSeedScanning = true
        crossSeedError = nil
        struct Req: Encodable, Sendable {
            let dataDir: String
            let dirs: [String]
        }
        let req = Req(dataDir: Launch.layout.support.path, dirs: dirs)
        invokeShareFFI("models.cross_seed_scan", params: req) { (res: Result<CrossSeedScanResultDTO, Error>) in
            guard seq == crossSeedScanSeq else { return }
            crossSeedScanning = false
            switch res {
            case .success(let result):
                crossSeedScanResult = result
            case .failure(let err):
                crossSeedError = err.localizedDescription
            }
        }
    }

    private func ingestCrossSeedMatch(_ match: CrossSeedRepoMatchDTO) {
        guard !crossSeedIngestingV2.contains(match.infohashV2) else { return }
        crossSeedIngestingV2.insert(match.infohashV2)
        crossSeedError = nil
        actionError = nil
        actionMessage = nil
        struct Req: Encodable, Sendable {
            let dataDir: String
            let infohashV2: String
            let matchedFiles: [CrossSeedMatchedFileDTO]
        }
        let req = Req(dataDir: Launch.layout.support.path, infohashV2: match.infohashV2, matchedFiles: match.matchedFiles)
        invokeShareFFI("models.cross_seed_ingest", params: req) { (res: Result<CrossSeedIngestDTO, Error>) in
            crossSeedIngestingV2.remove(match.infohashV2)
            switch res {
            case .success(let ingested):
                let mode = ingested.cowClones > 0 ? "\(pluralInt(ingested.cowClones, "APFS clone", "APFS clones"))" : pluralInt(ingested.filesIngested, "file", "files")
                actionMessage = "Staged \(ingested.repoId) into Verified Local Bundles (\(mode)). Seeding stays off until you start it."
                loadStatus()
                scanCrossSeedDirs()
            case .failure(let err):
                crossSeedError = err.localizedDescription
            }
        }
    }

    private func stopTransfer(id: String?) {
        if let id {
            guard !stoppingIDs.contains(id) else { return }
            stoppingIDs.insert(id)
        } else {
            guard !stoppingAll else { return }
            stoppingAll = true
        }
        actionError = nil
        struct Req: Encodable, Sendable { let dataDir: String; let id: String? }
        struct Res: Decodable, Sendable { let stopped: Int }
        invokeShareFFI("models.share_stop", params: Req(dataDir: Launch.layout.support.path, id: id)) { (res: Result<Res, Error>) in
            if let id { stoppingIDs.remove(id) } else { stoppingAll = false }
            switch res {
            case .success(let r):
                actionMessage = r.stopped > 0 ? "Stopped \(pluralInt(r.stopped, "transfer", "transfers"))." : nil
                if r.stopped == 0 { actionError = "No transfer stopped. A final file check may still be finishing." }
            case .failure(let err): actionMessage = nil; actionError = err.localizedDescription
            }
            loadStatus()
        }
    }

    private func runSha256Lookup(sha256: String, includePirateface: Bool) {
        inspectSeq += 1
        let seq = inspectSeq
        inspectError = nil
        inspectResult = nil
        if !includePirateface {
            sha256FindResult = nil
        }
        sha256OnlineLoading = includePirateface
        lastInspectedSha256 = sha256
        struct FindReq: Encodable, Sendable {
            let dataDir: String
            let sha256: String
            let includePirateface: Bool
            let torSocksProxy: String?
            let viaTor: Bool
            let securityProfile: String
            let offlineSessionEnforced: Bool
        }
        let req = FindReq(
            dataDir: Launch.layout.support.path,
            sha256: sha256,
            includePirateface: includePirateface,
            torSocksProxy: includePirateface ? effectiveTorProxy : nil,
            viaTor: includePirateface ? effectiveControlPlaneTor : false,
            securityProfile: settings.securityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced
        )
        invokeShareFFI("models.openface_find_sha256", params: req) { (res: Result<Sha256FindResponseDTO, Error>) in
            guard seq == inspectSeq else { return }
            sha256OnlineLoading = false
            switch res {
            case .success(let val):
                sha256FindResult = val
            case .failure(let err):
                inspectError = err.localizedDescription
            }
        }
    }

    private func runOfflineInspect() {
        let trimmed = inspectInput.trimmingCharacters(in: .whitespacesAndNewlines)
        if isHexSha256(trimmed) {
            runSha256Lookup(
                sha256: trimmed.lowercased(),
                includePirateface: SwarmClientLogic.offlineSha256InspectIncludesPirateFace()
            )
            return
        }
        inspectSeq += 1
        let seq = inspectSeq
        inspectError = nil
        inspectResult = nil
        sha256FindResult = nil
        sha256OnlineLoading = false
        lastInspectedSha256 = ""
        struct Req: Encodable, Sendable { let input: String }
        invokeShareFFI("models.inspect_local_torrent", params: Req(input: trimmed)) { (res: Result<LocalTorrentInspectDTO, Error>) in
            guard seq == inspectSeq else { return }
            switch res {
            case .success(let val):
                inspectResult = val
            case .failure(let err):
                inspectError = err.localizedDescription
            }
        }
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private static func syntheticItem(
        repoId: String, rev: String, upstream: String, h1: String, h2: String, health: String,
        torrentUrl: String, license: String? = "Apache-2.0", denial: String? = nil, bytes: UInt64,
        seeders: UInt64, trackerSeeders: UInt64? = nil, files: Int = 1, witnesses: Int = 1,
        formats: [String] = ["gguf"], pickles: [String] = [], pythonFiles: [String] = [],
        witnessLabels: [String] = ["openface-witness-1"], seeding: Bool = true,
        mirrorUrl: String = "https://openface.co", includeFileList: Bool = false,
        isOfficialOrg: Bool? = nil, typosquatOf: String? = nil
    ) -> OpenFaceBrowseDTO.Item {
        let sel = includeFileList ? OpenFaceSelection(id: "sel-\(h1)", mirrorUrl: mirrorUrl, repoType: "model", repoId: repoId, revision: rev, subset: "", partIndex: 0, partTotal: 0, archiveOnly: true, trustPolicyVersion: "openface-witness-v2", infohashV1: h1, infohashV2: h2, manifestSha256: h2, signedPayloadSha256: h2) : nil
        let fileRows: [OpenFaceBrowseDTO.File]? = includeFileList ? (1...files).map { idx in
            let path: String = if idx == 1 {
                "model-Q4_K_M.gguf"
            } else if idx == 2 && formats.contains("gguf") {
                "model-Q8_0.gguf"
            } else {
                "weights/shard-\(String(format: "%04d", idx))-northwind.safetensors"
            }
            let size = idx == 2 && formats.contains("gguf") ? max(1, bytes / UInt64(max(1, files))) * 2 : max(1, bytes / UInt64(max(1, files)))
            return .init(path: path, sha256: String(format: "%064x", idx), url: "\(upstream)/resolve/\(rev)/\(path)", size: size)
        } : nil
        return .init(repoId: repoId, repoType: "model", revision: rev, upstreamUrl: upstream, infohashV1: h1, infohashV2: h2, health: health, trustBadge: "openFaceWitnessAttested", summary: "", torrentUrl: torrentUrl, license: license, seedingDenialReason: denial, totalSizeBytes: bytes, seederCount: seeders, trackerSeeders: trackerSeeders ?? seeders, fileCount: files, locallyVerifiedWitnesses: witnesses, formats: formats, pickleWarningFiles: pickles, hasTorrentBlob: true, seedingEligible: seeding, hasPythonCode: !pythonFiles.isEmpty, pythonWarningFiles: pythonFiles, verifiedWitnessLabels: witnesses > 0 ? witnessLabels : [], selection: sel, files: fileRows, downloadIssue: nil, validSignatureCount: witnesses > 0 ? witnesses : 1, isOfficialOrg: isOfficialOrg, typosquatOf: typosquatOf)
    }
    private static func syntheticBrowse(mode: BreakUIFixtureMode) -> OpenFaceBrowseDTO {
        let note = "Dev fixture (\(mode.rawValue)) — exercises /break-ui catalog states."
        let r40 = { (c: String) in String(repeating: c, count: 40) }, r64 = { (c: String) in String(repeating: c, count: 64) }
        switch mode {
        case .empty:
            return OpenFaceBrowseDTO(mirrorUrl: "https://mirror.northwind-industries-holdings.example.test", note: note, total: 0, stats: .init(verified_repos: 0, endangered_count: 0, active_swarm_seeders: 0), items: [])
        case .one:
            return OpenFaceBrowseDTO(mirrorUrl: "https://openface.co", note: note, total: 1, stats: .init(verified_repos: 1, endangered_count: 1, active_swarm_seeders: 1), items: [
                syntheticItem(repoId: "j/x", rev: r40("a"), upstream: "https://huggingface.co/j/x", h1: r40("1"), h2: r64("2"), health: "endangered", torrentUrl: "https://openface.co/api/v1/torrents/2.torrent", license: "MIT", bytes: 1, seeders: 1, files: 1, witnesses: 1, includeFileList: true)
            ])
        case .demo:
            return OpenFaceBrowseDTO(mirrorUrl: "https://openface.co", note: "Demo fixture — OpenFace witnessed mirrors & Pirate Face Spotlight seeding campaigns.", total: 428, stats: .init(verified_repos: 428, endangered_count: 37, active_swarm_seeders: 1_842), items: [
                syntheticItem(repoId: "LYSIOS/Inkling-2-Mini-OBLITERATED", rev: r40("4"), upstream: "https://huggingface.co/LYSIOS/Inkling-2-Mini-OBLITERATED", h1: r40("4"), h2: r64("4"), health: "healthy", torrentUrl: "https://openface.co/api/v1/torrents/4.torrent", license: "Apache-2.0", bytes: 6_140_000_000, seeders: 113, files: 5, witnesses: 2, formats: ["gguf", "safetensors"], witnessLabels: ["openface-witness-1", "openface-epyc-datasets"], includeFileList: true),
                syntheticItem(repoId: "Qwen/Qwen3.5-4B-MLX-4bit", rev: r40("5"), upstream: "https://huggingface.co/Qwen/Qwen3.5-4B-MLX-4bit", h1: r40("5"), h2: r64("5"), health: "endangered", torrentUrl: "https://openface.co/api/v1/torrents/5.torrent", license: "Apache-2.0", bytes: 2_680_000_000, seeders: 0, files: 4, witnesses: 2, formats: ["safetensors"], includeFileList: true, isOfficialOrg: true),
            ])
        case .worst:
            return OpenFaceBrowseDTO(mirrorUrl: "https://mirror.northwind-industries-holdings.example.test", note: note, total: 1_000_000, stats: .init(verified_repos: 1_000_000, endangered_count: 12_840, active_swarm_seeders: 999_999), items: [
                syntheticItem(repoId: "qwen-official/Qwen3.8-235B-A22B-Instruct-Benachrichtigungseinstellungen-GGUF-Q4_K_M-FINAL-revised-v12", rev: r40("a"), upstream: "https://huggingface.co/example", h1: r40("a"), h2: r64("b"), health: "endangered", torrentUrl: "https://example.test/t.torrent", license: "   \t  ", denial: "missing", bytes: 498_474_749_563, seeders: 1_000_000, files: 60, witnesses: 0, formats: ["gguf", "safetensors", "onnx", "parquet", "bin", "pt", "mlx"], pickles: ["pytorch_model-00001.bin", "pytorch_model-00002.bin", "weights/legacy_head.pt", "checkpoint_v2.ckpt"], pythonFiles: ["modeling_custom.py", "configuration_custom.py"], seeding: false, mirrorUrl: "https://mirror.northwind-industries-holdings.example.test", includeFileList: true, isOfficialOrg: false, typosquatOf: "Qwen"),
                syntheticItem(repoId: "Đặng-Thị-Ngọc-Hân/王秀英-نور-الهدى-👩🏽‍💻-model-<script>alert(1)</script>", rev: r40("c"), upstream: "https://huggingface.co/example2", h1: r40("c"), h2: r64("d"), health: "   ", torrentUrl: "https://example.test/t2.torrent", license: nil, bytes: 0, seeders: 0, trackerSeeders: 0, files: 1, witnesses: 2, formats: [], witnessLabels: ["openface-witness-1", "openface-epyc-datasets"], seeding: false, includeFileList: true),
            ])
        case .many, .live:
            let rev40 = r40("f")
            let items = (1...1_000).map { i in
                let h1 = String(format: "%040x", i), h2 = String(format: "%064x", i)
                return syntheticItem(repoId: "community-archive/open-model-variant-\(String(format: "%04d", i))", rev: rev40, upstream: "https://huggingface.co/example/\(i)", h1: h1, h2: h2, health: i % 3 == 0 ? "endangered" : "vulnerable", torrentUrl: "https://example.test/\(i).torrent", bytes: UInt64(i) * 512_000_000, seeders: UInt64(i), files: 4, witnesses: 2)
            }
            return OpenFaceBrowseDTO(mirrorUrl: "https://openface.co", note: note, total: 1_000, stats: .init(verified_repos: 1_000, endangered_count: 333, active_swarm_seeders: 500_500), items: items)
        }
    }
    private static func syntheticStatus(mode: BreakUIFixtureMode) -> ModelShareStatusDTO {
        let count = mode == .empty ? 0 : (mode == .one ? 1 : (mode == .many ? 1_000 : (mode == .demo ? 2 : 3)))
        let installs: [String: ModelShareStatusDTO.Install] = count == 0 ? [:] : Dictionary(uniqueKeysWithValues: (1...count).map { i in
            let id = "inst-sha256-3d03cee88c0acbe4-\(String(format: "%04d", i))"
            let repo = mode == .worst && i == 1 ? "northwind-ai-research-collective/Qwen3.8-235B-A22B-Instruct-Benachrichtigungseinstellungen-GGUF-Q4_K_M" : (mode == .demo && i == 1 ? "LYSIOS/Inkling-2-Mini-OBLITERATED" : "Qwen/Qwen3-0.6B-FP8-\(i)")
            let lic: String? = (mode == .worst && i == 2) ? "   " : "Apache-2.0"
            return (id, ModelShareStatusDTO.Install(installId: id, artifactId: "sha256:abc\(i)", groupId: "openface-snapshot", runtimeViewDir: "/tmp", repoId: repo, licenseSpdx: lic, totalBytes: mode == .one ? 1 : 9_090_000_000))
        })
        let blocks: [String: String] = mode == .worst ? ["inst-sha256-3d03cee88c0acbe4-0002": "The saved permission allows downloads only (missing SPDX license)."] : [:]
        let probe: ModelShareStatusDTO.FsProbe? = mode == .worst ? .init(probed: true, supportsSparseFiles: false, supportsHardLinks: false, warning: "External volume lacks sparse files and hard links (HFS+/exFAT/SMB). Large downloads reserve 2× disk space and may pause briefly while allocating.") : .init(probed: true, supportsSparseFiles: true, supportsHardLinks: true, warning: nil)
        let live: [ModelShareStatusDTO.Transfer] = switch mode {
        case .demo: [
            .init(id: "d1", kind: "download-p2p", repoId: "LYSIOS/Inkling-2-Mini-OBLITERATED", infohashV1: String(repeating: "4", count: 40), phase: "downloading", installId: nil, infohashV2: String(repeating: "4", count: 64), error: nil, downloadedBytes: 3_420_000_000, uploadedBytes: 0, totalBytes: 6_140_000_000, downloadSpeedBps: 42_500_000, uploadSpeedBps: 0, livePeers: 113),
            .init(id: "d2", kind: "seed", repoId: "Qwen/Qwen3.5-4B-MLX-4bit", infohashV1: String(repeating: "5", count: 40), phase: "seeding", installId: "inst-sha256-3d03cee88c0acbe4-0002", infohashV2: nil, error: nil, downloadedBytes: 2_680_000_000, uploadedBytes: 512_000_000, totalBytes: 2_680_000_000, downloadSpeedBps: 0, uploadSpeedBps: 1_048_576, livePeers: 12),
        ]
        case .one: [
            .init(id: "o1", kind: "download-https", repoId: "j/x", infohashV1: String(repeating: "1", count: 40), phase: "completed", installId: "inst-sha256-3d03cee88c0acbe4-0001", infohashV2: nil, error: nil, downloadedBytes: 1, uploadedBytes: 0, totalBytes: 1, downloadSpeedBps: 0, uploadSpeedBps: 0, livePeers: 1)
        ]
        case .worst: [
            .init(id: "t1", kind: "download-p2p", repoId: "northwind-ai-research-collective/Qwen3.8-235B-A22B-Instruct-Benachrichtigungseinstellungen-GGUF-Q4_K_M", infohashV1: String(repeating: "a", count: 40), phase: "downloading", installId: nil, infohashV2: String(repeating: "b", count: 64), error: nil, downloadedBytes: 35_000_000_000, uploadedBytes: 0, totalBytes: 31_780_000_000, downloadSpeedBps: 90_875_000, uploadSpeedBps: 0, livePeers: 1_284),
            .init(id: "t2", kind: "download-https", repoId: "Đặng-Thị-Ngọc-Hân/نور-الهدى-verifying-bundle", infohashV1: String(repeating: "d", count: 40), phase: "verifying", installId: nil, infohashV2: nil, error: nil, downloadedBytes: 9_090_000_000, uploadedBytes: 0, totalBytes: 9_090_000_000, downloadSpeedBps: 0, uploadSpeedBps: 0, livePeers: 0),
            .init(id: "t3", kind: "seed", repoId: "Qwen/Qwen3-0.6B-FP8", infohashV1: String(repeating: "c", count: 40), phase: "stopping", installId: "inst-sha256-3d03cee88c0acbe4-0001", infohashV2: nil, error: nil, downloadedBytes: 1_080_000_000, uploadedBytes: 842_000_000, totalBytes: 1_080_000_000, downloadSpeedBps: 0, uploadSpeedBps: 1_048_576, livePeers: 1),
            .init(id: "t4", kind: "download-p2p", repoId: "bartholomew/Failed-Swarm-<script>alert(1)</script>", infohashV1: String(repeating: "e", count: 40), phase: "failed", installId: nil, infohashV2: nil, error: "SHA-256 verification failed for https://mirror.northwind-industries-holdings.example.com/api/v1/torrents/very-long-unbreakable-hash-path-without-spaces.torrent (Benachrichtigungseinstellungen)", downloadedBytes: 4_096, uploadedBytes: 0, totalBytes: 9_090_000_000, downloadSpeedBps: 0, uploadSpeedBps: 0, livePeers: 0),
        ]
        default: []
        }
        return ModelShareStatusDTO(
            posture: .init(platform: "macos", sandboxMode: "macos-seatbelt", detail: "macOS Seatbelt SBPL profile active (dev fixture)", sandboxEnforced: true),
            capabilities: .init(engineName: "librqbit", engineVersion: "9.1.0", disableUploadCompiled: true, hybridV1V2Interop: true),
            coordinator: .init(policyEpoch: 4, installs: installs),
            liveTransfers: live, workerBinaryAvailable: true, seedBlocks: blocks, fsProbe: probe
        )
    }
    private static func syntheticSnapshotInfo(mode: BreakUIFixtureMode) -> OpenFaceSnapshotSyncDTO? {
        switch mode {
        case .empty:
            return nil
        case .one:
            return .init(fromCache: true, notModified: true, staleFallback: false, sourceUrl: "https://openface.co", viaTor: false, cachePath: "/tmp/catalog-snapshot.jsonl", fetchedAt: "2026-12-13T18:00:00Z", totalEntries: 1, verifiedEntries: 1, rejectedEntries: 0)
        case .demo:
            return .init(fromCache: true, notModified: true, staleFallback: false, sourceUrl: openFaceOnionURL, viaTor: true, cachePath: "/tmp/catalog-snapshot.jsonl", fetchedAt: "2026-12-13T18:00:00Z", totalEntries: 428, verifiedEntries: 428, rejectedEntries: 0)
        case .worst:
            return .init(fromCache: true, notModified: false, staleFallback: true, sourceUrl: openFaceOnionURL, viaTor: true, cachePath: "/tmp/catalog-snapshot.jsonl", fetchedAt: "2026-12-13T18:00:00Z", totalEntries: 1_000_012, verifiedEntries: 1_000_000, rejectedEntries: 12)
        case .many, .live:
            return .init(fromCache: true, notModified: false, staleFallback: false, sourceUrl: "https://openface.co", viaTor: false, cachePath: "/tmp/catalog-snapshot.jsonl", fetchedAt: "2026-12-13T18:00:00Z", totalEntries: 1_000, verifiedEntries: 1_000, rejectedEntries: 0)
        }
    }

    private static func syntheticPirateFaceHome(mode: BreakUIFixtureMode) -> PirateFaceHomeDTO? {
        switch mode {
        case .empty:
            return .init(apiBase: "https://pirateface.co", viaTor: false, spotlights: [], needsSeeders: [], makers: [], note: "Empty Pirate Face Spotlight fixture.")
        case .one:
            return .init(
                apiBase: "https://pirateface.co",
                viaTor: false,
                spotlights: [
                    .init(repoId: "j/x", infohash: String(repeating: "1", count: 40), magnet: "magnet:?xt=urn:btih:\(String(repeating: "1", count: 40))", license: "MIT", seeders: 1, targetSeeders: 100, progressPct: 1, sizeBytes: 1, seedingEligible: true, openfaceWitnessVerified: true)
                ],
                needsSeeders: [.init(repoId: "j/x", requestCount: 1)],
                makers: [],
                note: "Single-item Pirate Face Spotlight fixture."
            )
        case .demo:
            return .init(
                apiBase: "https://pirateface.co",
                viaTor: true,
                spotlights: [
                    .init(repoId: "OBLITERATUS/Inkling-2-Mini-OBLITERATED", infohash: String(repeating: "4", count: 40), magnet: "magnet:?xt=urn:btih:\(String(repeating: "4", count: 40))", license: "Apache-2.0", seeders: 121, targetSeeders: 1_000, progressPct: 12, sizeBytes: 6_140_000_000, seedingEligible: true, openfaceWitnessVerified: true),
                    .init(repoId: "Qwen/Qwen4-35B-A3B", infohash: String(repeating: "5", count: 40), magnet: "magnet:?xt=urn:btih:\(String(repeating: "5", count: 40))", license: "Apache-2.0", seeders: 312, targetSeeders: 1_000, progressPct: 31, sizeBytes: 22_400_000_000, seedingEligible: true, openfaceWitnessVerified: false, isOfficialOrg: true),
                ],
                needsSeeders: [
                    .init(repoId: "Qwen/Qwen3.5-4B-MLX-4bit", requestCount: 19),
                    .init(repoId: "thinkingmachines/Inkling-2-Mini", requestCount: 14),
                ],
                makers: [],
                note: "Demo Pirate Face Spotlight & rescue campaign fixture."
            )
        case .worst:
            return .init(
                apiBase: "https://pirateface.co",
                viaTor: true,
                spotlights: [
                    .init(repoId: "qwen-official/Inkling-2-Mini-Benachrichtigungseinstellungen-<script>alert(1)</script>", infohash: String(repeating: "a", count: 40), magnet: "magnet:?xt=urn:btih:\(String(repeating: "a", count: 40))", license: "   ", seeders: 999_999, targetSeeders: 1_000_000, progressPct: 99, sizeBytes: 498_474_749_563, seedingEligible: false, openfaceWitnessVerified: false, isOfficialOrg: false, typosquatOf: "Qwen"),
                    .init(repoId: "Đặng-Thị-Ngọc-Hân/王秀英-نور-الهدى-👩🏽‍💻-OBLITERATED", infohash: String(repeating: "b", count: 40), magnet: "magnet:?xt=urn:btih:\(String(repeating: "b", count: 40))", license: "Apache-2.0", seeders: 2, targetSeeders: 100, progressPct: 2, sizeBytes: 0, seedingEligible: true, openfaceWitnessVerified: true),
                ],
                needsSeeders: [
                    .init(repoId: "northwind-ai-research-collective/extremely-long-unbreakable-model-name-without-spaces", requestCount: 999_999),
                    .init(repoId: "Đặng-Thị-Ngọc-Hân/نور-الهدى-rescue", requestCount: 42),
                ],
                makers: [],
                note: "Worst-case Pirate Face Spotlight fixture (RTL, XSS literal, extreme counts, missing license)."
            )
        case .many, .live:
            return nil
        }
    }

    private static func syntheticPirateFaceLookup(mode: BreakUIFixtureMode) -> PirateFaceLookupDTO? {
        guard mode == .demo || mode == .worst else { return nil }
        let rev = String(repeating: "4", count: 40)
        let isWorst = mode == .worst
        return .init(
            apiBase: "https://pirateface.co",
            repoId: isWorst ? "northwind-ai-research-collective/Inkling-2-Mini-Benachrichtigungseinstellungen-<script>alert(1)</script>" : "OBLITERATUS/Inkling-2-Mini-OBLITERATED",
            revision: rev,
            source: "pirateface",
            status: "ready",
            license: isWorst ? nil : "Apache-2.0",
            seeders: isWorst ? 999_999 : 121,
            leechers: isWorst ? 12_345 : 8,
            infohash: rev,
            magnet: "magnet:?xt=urn:btih:\(rev)",
            torrentUrl: "https://pirateface.co/api/torrents/\(rev).torrent",
            hfBacked: true,
            activeQuant: "q4_k_m",
            files: [
                .init(path: "Inkling-2-Mini-Q4_K_M.gguf", sha256: String(repeating: "1", count: 64)),
                .init(path: "Inkling-2-Mini-Q8_0.gguf", sha256: String(repeating: "2", count: 64)),
                .init(path: "LICENSE", sha256: String(repeating: "3", count: 64)),
            ],
            quants: [
                .init(quantId: "q4_k_m", label: "Q4_K_M · Q8_0", revision: rev, fileCount: 3, weightFiles: ["Inkling-2-Mini-Q4_K_M.gguf", "Inkling-2-Mini-Q8_0.gguf"], pickleWarningFiles: [], hasPythonCode: false),
                .init(quantId: "bf16", label: "safetensors", revision: rev, fileCount: 8, weightFiles: ["model.safetensors"], pickleWarningFiles: isWorst ? ["legacy.pkl"] : [], hasPythonCode: isWorst),
            ],
            pickleWarningFiles: isWorst ? ["legacy_head.pkl", "adapter_v1.bin"] : [],
            hasPythonCode: isWorst,
            pythonWarningFiles: isWorst ? ["modeling_custom.py"] : [],
            seedingEligible: !isWorst,
            openfaceWitnessVerified: !isWorst,
            note: isWorst ? "Worst-case Pirate Face quant inspection fixture." : "Listed on Pirate Face and cross-verified in local OpenFace Ed25519 witness snapshot.",
            isOfficialOrg: false,
            typosquatOf: isWorst ? "Qwen" : nil
        )
    }

    private static func syntheticWorstInspect() -> LocalTorrentInspectDTO {
        LocalTorrentInspectDTO(kind: "torrent", torrent: .init(
            name: "northwind-ai-research-collective--Qwen3.8-235B-Benachrichtigungseinstellungen@3d03cee88c0a",
            infohashV1: String(repeating: "a", count: 40), rawInfoSha256: String(repeating: "b", count: 64),
            totalBytesDecimal: "498474749563", trustBadge: "unknownExternalInspectOnly",
            infohashV2: String(repeating: "b", count: 64), isHybridV2: true, paddingFileCount: 18, fileCount: 72,
            pickleWarningFiles: ["pytorch_model-00001-of-00012.bin", "pytorch_model-00002-of-00012.bin", "tokenizer/legacy_state.pkl", "adapter/extra_weights.pt", "head/classifier.ckpt"],
            installPermitted: false
        ), magnet: nil)
    }
    #endif
}
