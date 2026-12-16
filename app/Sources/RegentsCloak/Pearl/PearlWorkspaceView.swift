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
    @State private var store: PearlStore
    @State private var showReasoning = false
    @State private var showRawVisionURI = false
    @State private var isDropTargeted = false
    @State private var approvalQuery = ""
    @State private var receiptQuery = ""
    @State private var pendingExternalURL: URL?
    @FocusState private var keyFieldFocused: Bool
    @FocusState private var dailyCapFocused: Bool
    @Environment(\.layoutDirection) private var layoutDirection
    @ScaledMetric(relativeTo: .caption) private var uiScale: CGFloat = 100

    init(settings: AppSettings, supervisor: Supervisor, store: PearlStore = PearlStore()) {
        self.settings = settings
        self.supervisor = supervisor
        _store = State(initialValue: store)
    }

    private var scale: CGFloat { max(1, uiScale / 100) }
    private func clean(_ raw: String?) -> String? {
        let t = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return t.isEmpty ? nil : t
    }

    private var activeProfile: PearlConnectionProfileDTO { store.profile }
    private var activeCatalog: PearlCatalogSnapshotDTO? { store.catalogState.snapshot }
    private var activeAllowsCloud: Bool {
        !settings.offlineSessionEnforced && settings.effectiveSecurityProfile.allowsTokenInference
    }
    private var activeTorRunning: Bool { supervisor.torSocket != nil }
    private var hasUnappliedCustomResidency: Bool {
        store.residencyDraft == .enterpriseCustom && (
            activeProfile.residency != .enterpriseCustom
            || activeProfile.customBaseUrl != store.customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            || PearlFormatting.validateCustomHTTPSURL(store.customBaseURLDraft) != nil
        )
    }
    private var activeActionGuide: PearlActionGuide? {
        PearlActionGuide.evaluate(
            offlineSession: settings.offlineSessionEnforced,
            allowsCloud: activeAllowsCloud,
            profileRefusalMessage: settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"),
            hasAPIKey: store.hasAPIKey,
            connectionState: store.connectionState,
            profile: activeProfile,
            residencyDraft: store.residencyDraft,
            customBaseURLDraft: store.customBaseURLDraft,
            torRunning: activeTorRunning,
            catalog: activeCatalog,
            spentTodayMicroUSD: store.spentTodayMicroUSD,
            hasVisionAttachment: !store.visionDataURIDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            doorPaused: settings.doorPaused,
            hasWiredAgents: !store.wiredAgents.isEmpty
        )
    }

    private var filteredModels: [PearlModelRecordDTO] {
        let q = store.searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return (activeCatalog?.models ?? []).filter { m in
            (q.isEmpty || m.id.lowercased().contains(q) || (m.ownedBy?.lowercased().contains(q) ?? false))
                && (store.capabilityFilter.map { m.capabilities.contains($0) } ?? true)
        }
    }

    private var filteredApprovals: [PearlToolApprovalItem] {
        let q = approvalQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return store.toolApprovals }
        return store.toolApprovals.filter { item in
            item.toolName.lowercased().contains(q)
                || item.reason.lowercased().contains(q)
                || item.riskTier.label.lowercased().contains(q)
                || item.canonicalArgsJSON.lowercased().contains(q)
        }
    }

    private var filteredReceipts: [PearlUsageReceiptDTO] {
        let q = receiptQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return store.receipts }
        return store.receipts.filter { r in
            r.modelId.lowercased().contains(q)
                || r.endpointHost.lowercased().contains(q)
                || r.status.lowercased().contains(q)
                || r.redactedSummary.lowercased().contains(q)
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
        .task(id: policyTaskKey) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive {
                BreakUIStore.shared.applyPearlFixture(to: store)
                return
            }
            #endif
            store.syncExternalTorChange(settings.pearlTor)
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

    private var policyTaskKey: String {
        let profile = settings.effectiveSecurityProfile.rawValue
        let offline = settings.offlineSessionEnforced
        let torUp = supervisor.torSocket != nil
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        let breakMode = BreakUIStore.shared.mode.rawValue
        return "\(profile)-\(offline)-\(torUp)-\(settings.pearlTor)-\(breakMode)"
        #else
        return "\(profile)-\(offline)-\(torUp)-\(settings.pearlTor)"
        #endif
    }

    @ViewBuilder private func noticeSection(_ text: String?, color: Color) -> some View {
        if let text {
            Section {
                Text(verbatim: text).font(.caption).foregroundStyle(color)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder private var bannersSection: some View {
        if let guide = activeActionGuide {
            Section {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: guide.title).font(.callout.weight(.semibold))
                            .foregroundStyle(guide.isBlockingError ? .red : .orange)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(verbatim: guide.detail).font(.caption).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                } trailing: {
                    actionGuideButtons(for: guide.kind)
                }
            }
        }
        noticeSection(store.quarantinedNotice, color: .orange)
        if let err = store.errorNotice {
            noticeSection(err, color: .red)
        } else {
            noticeSection(store.statusNotice, color: .secondary)
        }
    }

    @ViewBuilder private func guideButton(
        _ title: String,
        prominent: Bool = false,
        tint: Color? = nil,
        action: @escaping () -> Void
    ) -> some View {
        if prominent {
            Button(title, action: action).buttonStyle(.cloakProminent).tint(tint).controlSize(.small).fixedSize()
        } else {
            Button(title, action: action).controlSize(.small).fixedSize()
        }
    }

    @ViewBuilder private func actionGuideButtons(for kind: PearlActionGuide.Kind) -> some View {
        TMFlowLayout(spacing: 6) {
            switch kind {
            case .offlineSession, .profileBlocked:
                guideButton("Connections…") { AppDelegate.current?.showSettings(on: .general) }
            case .noAPIKey:
                guideButton("Get Pearl Key…", prominent: true) { pendingExternalURL = PearlConstants.dashboardURL }
                guideButton("Enter Key") { keyFieldFocused = true }
            case .authFailed:
                guideButton("Replace Key", prominent: true) {
                    store.beginReplaceKey()
                    keyFieldFocused = true
                }
                guideButton("Pearl Keys…") { pendingExternalURL = PearlConstants.dashboardURL }
            case .creditExhausted:
                guideButton("Top Up Credits…", prominent: true, tint: .orange) {
                    pendingExternalURL = PearlConstants.dashboardURL
                }
                guideButton("Re-test /models") { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } }
            case .residencyInvalid:
                guideButton("Use Global", prominent: true) {
                    Task { await store.handleResidencyDraftChange(.global, settings: settings) }
                }
            case .residencyUnapplied:
                guideButton("Apply URL", prominent: true) { Task { await store.applyResidencyDraft(settings: settings) } }
                guideButton("Cancel") { store.cancelResidencyDraft() }
            case .torStopped:
                guideButton("Start Tor", prominent: true) { supervisor.send(.start) }
                guideButton("Use Direct HTTPS") { Task { await store.setViaTor(false, settings: settings) } }
            case .catalogEmpty, .modelRemoved:
                guideButton("Refresh Models", prominent: true) {
                    Task { await store.testConnectionAndRefreshCatalog(settings: settings) }
                }
            case .modelUnselected:
                EmptyView()
            case .spendCapReached:
                guideButton("Adjust Daily Cap") { dailyCapFocused = true }
            case .visionUnsupported:
                guideButton("Vision Models", prominent: true) { store.capabilityFilter = .vision }
                guideButton("Remove Image") { store.clearVisionAttachment() }
            case .doorPaused:
                guideButton("Resume Incognito", prominent: true) {
                    settings.doorPaused = false
                    AppDelegate.current?.turnDoor()
                }
            }
        }
    }

    private var headerBar: some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8) {
                TMFlowLayout(spacing: 6) {
                    Text("Pearl Inference Platform").font(.headline)
                    CalmStatusLabel(store.connectionState.badgeTitle, connectionTone, sep: true)
                    CalmStatusLabel(activeProfile.residency.shortBadge, activeProfile.residency == .enterpriseEu ? .ready : .off, sep: true)
                    if activeProfile.viaTor { CalmStatusLabel("Tor", activeTorRunning ? .ready : .attention, sep: true) }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    Button { pendingExternalURL = PearlConstants.dashboardURL } label: { Label("Top Up Credits", systemImage: "arrow.up.right.square") }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize().accessibilityIdentifier("cloak.pearl.topUpButton")
                    Button { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } } label: {
                        Label("Refresh Models", systemImage: "arrow.clockwise")
                    }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(refreshDisabled)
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
        switch store.connectionState {
        case .connected: .ready
        case .probing: .working
        case .unconfigured: .off
        case .keySaved, .networkError: .attention
        case .creditExhausted, .authFailed, .residencyBlocked, .profileBlocked: .blocked
        }
    }

    private var refreshDisabled: Bool {
        !store.hasAPIKey || !activeAllowsCloud || (activeProfile.viaTor && !activeTorRunning) || hasUnappliedCustomResidency
    }

    @ViewBuilder private var connectionSection: some View {
        Section {
            if store.hasAPIKey && !store.replacingKey && store.keyDraft.isEmpty {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    HStack(spacing: 6) {
                        Text("Pearl API Key").lineLimit(1)
                        CalmStatusLabel("Keychain", .ready, truncatable: false, sep: true)
                    }
                } trailing: {
                    TMFlowLayout(spacing: 8) {
                        Button("Test /models") { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } }
                            .controlSize(.small).fixedSize().disabled(store.savingKey || refreshDisabled)
                        Button("Replace") {
                            store.beginReplaceKey()
                            keyFieldFocused = true
                        }.controlSize(.small).fixedSize().disabled(store.savingKey)
                        Button("Remove", role: .destructive) { Task { await store.removeAPIKey(settings: settings) } }
                            .controlSize(.small).fixedSize().disabled(store.savingKey)
                    }
                }
            } else {
                let field = SecureField("Paste sk-prl-infapi-… key", text: $store.keyDraft, prompt: Text("sk-prl-infapi-…"))
                    .labelsHidden().textFieldStyle(.roundedBorder).focused($keyFieldFocused)
                    .onSubmit { Task { await store.saveAPIKey(settings: settings) } }.disabled(store.savingKey)
                let saveBtn = Button("Save Key") { Task { await store.saveAPIKey(settings: settings) } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(store.savingKey || store.keyDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text("Pearl API Key").lineLimit(1)
                } trailing: {
                    HStack(spacing: 8) {
                        field.frame(maxWidth: 240)
                        saveBtn
                        if store.replacingKey {
                            Button("Cancel") { store.cancelReplaceKey() }.controlSize(.small).fixedSize()
                        }
                    }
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
                            .labelsHidden().textFieldStyle(.roundedBorder).frame(maxWidth: 260)
                            .environment(\.layoutDirection, .leftToRight)
                        Button("Apply") { Task { await store.applyResidencyDraft(settings: settings) } }
                            .controlSize(.small).fixedSize()
                        if hasUnappliedCustomResidency {
                            Button("Cancel") { store.cancelResidencyDraft() }.controlSize(.small).fixedSize()
                        }
                    }
                }
                if let urlErr = PearlFormatting.validateCustomHTTPSURL(store.customBaseURLDraft) {
                    Text(verbatim: urlErr).font(.caption).foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                } else if hasUnappliedCustomResidency {
                    Text("Click Apply to activate this custom HTTPS endpoint (prior configuration stays active until saved).")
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
        let countLabel = matched.count == allModels.count
            ? PearlFormatting.formatCount(matched.count, singular: "model", plural: "models")
            : "\(matched.count.formatted()) of \(PearlFormatting.formatCount(allModels.count, singular: "model", plural: "models"))"
        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                TextField("Search live models", text: $store.searchQuery, prompt: Text("Filter dynamic /models catalog…"))
                    .labelsHidden().textFieldStyle(.roundedBorder)
            } trailing: {
                Text(verbatim: countLabel)
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            }

            AdaptiveSegmentedPicker(title: "Capability", selection: $store.capabilityFilter, fixedSegmented: false) {
                Text("All").tag(PearlCapability?.none)
                ForEach(PearlCapability.allCases) { Text($0.badgeLabel).tag(PearlCapability?.some($0)) }
            }
            .controlSize(.small)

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
                    Button("Clear filters") {
                        store.searchQuery = ""
                        store.capabilityFilter = nil
                    }.controlSize(.small).fixedSize()
                }
            } else {
                virtualizedList(count: matched.count, maxHeight: 340) {
                    ForEach(matched) { modelRow($0) }
                }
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
                        if let freshness { Text("· New").font(.caption2.weight(.semibold)).foregroundStyle(Color.accentColor).fixedSize().help(freshness.tooltip).accessibilityLabel("New model. \(freshness.tooltip)") }
                        if let privacy { CalmStatusLabel(privacy.label, privacy.isCurrentlyPrivate ? .ready : .off, symbol: privacy.symbol, truncatable: false, sep: true) }
                    }
                Spacer(minLength: 8)
                Button(isSelected ? "Selected" : "Select") { Task { await store.selectModel(model.id, settings: settings) } }
                    .buttonStyle(isSelected ? .cloakProminent : .cloakPush).controlSize(.small).fixedSize().disabled(isSelected)
            }
            let specs = [
                PearlFormatting.formatContextWindow(model.contextWindow),
                PearlFormatting.formatMaxOutputTokens(model.maxOutputTokens),
                clean(model.quantization),
            ].compactMap { $0 } + model.capabilities.map(\.badgeLabel)
            TMFlowLayout(spacing: 6) {
                Text(verbatim: priceText).font(.caption2.monospacedDigit())
                    .foregroundStyle(priceText == "Pricing unknown" ? .orange : .secondary).fixedSize(horizontal: false, vertical: true)
                if !specs.isEmpty {
                    Text(verbatim: "· \(specs.joined(separator: " · "))")
                        .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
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
                        .disabled(
                            store.streamState.isInFlight || refreshDisabled || selectedModel == nil
                            || visionUnsupported || store.promptDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        )
                    if store.streamState.isInFlight {
                        Button("Stop", role: .destructive) { store.stopActiveRequest() }
                            .controlSize(.small).fixedSize().keyboardShortcut(.escape, modifiers: [])
                            .accessibilityLabel("Stop active Pearl stream").accessibilityIdentifier("cloak.pearl.stopButton")
                    }
                }
            } trailing: {
                if let modelID = clean(activeProfile.selectedModelId) {
                    let missing = activeCatalog != nil && selectedModel == nil
                    Text(verbatim: missing ? "\(modelID) (unavailable)" : modelID)
                        .font(.caption.monospaced()).foregroundStyle(missing ? .orange : .secondary)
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
                if let val = store.lastValidation {
                    CalmStatusLabel(val.valid ? "Valid · Validated by \(val.validatedBy)" : "Invalid (\(val.errors.count.formatted())) · Validated by \(val.validatedBy)", val.valid ? .ready : .blocked)
                }
            }
            if let val = store.lastValidation, !val.errors.isEmpty {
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
                        CalmStatusLabel(selectedModel.supportsVision ? "Vision ready" : "Model lacks Vision", selectedModel.supportsVision ? .ready : .blocked)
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

    private func samplingParamField(_ label: String, text: Binding<String>, a11y: String) -> some View {
        HStack(spacing: 6) {
            Text(label).font(.caption.monospaced()).foregroundStyle(.secondary)
            TextField("auto", text: text)
                .textFieldStyle(.roundedBorder).controlSize(.small).font(.caption.monospacedDigit())
                .frame(minWidth: 68 * scale, maxWidth: 104 * scale).accessibilityLabel(a11y)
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
            if model.supportsTopK { samplingParamField("top_k", text: $store.topKDraft, a11y: "Top K sampling parameter") }
            if model.supportsMinP { samplingParamField("min_p", text: $store.minPDraft, a11y: "Min P sampling parameter") }
        }
    }

    @ViewBuilder private var streamResultView: some View {
        switch store.streamState {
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
                CalmStatusLabel(preCharge ? "Stopped pre-charge (\(code))" : "Failed (\(code))", .blocked)
                Text(verbatim: message).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func resultBox(badge: (String, Tone), content: String, reasoning: String, note: String?) -> some View {
        cardBox {
            TMFlowLayout(spacing: 6) {
                CalmStatusLabel(badge.0, badge.1)
                if let note {
                    Text(verbatim: "· \(note)").font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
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
            if store.toolApprovals.isEmpty {
                Text("No tool calls queued. Read-only calls auto-allow; mutating and high-risk calls require Touch ID / owner approval; secret-bearing arguments are blocked automatically.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                let matchedApprovals = filteredApprovals
                if store.toolApprovals.count > 5 {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        TextField("Filter tool approvals", text: $approvalQuery, prompt: Text("Filter queued approvals…"))
                            .labelsHidden().textFieldStyle(.roundedBorder)
                    } trailing: {
                        Text(verbatim: "\(matchedApprovals.count.formatted()) of \(store.toolApprovals.count.formatted())")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                    }
                }
                if matchedApprovals.isEmpty {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        Text(verbatim: "No tool approvals match \"\(clean(approvalQuery) ?? "")\".")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    } trailing: {
                        Button("Clear filter") { approvalQuery = "" }.controlSize(.small).fixedSize()
                    }
                } else {
                    virtualizedList(count: matchedApprovals.count, maxHeight: 360, spacing: 8) {
                        ForEach(matchedApprovals) { item in
                            let tName = clean(item.toolName) ?? "Unnamed tool"
                            let riskTone: Tone = item.riskTier == .secretBearing
                                ? .blocked
                                : (item.riskTier == .readOnly ? .ready : .attention)
                            cardBox {
                                AdaptiveSplitRow(spacing: 6, verticalSpacing: 4) {
                                    Text(verbatim: tName).font(.callout.monospaced().weight(.semibold))
                                        .lineLimit(1).truncationMode(.middle).frame(minWidth: 0, alignment: .leading)
                                        .environment(\.layoutDirection, .leftToRight).help(tName)
                                } trailing: {
                                    TMFlowLayout(spacing: 6) {
                                        CalmStatusLabel(item.riskTier.label, riskTone)
                                        approvalStatusPill(item.status, sep: true)
                                    }
                                }
                                Text(verbatim: item.reason).font(.caption).foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                                ScrollView(.vertical) {
                                    Text(verbatim: item.canonicalArgsJSON).font(.caption2.monospaced())
                                        .frame(maxWidth: .infinity, alignment: .leading).environment(\.layoutDirection, .leftToRight)
                                }
                                .frame(maxHeight: 96).padding(6)
                                .background(Color(nsColor: .textBackgroundColor).opacity(0.6), in: RoundedRectangle(cornerRadius: 6))
                                if item.status == .pendingApproval {
                                    let approveLabel = store.approvingToolID == item.id
                                        ? "Authenticating…"
                                        : "Approve (Touch ID)"
                                    TMFlowLayout(spacing: 8) {
                                        Button(approveLabel) { Task { await store.approveToolCall(item.id) } }
                                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                            .disabled(store.approvingToolID != nil)
                                        Button("Deny", role: .destructive) { store.denyToolCall(item.id) }
                                            .controlSize(.small).fixedSize()
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func approvalStatusPill(_ status: PearlToolApprovalItem.Status, sep: Bool = false) -> CalmStatusLabel {
        switch status {
        case .pendingApproval: CalmStatusLabel("Needs Approval", .attention, sep: sep)
        case .approved: CalmStatusLabel("Approved", .ready, sep: sep)
        case .denied: CalmStatusLabel("Denied", .off, sep: sep)
        case .blocked: CalmStatusLabel("Blocked", .blocked, sep: sep)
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
                        HStack(spacing: 6) { Text(card.name).font(.callout.weight(.medium)); if isWired { CalmStatusLabel("Wired", .ready, sep: true) } }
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
        let spent = store.spentTodayMicroUSD
        let cap = activeProfile.dailySpendCapMicroUsd
        let progress = PearlFormatting.clampedSpendProgress(spentMicroUSD: spent, capMicroUSD: cap)
        let matchedReceipts = filteredReceipts
        Section("Spend Guardrails & Redacted Audit Receipts") {
            VStack(alignment: .leading, spacing: 6) {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    Text("Estimated Today").font(.callout.weight(.medium))
                } trailing: {
                    let inFlightSuffix = store.inFlightReservedMicroUSD > 0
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
            spendLimitRows
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                TMFlowLayout(spacing: 8) {
                    Button { store.exportReceiptsJSON() } label: { Label("Export Redacted JSON…", systemImage: "square.and.arrow.up") }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        .disabled(store.receipts.isEmpty).accessibilityIdentifier("cloak.pearl.exportReceiptsButton")
                    Button("Clear Receipts", role: .destructive) { Task { await store.clearReceipts() } }
                        .controlSize(.small).fixedSize().disabled(store.receipts.isEmpty)
                        .accessibilityIdentifier("cloak.pearl.clearReceiptsButton")
                }
            } trailing: {
                Text(verbatim: PearlFormatting.formatCount(store.receipts.count, singular: "receipt", plural: "receipts"))
                    .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
            if store.receipts.isEmpty {
                Text("No Pearl receipts recorded yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                if store.receipts.count > 5 {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        TextField("Filter receipts", text: $receiptQuery, prompt: Text("Filter receipts by model, host, or status…"))
                            .labelsHidden().textFieldStyle(.roundedBorder)
                    } trailing: {
                        Text(verbatim: "\(matchedReceipts.count.formatted()) of \(store.receipts.count.formatted())")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                    }
                }
                if matchedReceipts.isEmpty {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        Text(verbatim: "No receipts match \"\(clean(receiptQuery) ?? "")\".")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    } trailing: {
                        Button("Clear filter") { receiptQuery = "" }.controlSize(.small).fixedSize()
                    }
                } else {
                    virtualizedList(count: matchedReceipts.count, maxHeight: 340) {
                        ForEach(matchedReceipts) { r in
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
                                    let isClean = r.status == "completed" && !r.partialStream && !r.clientStopped
                                    CalmStatusLabel(receiptStatusLabel(r), isClean ? .ready : .attention)
                                    if let host = clean(r.endpointHost) {
                                        Text(verbatim: "· \(host)").font(.caption2.monospaced()).foregroundStyle(.secondary)
                                            .lineLimit(1).truncationMode(.middle)
                                            .environment(\.layoutDirection, .leftToRight).help(host)
                                    }
                                    Text(verbatim: "· \(PearlFormatting.formatRelativeTimestamp(r.timestamp))")
                                        .font(.caption2.monospacedDigit()).foregroundStyle(.tertiary)
                                }
                                Text(verbatim: r.redactedSummary).font(.caption2).foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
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

    private func dirtyBinding(_ source: Binding<String>) -> Binding<String> {
        Binding(
            get: { source.wrappedValue },
            set: {
                store.limitsDirty = true
                source.wrappedValue = $0
            }
        )
    }

    private func capRow(
        _ label: String, prompt: String, value: Binding<String>, a11y: String, id: String
    ) -> some View {
        LabeledContent(label) {
            TextField("", text: dirtyBinding(value), prompt: Text(prompt))
                .labelsHidden()
                .textFieldStyle(.roundedBorder)
                .controlSize(.small)
                .font(.caption.monospacedDigit())
                .multilineTextAlignment(.trailing)
                .frame(width: 96 * scale)
                .accessibilityLabel(a11y)
                .accessibilityIdentifier(id)
        }
    }

    @ViewBuilder private var spendLimitRows: some View {
        capRow(
            "Daily Cap (USD)", prompt: "25.00", value: $store.dailyCapDraft,
            a11y: "Daily spend cap in USD", id: "cloak.pearl.dailyCapField"
        )
        .focused($dailyCapFocused)
        capRow(
            "Per-Request Cap (USD)", prompt: "2.00", value: $store.perReqCapDraft,
            a11y: "Per-request spend cap in USD", id: "cloak.pearl.perReqCapField"
        )
        let conc = Binding(
            get: { max(1, min(16, store.concurrencyDraft)) },
            set: {
                store.limitsDirty = true
                store.concurrencyDraft = max(1, min(16, $0))
            }
        )
        Stepper(value: conc, in: 1...16) {
            Text("Max Concurrency: \(conc.wrappedValue)").monospacedDigit()
        }
        .accessibilityIdentifier("cloak.pearl.concurrencyStepper")
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
            Text("Enter 0 to disable a local spend cap.")
                .font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        } trailing: {
            Button("Save Limits") { Task { await store.saveSpendAndConcurrencyPolicy(settings: settings) } }
                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                .accessibilityIdentifier("cloak.pearl.saveLimitsButton")
        }
    }

    @ViewBuilder
    private func virtualizedList<Content: View>(
        count: Int,
        maxHeight: CGFloat = 340,
        spacing: CGFloat = 6,
        @ViewBuilder content: () -> Content
    ) -> some View {
        if count > 5 {
            ScrollView(.vertical) {
                LazyVStack(alignment: .leading, spacing: spacing) { content() }
                    .padding(.trailing, 4)
            }
            .frame(maxHeight: maxHeight * scale)
        } else {
            LazyVStack(alignment: .leading, spacing: spacing) { content() }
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
