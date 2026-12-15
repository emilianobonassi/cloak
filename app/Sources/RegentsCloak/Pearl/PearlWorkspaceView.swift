import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI
import UniformTypeIdentifiers

struct PearlWorkspaceView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    @State private var store = PearlStore()
    @State private var showReasoning = false
    @State private var showRawVisionURI = false
    @State private var isDropTargeted = false
    @State private var modelDisplayLimit = 50
    @State private var approvalsLimit = 20
    @State private var receiptDisplayLimit = 25
    @State private var pendingExternalURL: URL?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.layoutDirection) private var layoutDirection
    @ScaledMetric(relativeTo: .caption) private var uiScale: CGFloat = 100
    private var scale: CGFloat { max(1, uiScale / 100) }
    private func clean(_ raw: String?) -> String? {
        let t = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""; return t.isEmpty ? nil : t
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private var breakSnapshot: PearlBreakUISnapshot? { BreakUIStore.shared.pearlSnapshot }
    #else
    private var breakSnapshot: PearlBreakUISnapshot? { nil }
    #endif

    private var activeProfile: PearlConnectionProfileDTO { breakSnapshot?.profile ?? store.profile }
    private var activeHasKey: Bool { breakSnapshot?.hasAPIKey ?? store.hasAPIKey }
    private var activeConnState: PearlConnectionState { breakSnapshot?.connectionState ?? store.connectionState }
    private var activeCatalog: PearlCatalogSnapshotDTO? { breakSnapshot?.catalog ?? store.catalogState.snapshot }
    private var activeReceipts: [PearlUsageReceiptDTO] { breakSnapshot?.receipts ?? store.receipts }
    private var activeApprovals: [PearlToolApprovalItem] { breakSnapshot?.toolApprovals ?? store.toolApprovals }
    private var activeStream: PearlStreamState { breakSnapshot?.streamState ?? store.streamState }
    private var activeValidation: PearlSchemaValidationResultDTO? { breakSnapshot?.validation ?? store.lastValidation }

    private var filteredModels: [PearlModelRecordDTO] {
        let q = store.searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return (activeCatalog?.models ?? []).filter { m in
            (q.isEmpty || m.id.lowercased().contains(q) || (m.ownedBy?.lowercased().contains(q) ?? false))
                && (store.capabilityFilter.map { m.capabilities.contains($0) } ?? true)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider()
            Form {
                bannersSection
                connectionSection
                dynamicCatalogSection
                playgroundAndValidationSection
                toolApprovalQueueSection
                codingAgentWiringSection
                spendAndReceiptsSection
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .contentMargins(.top, 8, for: .scrollContent)
            .textSelection(.enabled)
        }
        .task(id: "\(settings.effectiveSecurityProfile.rawValue)-\(settings.offlineSessionEnforced)") {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return }
            #endif
            await store.handlePolicyChange(settings: settings)
        }
        .sheet(item: Binding<PearlExternalURL?>(
            get: { pendingExternalURL.map(PearlExternalURL.init) },
            set: { pendingExternalURL = $0?.url }
        )) { item in
            ExternalBrowserConfirmSheet(url: item.url, onConfirm: { NSWorkspace.shared.open(item.url) }, onClose: { pendingExternalURL = nil })
                .applyBreakUILayoutDirection()
        }
    }

    @ViewBuilder private var bannersSection: some View {
        let blockNotice: (String, String)? = settings.offlineSessionEnforced
            ? ("Strict Offline Session is active — Pearl cloud requests are paused until you end the offline session.", "wifi.slash")
            : (!settings.effectiveSecurityProfile.allowsTokenInference ? (settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"), "hand.raised.fill") : nil)
        if let (msg, icon) = blockNotice {
            Section {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Label(msg, systemImage: icon).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Connections…") { AppDelegate.current?.showSettings(on: .general) }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
            }
        }
        if activeProfile.viaTor && supervisor.torSocket == nil {
            Section {
                InlineStartTorBanner(message: "Pearl is configured to route through Tor, and Tor is not running.", supervisor: supervisor, settings: settings)
            }
        }
        if let q = store.quarantinedNotice {
            Section { Text(verbatim: q).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
        }
        if let err = store.errorNotice {
            Section { Text(verbatim: err).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
        } else if let notice = store.statusNotice {
            Section { Text(verbatim: notice).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }

    private var headerBar: some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8) {
                TMFlowLayout(spacing: 8) {
                    Text("Pearl Inference Platform").font(.headline)
                    StatusPill(activeConnState.badgeTitle, connectionTone)
                    StatusPill(activeProfile.residency.shortBadge, activeProfile.residency == .enterpriseEu ? .ready : .working)
                    if activeProfile.viaTor { StatusPill("Tor", supervisor.torSocket != nil ? .ready : .attention) }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    Button { pendingExternalURL = PearlConstants.dashboardURL } label: { Label("Top Up Credits", systemImage: "arrow.up.right.square") }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.pearl.topUpButton")
                    Button { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } } label: { Label("Refresh Models", systemImage: "arrow.clockwise") }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(!activeHasKey || !settings.effectiveSecurityProfile.allowsTokenInference || (activeProfile.viaTor && supervisor.torSocket == nil))
                        .accessibilityIdentifier("cloak.pearl.refreshModels")
                }
            }
            Text(verbatim: "\(activeProfile.storePrompts.honestyLabel) · Endpoint: \(activeProfile.resolvedEndpointDisplay)")
                .font(.caption).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                .help(activeProfile.resolvedEndpointDisplay)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(.bar.opacity(0.65))
    }

    private var connectionTone: Tone {
        switch activeConnState {
        case .connected: .ready
        case .probing: .working
        case .unconfigured: .off
        case .creditExhausted, .authFailed, .residencyBlocked, .profileBlocked: .blocked
        case .networkError: .attention
        }
    }

    @ViewBuilder private var connectionSection: some View {
        Section {
            if activeHasKey && store.keyDraft.isEmpty {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    HStack(spacing: 8) { Text("Pearl API Key").lineLimit(1); StatusPill("Keychain", .ready).fixedSize() }
                } trailing: {
                    TMFlowLayout(spacing: 8) {
                        Button("Test /models") { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } }
                            .controlSize(.small).fixedSize().disabled(store.savingKey || !settings.effectiveSecurityProfile.allowsTokenInference || (activeProfile.viaTor && supervisor.torSocket == nil))
                        Button("Remove", role: .destructive) { Task { await store.removeAPIKey(settings: settings) } }
                            .controlSize(.small).fixedSize().disabled(store.savingKey)
                    }
                }
            } else {
                let field = SecureField("Paste sk-prl-infapi-… key", text: $store.keyDraft, prompt: Text("sk-prl-infapi-…"))
                    .labelsHidden().textFieldStyle(.roundedBorder)
                    .onSubmit { Task { await store.saveAPIKey(settings: settings) } }.disabled(store.savingKey)
                let saveBtn = Button("Save Key") { Task { await store.saveAPIKey(settings: settings) } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(store.savingKey || store.keyDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text("Pearl API Key").lineLimit(1)
                } trailing: {
                    HStack(spacing: 8) { field.frame(maxWidth: 260); saveBtn }
                }
            }

            if case .creditExhausted(let msg) = activeConnState {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text(verbatim: "HTTP 402 Credit Exhausted: \(msg)").font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Top Up at Pearl…") { pendingExternalURL = PearlConstants.dashboardURL }
                        .buttonStyle(.cloakProminent).tint(.orange).controlSize(.small).fixedSize()
                }
            }

            Picker("Residency Endpoint", selection: Binding(
                get: { store.residencyDraft },
                set: { next in Task { await store.handleResidencyDraftChange(next, settings: settings) } }
            )) {
                ForEach(PearlResidency.allCases) { Text($0.title).tag($0) }
            }

            if store.residencyDraft == .enterpriseCustom {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text("Enterprise HTTPS Base URL")
                } trailing: {
                    HStack(spacing: 6) {
                        TextField("", text: $store.customBaseURLDraft, prompt: Text("https://inference.example.com/v1"))
                            .labelsHidden().textFieldStyle(.roundedBorder).frame(maxWidth: 280).environment(\.layoutDirection, .leftToRight)
                        Button("Apply") { Task { await store.applyResidencyDraft(settings: settings) } }.controlSize(.small).fixedSize()
                    }
                }
                if let urlErr = PearlFormatting.validateCustomHTTPSURL(store.customBaseURLDraft) {
                    Text(verbatim: urlErr).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                } else if store.profile.residency != .enterpriseCustom || store.profile.customBaseUrl != store.customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines) {
                    Text("Click Apply to activate this custom HTTPS endpoint (prior working configuration stays active until saved).")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }

            Picker("Store Prompts Declaration", selection: Binding(
                get: { store.profile.storePrompts },
                set: { next in Task { await store.setStorePrompts(next, settings: settings) } }
            )) {
                ForEach(PearlStorePromptsPosture.allCases) { Text($0.pickerTitle).tag($0) }
            }

            Toggle("Route Pearl requests through Tor (blocks requests if Tor is stopped)", isOn: Binding(
                get: { store.profile.viaTor },
                set: { next in Task { await store.setViaTor(next, settings: settings) } }
            ))
        } header: {
            Text("Connection, Residency & Data Posture")
        } footer: {
            Text("Pearl bills prepaid USD credits (no crypto/PRL wallet). Verify your account's Store prompts setting directly at platform.pearlresearch.ai; Cloak never claims zero-retention without verification.")
        }
    }

    @ViewBuilder private var dynamicCatalogSection: some View {
        let allModels = activeCatalog?.models ?? []
        let matched = filteredModels
        let visible = Array(matched.prefix(modelDisplayLimit))
        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                TextField("Search live models", text: $store.searchQuery, prompt: Text("Filter dynamic /models catalog…"))
                    .labelsHidden().textFieldStyle(.roundedBorder)
            } trailing: {
                Text(verbatim: "Showing \(visible.count.formatted()) of \(PearlFormatting.formatCount(matched.count, singular: "model", plural: "models"))")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            }

            TMFlowLayout(spacing: 6) {
                capabilityPill(nil, label: "All")
                ForEach(PearlCapability.allCases) { capabilityPill($0, label: $0.badgeLabel) }
            }

            if allModels.isEmpty {
                Text("No models cached yet. Save a Pearl API key and click Refresh Models to load the live GET /models catalog (zero hardcoded models).")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else if matched.isEmpty {
                let q = clean(store.searchQuery)
                let emptyMsg: String = if q != nil, store.capabilityFilter != nil { "No models match the active filters." }
                    else if let cap = store.capabilityFilter { "No models advertise \(cap.badgeLabel)." }
                    else { "No models match \"\(q ?? "")\"." }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text(verbatim: emptyMsg).font(.caption).foregroundStyle(.secondary).lineLimit(3).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Clear filters") { store.searchQuery = ""; store.capabilityFilter = nil }.controlSize(.small).fixedSize()
                }
            } else {
                LazyVStack(alignment: .leading, spacing: 6) { ForEach(visible) { modelRow($0) } }
                pagedRow(matched.count, limit: $modelDisplayLimit, step: 50, noun: "models")
            }
        } header: {
            Text("Dynamic Model Catalog (GET /models)")
        } footer: {
            if let snap = activeCatalog {
                let parts = [clean(snap.endpointOrigin).map { "Origin: \($0)" }, "Updated \(PearlFormatting.formatRelativeTimestamp(snap.fetchedAt))", "Explicit selection only (zero silent fallback)."].compactMap { $0 }.joined(separator: " · ")
                Text(verbatim: parts).monospacedDigit()
            }
        }
    }

    private func capabilityPill(_ cap: PearlCapability?, label: String) -> some View {
        let selected = store.capabilityFilter == cap
        return Button {
            withAnimation(reduceMotion ? nil : Motion.quick) { store.capabilityFilter = cap }
        } label: {
            Text(label).font(.caption2.weight(selected ? .semibold : .medium))
                .padding(.horizontal, 8).padding(.vertical, 3)
                .background(selected ? Color.accentColor.opacity(0.18) : Color.primary.opacity(0.05), in: Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func modelRow(_ model: PearlModelRecordDTO) -> some View {
        let isSelected = activeProfile.selectedModelId == model.id
        let modelID = clean(model.id) ?? "Unnamed model"
        let priceText = PearlFormatting.formatPricingPair(input: model.inputUsdPerMtok, output: model.outputUsdPerMtok)
        let freshness = CloudModelFreshnessStore.shared.badge(provider: "pearl", modelID: model.id)
        let matches = CloudModelServingPlanner.findPrivateMatches(
            for: model.id,
            excludingProviderID: "pearl",
            candidates: CloudPickerProvider.privateRoutePoolForCurrentApp()
        )
        let privacy = CloudModelServingPlanner.privacyBadge(for: CloudModelServingPlanner.Context(
            providerID: "pearl",
            providerTitle: "Pearl",
            modelID: model.id,
            modelName: modelID,
            priceSummary: priceText == "Pricing unknown" ? nil : priceText,
            torEnabled: settings.pearlTor,
            privateMatches: matches
        ))
        return cardBox(highlighted: isSelected) {
            HStack(spacing: 8) {
                HStack(spacing: 5) {
                    Text(verbatim: modelID).font(.callout.monospaced().weight(isSelected ? .semibold : .regular))
                        .lineLimit(1).truncationMode(.middle).frame(minWidth: 0, alignment: .leading)
                        .environment(\.layoutDirection, .leftToRight).help(modelID)
                    if let freshness { CloudModelNewBadge(badge: freshness, compact: true) }
                    if let privacy { CloudModelPrivacyPill(badge: privacy, compact: true) }
                }
                Spacer(minLength: 8)
                Button(isSelected ? "Selected" : "Select") { Task { await store.selectModel(model.id, settings: settings) } }
                    .buttonStyle(isSelected ? .cloakProminent : .cloakPush).controlSize(.small).fixedSize().disabled(isSelected)
            }
            TMFlowLayout(spacing: 6) {
                Text(verbatim: priceText).font(.caption2.monospacedDigit())
                    .foregroundStyle(priceText == "Pricing unknown" ? .orange : .secondary).fixedSize(horizontal: false, vertical: true)
                if let ctx = PearlFormatting.formatContextWindow(model.contextWindow) { StatusPill(ctx, .off) }
                if let maxOut = PearlFormatting.formatMaxOutputTokens(model.maxOutputTokens) { StatusPill(maxOut, .off) }
                if let quant = clean(model.quantization) { StatusPill(quant, .off) }
                ForEach(model.capabilities) { StatusPill($0.badgeLabel, .working) }
            }
        }
    }

    @ViewBuilder private var playgroundAndValidationSection: some View {
        let selectedModel = activeCatalog?.models.first { $0.id == activeProfile.selectedModelId }
        let hasVision = !store.visionDataURIDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let visionUnsupported = hasVision && selectedModel.map { !$0.supportsVision } == true
        Section("Inference, Streaming, Vision & Structured JSON") {
            Picker("Output Mode", selection: $store.outputMode) {
                ForEach(PearlOutputMode.allCases) { Text($0.title).tag($0) }
            }
            .accessibilityIdentifier("cloak.pearl.outputMode")

            TextField("Optional system prompt (stable prefix)", text: $store.systemPromptDraft)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel("System prompt")

            codeEditor($store.promptDraft, minHeight: 68, monospaced: false)
                .accessibilityLabel("Pearl prompt")
                .accessibilityIdentifier("cloak.pearl.promptEditor")

            visionAttachmentBar(selectedModel: selectedModel, hasVision: hasVision, visionUnsupported: visionUnsupported)

            if let model = selectedModel, model.supportsReasoning || model.supportsTopK || model.supportsMinP {
                capabilityControlsRow(for: model)
            }

            if store.outputMode == .validatedJson {
                Toggle("Auto-repair invalid JSON (max 1 bounded turn within spend cap)", isOn: $store.autoRepairValidatedJSON)
                    .font(.caption)
                    .accessibilityIdentifier("cloak.pearl.autoRepairToggle")
                Text("JSON Schema (enforced locally by Cloak after response; upstream receives json_object mode)")
                    .font(.caption2).foregroundStyle(.secondary)
                codeEditor($store.jsonSchemaDraft, minHeight: 54)
                    .accessibilityLabel("JSON Schema")
            }

            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                TMFlowLayout(spacing: 8) {
                    Button("Send via Pearl") { Task { await store.sendPrompt(settings: settings) } }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .keyboardShortcut(.return, modifiers: .command)
                        .accessibilityLabel("Send prompt via Pearl").accessibilityIdentifier("cloak.pearl.sendButton")
                        .disabled(activeStream.isInFlight || !settings.effectiveSecurityProfile.allowsTokenInference || (activeProfile.viaTor && supervisor.torSocket == nil) || store.promptDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if activeStream.isInFlight {
                        Button("Stop", role: .destructive) { store.stopActiveRequest() }
                            .controlSize(.small).fixedSize().keyboardShortcut(.escape, modifiers: [])
                            .accessibilityLabel("Stop active Pearl stream").accessibilityIdentifier("cloak.pearl.stopButton")
                    }
                }
            } trailing: {
                if let modelID = clean(activeProfile.selectedModelId) {
                    Text(verbatim: modelID).font(.caption.monospaced()).foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help(modelID)
                } else {
                    Text("No model selected").font(.caption).foregroundStyle(.orange)
                }
            }
            streamResultView

            if let repair = store.repairNotice {
                Text(verbatim: repair).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }

            Divider()
            Text("Local JSON Schema Validator (Validated by Cloak)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            codeEditor($store.jsonCandidateDraft)
                .accessibilityLabel("JSON candidate")
            if store.outputMode != .validatedJson {
                codeEditor($store.jsonSchemaDraft)
                    .accessibilityLabel("JSON Schema")
            }
            TMFlowLayout(spacing: 8) {
                Button("Validate JSON Locally") { Task { await store.validateLocalJSON() } }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    .accessibilityIdentifier("cloak.pearl.validateJsonButton")
                if let val = activeValidation {
                    StatusPill(val.valid ? "Valid · Validated by \(val.validatedBy)" : "Invalid (\(val.errors.count.formatted())) · Validated by \(val.validatedBy)", val.valid ? .ready : .blocked)
                }
            }
            if let val = activeValidation, !val.errors.isEmpty {
                ForEach(Array(val.errors.prefix(5).enumerated()), id: \.offset) { _, err in
                    Text(verbatim: "\(err.path): \(err.message)").font(.caption2.monospaced()).foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
                }
                if val.errors.count > 5 {
                    Text(verbatim: "+ \((val.errors.count - 5).formatted()) more").font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                }
            }
        }
    }

    @ViewBuilder
    private func visionAttachmentBar(selectedModel: PearlModelRecordDTO?, hasVision: Bool, visionUnsupported: Bool) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                Label("Vision Image (Inline Base64 Only)", systemImage: "photo").font(.caption.weight(.medium))
            } trailing: {
                visionActionButtons(hasVision: hasVision)
            }
            if hasVision {
                let attachName = clean(store.visionAttachmentName) ?? "Inline data URI image"
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    HStack(spacing: 10) {
                        if let preview = store.visionPreviewImage {
                            Image(nsImage: preview).resizable().scaledToFill().frame(width: 44, height: 44)
                                .clipShape(RoundedRectangle(cornerRadius: 6)).accessibilityHidden(true)
                        }
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: attachName).font(.caption.weight(.medium)).lineLimit(1).truncationMode(.middle)
                                .frame(minWidth: 0, alignment: .leading).help(attachName)
                            let meta = [store.visionDimensions, store.visionByteCount.map { ByteCountFormatter.string(fromByteCount: Int64($0), countStyle: .file) }].compactMap { $0 }.joined(separator: " · ")
                            if !meta.isEmpty { Text(verbatim: meta).font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
                        }.frame(minWidth: 0, alignment: .leading)
                    }
                } trailing: {
                    if let selectedModel {
                        StatusPill(selectedModel.supportsVision ? "Vision ready" : "Model lacks Vision", selectedModel.supportsVision ? .ready : .blocked)
                    }
                }
            } else {
                Text("Drop an image file here, choose from Finder, or paste from Clipboard. Cloak resizes and sends inline base64 only (remote URLs blocked).")
                    .font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if showRawVisionURI {
                TextField("data:image/png;base64,…", text: $store.visionDataURIDraft)
                    .textFieldStyle(.roundedBorder).font(.caption.monospaced())
                    .environment(\.layoutDirection, .leftToRight).accessibilityLabel("Inline vision data URI")
            }
            if let visionErr = PearlFormatting.validateInlineVisionDataURI(store.visionDataURIDraft) {
                Text(verbatim: visionErr).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            } else if visionUnsupported, let selectedModel {
                Text(verbatim: "Selected model '\(selectedModel.id)' does not advertise Vision in GET /models — remove the image or switch to a Vision-capable model.")
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(8)
        .background(
            (isDropTargeted ? Color.accentColor.opacity(0.12) : Color.primary.opacity(0.03)),
            in: RoundedRectangle(cornerRadius: 8)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(isDropTargeted ? Color.accentColor : Color.primary.opacity(0.10), style: StrokeStyle(lineWidth: isDropTargeted ? 1.5 : 0.75, dash: isDropTargeted ? [4] : []))
        )
        .dropDestination(for: URL.self) { urls, _ in
            guard let first = urls.first(where: { LocalAttachment.imageExtensions.contains($0.pathExtension.lowercased()) }) else {
                store.errorNotice = "Dropped file is not a supported image format."
                return false
            }
            store.attachVisionImage(from: first)
            return true
        } isTargeted: { targeted in
            isDropTargeted = targeted
        }
    }

    @ViewBuilder
    private func visionActionButtons(hasVision: Bool) -> some View {
        TMFlowLayout(spacing: 6) {
            Button("Choose Image…") { store.pickVisionImage() }
                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                .accessibilityIdentifier("cloak.pearl.chooseImageButton")
            Button("Paste Image") { store.pasteVisionImage() }
                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                .accessibilityIdentifier("cloak.pearl.pasteImageButton")
            Button(showRawVisionURI ? "Hide URI" : "Data URI") { showRawVisionURI.toggle() }
                .controlSize(.small).fixedSize()
            if hasVision {
                Button("Remove", role: .destructive) { store.clearVisionAttachment() }
                    .controlSize(.small).fixedSize()
                    .accessibilityIdentifier("cloak.pearl.removeImageButton")
            }
        }
    }

    @ViewBuilder
    private func capabilityControlsRow(for model: PearlModelRecordDTO) -> some View {
        TMFlowLayout(spacing: 10) {
            if model.supportsReasoning {
                HStack(spacing: 6) {
                    Text("Reasoning").font(.caption).foregroundStyle(.secondary)
                    Picker("Reasoning effort", selection: $store.samplingControls.reasoningEffort) {
                        ForEach(PearlReasoningEffort.allCases) { Text($0.title).tag($0) }
                    }
                    .labelsHidden().controlSize(.small).accessibilityLabel("Reasoning effort")
                }
            }
            if model.supportsTopK {
                HStack(spacing: 6) {
                    Text("top_k").font(.caption.monospaced()).foregroundStyle(.secondary)
                    TextField("auto", text: $store.topKDraft)
                        .textFieldStyle(.roundedBorder).controlSize(.small).font(.caption.monospacedDigit())
                        .frame(minWidth: 68 * scale, maxWidth: 104 * scale).accessibilityLabel("Top K sampling parameter")
                }
            }
            if model.supportsMinP {
                HStack(spacing: 6) {
                    Text("min_p").font(.caption.monospaced()).foregroundStyle(.secondary)
                    TextField("auto", text: $store.minPDraft)
                        .textFieldStyle(.roundedBorder).controlSize(.small).font(.caption.monospacedDigit())
                        .frame(minWidth: 68 * scale, maxWidth: 104 * scale).accessibilityLabel("Min P sampling parameter")
                }
            }
        }
    }

    @ViewBuilder private var streamResultView: some View {
        switch activeStream {
        case .idle: EmptyView()
        case .preparing: ProgressView("Sending through Cloak Privacy Shield…").controlSize(.small)
        case .streaming(let c, let r, _): resultBox(badge: ("Streaming", .working), content: c, reasoning: r, note: nil)
        case .completed(let c, let r, let pt, let ct, let cached):
            let note = [pt.map { "\($0.formatted()) in" }, ct.map { "\($0.formatted()) out" }, cached.flatMap { $0 > 0 ? "\($0.formatted()) cached" : nil }].compactMap { $0 }.joined(separator: " · ")
            resultBox(badge: ("Completed", .ready), content: c, reasoning: r, note: note.isEmpty ? nil : note)
        case .partialStream(let c, let r, let reason): resultBox(badge: ("Partial stream", .attention), content: c, reasoning: r, note: reason)
        case .clientStopped(let c, let r): resultBox(badge: ("Client stream stopped", .off), content: c, reasoning: r, note: "Upstream may still settle tokens already generated.")
        case .failed(let code, let message, let preCharge):
            VStack(alignment: .leading, spacing: 4) {
                StatusPill(preCharge ? "Stopped pre-charge (\(code))" : "Failed (\(code))", .blocked)
                Text(verbatim: message).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func resultBox(badge: (String, Tone), content: String, reasoning: String, note: String?) -> some View {
        cardBox {
            TMFlowLayout(spacing: 8) {
                StatusPill(badge.0, badge.1)
                if let note { Text(verbatim: note).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            }
            if !reasoning.isEmpty {
                DisclosureGroup("Reasoning trace (excluded from multi-turn history)", isExpanded: $showReasoning) {
                    ScrollView(.vertical) {
                        Text(verbatim: reasoning).font(.caption.monospaced()).foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true).padding(.top, 4)
                    }.frame(maxHeight: 200)
                }.font(.caption)
            }
            if !content.isEmpty { Text(verbatim: content).font(.callout).fixedSize(horizontal: false, vertical: true) }
        }
    }

    @ViewBuilder private var toolApprovalQueueSection: some View {
        let toolField = TextField("Tool name", text: $store.toolNameDraft).textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
        let argsField = TextField("JSON arguments", text: $store.toolArgsDraft).textFieldStyle(.roundedBorder).font(.caption.monospaced()).environment(\.layoutDirection, .leftToRight)
        let checkBtn = Button("Check Gate") { Task { await store.evaluateToolCall() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
        Section("Safe Tool-Call Gate & Approval Queue") {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { toolField.frame(maxWidth: 180); argsField.frame(minWidth: 140); checkBtn }
                VStack(alignment: .leading, spacing: 6) { toolField; argsField; checkBtn }
            }
            if activeApprovals.isEmpty {
                Text("No tool calls queued. Read-only calls auto-allow; mutating and high-risk calls require Touch ID / owner approval; secret-bearing arguments are blocked automatically.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(activeApprovals.prefix(approvalsLimit)) { item in
                        let tName = clean(item.toolName) ?? "Unnamed tool"
                        let riskTone: Tone = item.riskTier == .secretBearing ? .blocked : (item.riskTier == .readOnly ? .ready : .attention)
                        cardBox {
                            AdaptiveSplitRow(spacing: 6, verticalSpacing: 4) {
                                Text(verbatim: tName).font(.callout.monospaced().weight(.semibold))
                                    .lineLimit(1).truncationMode(.middle).frame(minWidth: 0, alignment: .leading)
                                    .environment(\.layoutDirection, .leftToRight).help(tName)
                            } trailing: {
                                TMFlowLayout(spacing: 6) {
                                    StatusPill(item.riskTier.label, riskTone)
                                    approvalStatusPill(item.status)
                                }
                            }
                            Text(verbatim: item.reason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            ScrollView(.vertical) {
                                Text(verbatim: item.canonicalArgsJSON).font(.caption2.monospaced())
                                    .frame(maxWidth: .infinity, alignment: .leading).environment(\.layoutDirection, .leftToRight)
                            }
                            .frame(maxHeight: 96).padding(6)
                            .background(Color(nsColor: .textBackgroundColor).opacity(0.6), in: RoundedRectangle(cornerRadius: 6))
                            if item.status == .pendingApproval {
                                TMFlowLayout(spacing: 8) {
                                    Button("Approve (Touch ID)") { Task { await store.approveToolCall(item.id) } }
                                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                    Button("Deny", role: .destructive) { store.denyToolCall(item.id) }.controlSize(.small).fixedSize()
                                }
                            }
                        }
                    }
                }
                pagedRow(activeApprovals.count, limit: $approvalsLimit, step: 20, noun: "approvals")
            }
        }
    }

    private func approvalStatusPill(_ status: PearlToolApprovalItem.Status) -> StatusPill {
        switch status {
        case .pendingApproval: StatusPill("Needs Approval", .attention)
        case .approved: StatusPill("Approved", .ready)
        case .denied: StatusPill("Denied", .off)
        case .blocked: StatusPill("Blocked", .blocked)
        }
    }

    @ViewBuilder private var codingAgentWiringSection: some View {
        let doorAddr = AppDelegate.current?.door.address ?? "http://127.0.0.1:8742/v1"
        Section {
            ForEach(PearlStore.supportedCodingAgents, id: \.id) { card in
                let isWired = store.wiredAgents.contains(card.id)
                let busy = store.wiringBusyID == card.id
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) { Text(card.name).font(.callout.weight(.medium)); if isWired { StatusPill("Wired", .ready) } }
                        Text(card.summary).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                } trailing: {
                    Button(isWired ? "Disconnect" : (busy ? "Wiring…" : "Connect via Cloak"), role: isWired ? .destructive : nil) {
                        Task { await store.toggleCodingAgent(id: card.id, name: card.name) }
                    }.buttonStyle(isWired ? .cloakPush : .cloakProminent).controlSize(.small).fixedSize().disabled(busy)
                }
            }
        } header: {
            Text("1-Click Coding Agent Localhost Wiring")
        } footer: {
            Text(verbatim: "Agents connect strictly to \(doorAddr) using an isolated cloak-… pass. Your Pearl API key never leaves macOS Keychain.")
        }
    }

    @ViewBuilder private var spendAndReceiptsSection: some View {
        let spent = breakSnapshot.map { snap in
            snap.receipts.compactMap(\.estimatedMicroUsd).reduce(UInt64(0)) { acc, next in
                let (s, ov) = acc.addingReportingOverflow(next); return ov ? .max : s
            }
        } ?? store.spentTodayMicroUSD
        let cap = activeProfile.dailySpendCapMicroUsd
        let progress = PearlFormatting.clampedSpendProgress(spentMicroUSD: spent, capMicroUSD: cap)
        let visibleReceipts = Array(activeReceipts.prefix(receiptDisplayLimit))
        Section("Spend Guardrails & Redacted Audit Receipts") {
            VStack(alignment: .leading, spacing: 6) {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    Text("Estimated Today").font(.callout.weight(.medium))
                } trailing: {
                    let inFlightSuffix = (breakSnapshot == nil && store.inFlightReservedMicroUSD > 0)
                        ? " (incl. \(PearlFormatting.formatMicroUSD(store.inFlightReservedMicroUSD)) in-flight)"
                        : ""
                    let spentLabel = cap == 0
                        ? "\(PearlFormatting.formatMicroUSD(spent)) spent today\(inFlightSuffix) · No local cap"
                        : "\(PearlFormatting.formatMicroUSD(spent)) / \(PearlFormatting.formatMicroUSD(cap))\(inFlightSuffix)"
                    Text(verbatim: spentLabel).font(.callout.monospacedDigit()).fixedSize(horizontal: false, vertical: true)
                }
                if cap > 0 { ProgressView(value: progress).tint(progress >= 0.8 ? .orange : .accentColor) }
                Text("Local spend caps are advisory estimates on this Mac; Pearl enforces prepaid USD credits authoritatively (HTTP 402).")
                    .font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6) {
                spendLimitInputs
            } trailing: {
                Button("Save Limits") { Task { await store.saveSpendAndConcurrencyPolicy(settings: settings) } }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.pearl.saveLimitsButton")
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                TMFlowLayout(spacing: 8) {
                    Button { store.exportReceiptsJSON() } label: { Label("Export Redacted JSON…", systemImage: "square.and.arrow.up") }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        .disabled(activeReceipts.isEmpty).accessibilityIdentifier("cloak.pearl.exportReceiptsButton")
                    Button("Clear Receipts", role: .destructive) { Task { await store.clearReceipts() } }
                        .controlSize(.small).fixedSize().disabled(activeReceipts.isEmpty).accessibilityIdentifier("cloak.pearl.clearReceiptsButton")
                }
            } trailing: {
                Text(verbatim: PearlFormatting.formatCount(activeReceipts.count, singular: "receipt", plural: "receipts"))
                    .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
            if visibleReceipts.isEmpty {
                Text("No Pearl receipts recorded yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                LazyVStack(alignment: .leading, spacing: 6) {
                    ForEach(visibleReceipts) { r in
                        let rModel = clean(r.modelId) ?? "Unknown model"
                        cardBox {
                            HStack(spacing: 8) {
                                Text(verbatim: rModel).font(.caption.monospaced().weight(.medium))
                                    .lineLimit(1).truncationMode(.middle).frame(minWidth: 0, alignment: .leading)
                                    .environment(\.layoutDirection, .leftToRight).help(rModel)
                                Spacer(minLength: 6)
                                Text(verbatim: PearlFormatting.formatMicroUSD(r.estimatedMicroUsd))
                                    .font(.caption.monospacedDigit()).fixedSize(horizontal: true, vertical: false)
                            }
                            TMFlowLayout(spacing: 6) {
                                StatusPill(receiptStatusLabel(r), r.status == "completed" && !r.partialStream && !r.clientStopped ? .ready : .attention)
                                if let host = clean(r.endpointHost) {
                                    Text(verbatim: host).font(.caption2.monospaced()).foregroundStyle(.secondary)
                                        .lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help(host)
                                }
                                Text(verbatim: PearlFormatting.formatRelativeTimestamp(r.timestamp)).font(.caption2.monospacedDigit()).foregroundStyle(.tertiary)
                            }
                            Text(verbatim: r.redactedSummary).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                pagedRow(activeReceipts.count, limit: $receiptDisplayLimit, step: 25, noun: "receipts")
            }
        }
    }

    private func receiptStatusLabel(_ r: PearlUsageReceiptDTO) -> String {
        if r.clientStopped { return "Client stopped" }
        if r.partialStream { return "Partial stream" }
        switch r.status {
        case "completed": return "Completed"
        case "partial_stream": return "Partial stream"
        case "client_stopped": return "Client stopped"
        case "failed": return "Failed"
        default: return clean(r.status)?.replacingOccurrences(of: "_", with: " ").capitalized ?? "Unknown"
        }
    }

    private var spendLimitInputs: some View {
        TMFlowLayout(spacing: 10) {
            HStack(spacing: 4) {
                Text("Daily Cap ($)").font(.caption).foregroundStyle(.secondary)
                TextField("25.00", text: $store.dailyCapDraft)
                    .textFieldStyle(.roundedBorder).controlSize(.small).font(.caption.monospacedDigit())
                    .frame(minWidth: 72 * scale, maxWidth: 108 * scale)
                    .accessibilityLabel("Daily spend cap in USD").accessibilityIdentifier("cloak.pearl.dailyCapField")
            }
            HStack(spacing: 4) {
                Text("Per-Req ($)").font(.caption).foregroundStyle(.secondary)
                TextField("2.00", text: $store.perReqCapDraft)
                    .textFieldStyle(.roundedBorder).controlSize(.small).font(.caption.monospacedDigit())
                    .frame(minWidth: 68 * scale, maxWidth: 104 * scale)
                    .accessibilityLabel("Per-request spend cap in USD").accessibilityIdentifier("cloak.pearl.perReqCapField")
            }
            let conc = Binding(get: { max(1, min(16, store.concurrencyDraft)) }, set: { store.concurrencyDraft = max(1, min(16, $0)) })
            Stepper(value: conc, in: 1...16) { Text("Concurrency: \(conc.wrappedValue)").font(.caption.monospacedDigit()) }
                .controlSize(.small).accessibilityIdentifier("cloak.pearl.concurrencyStepper")
        }
    }

    @ViewBuilder
    private func pagedRow(_ total: Int, limit: Binding<Int>, step: Int, noun: String) -> some View {
        if total > step {
            TMFlowLayout(spacing: 8) {
                PagedListFooter(total: total, visible: limit, step: step, noun: noun)
                if limit.wrappedValue > step { Button("Show fewer") { limit.wrappedValue = step }.controlSize(.small) }
            }
        }
    }

    private func codeEditor(_ text: Binding<String>, minHeight: CGFloat = 54, maxHeight: CGFloat = 160, monospaced: Bool = true) -> some View {
        TextEditor(text: text)
            .font(monospaced ? .caption.monospaced() : .callout)
            .scrollContentBackground(.hidden)
            .autocorrectionDisabled()
            .frame(minHeight: minHeight * scale, maxHeight: maxHeight * scale)
            .padding(4)
            .cloakTextWell(cornerRadius: 6)
            .environment(\.layoutDirection, monospaced ? .leftToRight : layoutDirection)
    }

    private func cardBox<Content: View>(highlighted: Bool = false, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 5, content: content)
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(highlighted ? Color.accentColor.opacity(0.08) : Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8))
    }
}

private struct PearlExternalURL: Identifiable {
    let url: URL
    var id: String { url.absoluteString }
}
