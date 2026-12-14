import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

struct PearlWorkspaceView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    @State private var store = PearlStore()
    @State private var showReasoning = false
    @State private var modelDisplayLimit = 50
    @State private var receiptDisplayLimit = 25
    @State private var pendingExternalURL: URL?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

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
        .task(id: "\(settings.effectiveSecurityProfile.rawValue)-\(settings.offlineSessionEnforced)") { await store.loadInitial(settings: settings) }
        .sheet(item: Binding<PearlExternalURL?>(
            get: { pendingExternalURL.map(PearlExternalURL.init) },
            set: { pendingExternalURL = $0?.url }
        )) { item in
            ExternalBrowserConfirmSheet(url: item.url, onConfirm: { NSWorkspace.shared.open(item.url) }, onClose: { pendingExternalURL = nil })
        }
    }

    @ViewBuilder private var bannersSection: some View {
        if settings.offlineSessionEnforced {
            Section {
                HStack(spacing: 8) {
                    Label("Strict Offline Session is active — Pearl cloud requests are paused until you end the offline session.", systemImage: "wifi.slash")
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    Button("Connections…") { AppDelegate.current?.showSettings(on: .general) }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                }
            }
        } else if !settings.effectiveSecurityProfile.allowsTokenInference {
            Section {
                HStack(spacing: 8) {
                    Label(settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"), systemImage: "hand.raised.fill")
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    Button("Connections…") { AppDelegate.current?.showSettings(on: .general) }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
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
        let titleGroup = TMFlowLayout(spacing: 8) {
            Text("Pearl Inference Platform").font(.headline)
            StatusPill(activeConnState.badgeTitle, connectionTone)
            StatusPill(activeProfile.residency.shortBadge, activeProfile.residency == .enterpriseEu ? .ready : .working)
            if activeProfile.viaTor { StatusPill("Tor", supervisor.torSocket != nil ? .ready : .attention) }
        }
        let actions = HStack(spacing: 8) {
            Button { pendingExternalURL = PearlConstants.dashboardURL } label: {
                Label("Top Up Credits", systemImage: "arrow.up.right.square")
            }
            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
            .accessibilityIdentifier("cloak.pearl.topUpButton")

            Button { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } } label: {
                Label("Refresh Models", systemImage: "arrow.clockwise")
            }
            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
            .disabled(!activeHasKey || !settings.effectiveSecurityProfile.allowsTokenInference)
            .accessibilityIdentifier("cloak.pearl.refreshModels")
        }
        return VStack(alignment: .leading, spacing: 6) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { titleGroup; Spacer(minLength: 8); actions }
                VStack(alignment: .leading, spacing: 8) { titleGroup; actions }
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
                let left = HStack(spacing: 8) { Text("Pearl API Key").lineLimit(1); StatusPill("Keychain", .ready).fixedSize() }
                let btns = HStack(spacing: 8) {
                    Button("Test /models") { Task { await store.testConnectionAndRefreshCatalog(settings: settings) } }
                        .controlSize(.small).fixedSize().disabled(store.savingKey || !settings.effectiveSecurityProfile.allowsTokenInference)
                    Button("Remove", role: .destructive) { Task { await store.removeAPIKey(settings: settings) } }
                        .controlSize(.small).fixedSize().disabled(store.savingKey)
                }
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { left; Spacer(minLength: 8); btns }
                    VStack(alignment: .leading, spacing: 6) { left; btns }
                }
            } else {
                let field = SecureField("Paste sk-prl-infapi-… key", text: $store.keyDraft, prompt: Text("sk-prl-infapi-…"))
                    .labelsHidden().textFieldStyle(.roundedBorder)
                    .onSubmit { Task { await store.saveAPIKey(settings: settings) } }.disabled(store.savingKey)
                let saveBtn = Button("Save Key") { Task { await store.saveAPIKey(settings: settings) } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(store.savingKey || store.keyDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { Text("Pearl API Key").lineLimit(1); Spacer(minLength: 8); field.frame(minWidth: 160, maxWidth: 260); saveBtn }
                    VStack(alignment: .leading, spacing: 6) { Text("Pearl API Key"); HStack(spacing: 8) { field; saveBtn } }
                }
            }

            if case .creditExhausted(let msg) = activeConnState {
                HStack(spacing: 8) {
                    Text(verbatim: "HTTP 402 Credit Exhausted: \(msg)").font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    Button("Top Up at Pearl…") { pendingExternalURL = PearlConstants.dashboardURL }
                        .buttonStyle(.cloakProminent).tint(.orange).controlSize(.small).fixedSize()
                }
            }

            Picker("Residency Endpoint", selection: $store.profile.residency) {
                ForEach(PearlResidency.allCases) { Text($0.title).tag($0) }
            }.onChange(of: store.profile.residency) { _, _ in Task { await store.saveProfile(settings: settings) } }

            if store.profile.residency == .enterpriseCustom {
                LabeledContent("Enterprise HTTPS Base URL") {
                    HStack(spacing: 6) {
                        TextField("", text: Binding(get: { store.profile.customBaseUrl ?? "" }, set: { store.profile.customBaseUrl = $0 }), prompt: Text("https://inference.example.com/v1"))
                            .labelsHidden().textFieldStyle(.roundedBorder).frame(minWidth: 180, maxWidth: 280)
                        Button("Apply") { Task { await store.saveProfile(settings: settings) } }.controlSize(.small).fixedSize()
                    }
                }
                if let urlErr = PearlFormatting.validateCustomHTTPSURL(store.profile.customBaseUrl ?? "") {
                    Text(verbatim: urlErr).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
            }

            Picker("Store Prompts Declaration", selection: $store.profile.storePrompts) {
                ForEach(PearlStorePromptsPosture.allCases) { Text($0.pickerTitle).tag($0) }
            }.onChange(of: store.profile.storePrompts) { _, _ in Task { await store.saveProfile(settings: settings) } }

            Toggle("Route Pearl requests through Tor (fail-closed if Tor stopped)", isOn: $store.profile.viaTor)
                .onChange(of: store.profile.viaTor) { _, _ in Task { await store.saveProfile(settings: settings) } }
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
            let searchField = TextField("Search live models", text: $store.searchQuery, prompt: Text("Filter dynamic /models catalog…"))
                .labelsHidden().textFieldStyle(.roundedBorder)
            let countLabel = Text(verbatim: "Showing \(visible.count.formatted()) of \(PearlFormatting.formatCount(matched.count, singular: "model", plural: "models"))")
                .font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { searchField; countLabel }
                VStack(alignment: .leading, spacing: 6) { searchField; countLabel }
            }

            TMFlowLayout(spacing: 6) {
                capabilityPill(nil, label: "All")
                ForEach(PearlCapability.allCases) { capabilityPill($0, label: $0.badgeLabel) }
            }

            if allModels.isEmpty {
                Text("No models cached yet. Save a Pearl API key and click Refresh Models to load the live GET /models catalog (zero hardcoded models).")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else if matched.isEmpty {
                Text(verbatim: "No models match \"\(store.searchQuery)\".").font(.caption).foregroundStyle(.secondary)
            } else {
                LazyVStack(alignment: .leading, spacing: 6) { ForEach(visible) { modelRow($0) } }
                if matched.count > modelDisplayLimit {
                    Button("Show more (\(matched.count - modelDisplayLimit) remaining)") { modelDisplayLimit += 50 }.controlSize(.small)
                }
            }
        } header: {
            Text("Dynamic Model Catalog (GET /models)")
        } footer: {
            if let snap = activeCatalog {
                Text(verbatim: "Origin: \(snap.endpointOrigin) · Updated \(PearlFormatting.formatRelativeTimestamp(snap.fetchedAt)) · Explicit selection only (zero silent fallback).")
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
        let priceText = PearlFormatting.formatPricingPair(input: model.inputUsdPerMtok, output: model.outputUsdPerMtok)
        return cardBox(highlighted: isSelected) {
            HStack(spacing: 8) {
                Text(verbatim: model.id).font(.callout.monospaced().weight(isSelected ? .semibold : .regular))
                    .lineLimit(1).truncationMode(.middle).help(model.id)
                Spacer(minLength: 8)
                Button(isSelected ? "Selected" : "Select") { Task { await store.selectModel(model.id, settings: settings) } }
                    .buttonStyle(isSelected ? .cloakProminent : .cloakPush).controlSize(.small).fixedSize().disabled(isSelected)
            }
            TMFlowLayout(spacing: 6) {
                Text(verbatim: priceText).font(.caption2.monospacedDigit())
                    .foregroundStyle(priceText == "Pricing unknown" ? .orange : .secondary).fixedSize(horizontal: true, vertical: false)
                if let ctx = PearlFormatting.formatContextWindow(model.contextWindow) { StatusPill(ctx, .off) }
                ForEach(model.capabilities) { StatusPill($0.badgeLabel, .working) }
            }
        }
    }

    @ViewBuilder private var playgroundAndValidationSection: some View {
        Section("Inference, Reasoning & Structured JSON") {
            TextField("Optional system prompt (stable prefix)", text: $store.systemPromptDraft).textFieldStyle(.roundedBorder)
            codeEditor($store.promptDraft, minHeight: 64, monospaced: false)
            TextField("Optional inline vision image (data:image/...;base64,…)", text: $store.visionDataURIDraft)
                .textFieldStyle(.roundedBorder).font(.caption.monospaced())
            if let visionErr = PearlFormatting.validateInlineVisionDataURI(store.visionDataURIDraft) {
                Text(verbatim: visionErr).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                Button("Send via Pearl") { Task { await store.sendPrompt(settings: settings) } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(activeStream.isInFlight || !settings.effectiveSecurityProfile.allowsTokenInference || store.promptDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                if activeStream.isInFlight {
                    Button("Stop", role: .destructive) { store.stopActiveRequest() }.controlSize(.small).fixedSize()
                }
                Spacer()
                if let modelID = activeProfile.selectedModelId, !modelID.isEmpty {
                    Text(verbatim: modelID).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(modelID)
                } else {
                    Text("No model selected").font(.caption).foregroundStyle(.orange)
                }
            }
            streamResultView

            Divider()
            Text("Local JSON Schema Validator (Validated by Cloak)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            codeEditor($store.jsonCandidateDraft)
            codeEditor($store.jsonSchemaDraft)
            HStack(spacing: 8) {
                Button("Validate JSON Locally") { Task { await store.validateLocalJSON() } }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                if let val = activeValidation {
                    StatusPill(val.valid ? "Valid · Validated by \(val.validatedBy)" : "Invalid (\(val.errors.count))", val.valid ? .ready : .blocked)
                }
            }
            if let val = activeValidation, !val.errors.isEmpty {
                ForEach(val.errors.prefix(5)) { err in
                    Text(verbatim: "\(err.path): \(err.message)").font(.caption2.monospaced()).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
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
            HStack(spacing: 8) {
                StatusPill(badge.0, badge.1)
                if let note { Text(verbatim: note).font(.caption2.monospacedDigit()).foregroundStyle(.secondary) }
            }
            if !reasoning.isEmpty {
                DisclosureGroup("Reasoning trace (excluded from multi-turn history)", isExpanded: $showReasoning) {
                    Text(verbatim: reasoning).font(.caption.monospaced()).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 4)
                }.font(.caption)
            }
            if !content.isEmpty { Text(verbatim: content).font(.callout).fixedSize(horizontal: false, vertical: true) }
        }
    }

    @ViewBuilder private var toolApprovalQueueSection: some View {
        Section("Safe Tool-Call Gate & Approval Queue") {
            HStack(spacing: 8) {
                TextField("Tool name", text: $store.toolNameDraft).textFieldStyle(.roundedBorder).frame(maxWidth: 180)
                TextField("JSON arguments", text: $store.toolArgsDraft).textFieldStyle(.roundedBorder).font(.caption.monospaced())
                Button("Check Gate") { Task { await store.evaluateToolCall() } }.buttonStyle(.cloakPush).controlSize(.small).fixedSize()
            }
            if activeApprovals.isEmpty {
                Text("No tool calls queued. Read-only calls auto-allow; mutating and high-risk calls require Touch ID / owner approval; secret-bearing arguments are blocked fail-closed.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(activeApprovals.prefix(20)) { item in
                        cardBox {
                            HStack(spacing: 6) {
                                Text(verbatim: item.toolName).font(.callout.monospaced().weight(.semibold)).lineLimit(1).truncationMode(.middle)
                                StatusPill(item.riskTier.label, item.riskTier == .readOnly ? .ready : .attention)
                                Spacer(minLength: 4)
                                approvalStatusPill(item.status)
                            }
                            Text(verbatim: item.reason).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            ScrollView(.vertical) {
                                Text(verbatim: item.canonicalArgsJSON).font(.caption2.monospaced()).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .frame(maxHeight: 96).padding(6)
                            .background(Color(nsColor: .textBackgroundColor).opacity(0.6), in: RoundedRectangle(cornerRadius: 6))
                            if item.status == .pendingApproval {
                                HStack(spacing: 8) {
                                    Button("Approve (Touch ID)") { Task { await store.approveToolCall(item.id) } }
                                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                    Button("Deny", role: .destructive) { store.denyToolCall(item.id) }.controlSize(.small).fixedSize()
                                }
                            }
                        }
                    }
                }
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
                let left = VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(card.name).font(.callout.weight(.medium))
                        if isWired { StatusPill("Wired", .ready) }
                    }
                    Text(card.summary).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                let action = Button(isWired ? "Disconnect" : (busy ? "Wiring…" : "Connect via Cloak"), role: isWired ? .destructive : nil) {
                    Task { await store.toggleCodingAgent(id: card.id, name: card.name) }
                }
                .buttonStyle(isWired ? .cloakPush : .cloakProminent)
                .controlSize(.small).fixedSize().disabled(busy)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { left; Spacer(minLength: 8); action }
                    VStack(alignment: .leading, spacing: 6) { left; action }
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
                HStack(spacing: 8) {
                    Text("Estimated Today").font(.callout.weight(.medium))
                    Spacer(minLength: 8)
                    Text(verbatim: "\(PearlFormatting.formatMicroUSD(spent)) / \(PearlFormatting.formatMicroUSD(cap))")
                        .font(.callout.monospacedDigit()).fixedSize(horizontal: true, vertical: false)
                }
                ProgressView(value: progress).tint(progress >= 0.8 ? .orange : .accentColor)
                Text("Local spend caps are advisory estimates on this Mac; Pearl enforces prepaid USD credits authoritatively (HTTP 402).")
                    .font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if visibleReceipts.isEmpty {
                Text("No Pearl receipts recorded yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                LazyVStack(alignment: .leading, spacing: 6) {
                    ForEach(visibleReceipts) { r in
                        cardBox {
                            HStack(spacing: 8) {
                                Text(verbatim: r.modelId).font(.caption.monospaced().weight(.medium))
                                    .lineLimit(1).truncationMode(.middle).help(r.modelId)
                                Spacer(minLength: 6)
                                Text(verbatim: PearlFormatting.formatMicroUSD(r.estimatedMicroUsd))
                                    .font(.caption.monospacedDigit()).fixedSize(horizontal: true, vertical: false)
                            }
                            TMFlowLayout(spacing: 6) {
                                StatusPill(r.clientStopped ? "Client stopped" : (r.partialStream ? "Partial stream" : r.status), r.status == "completed" ? .ready : .attention)
                                Text(verbatim: r.endpointHost).font(.caption2.monospaced()).foregroundStyle(.secondary)
                                Text(verbatim: PearlFormatting.formatRelativeTimestamp(r.timestamp)).font(.caption2).foregroundStyle(.tertiary)
                            }
                            Text(verbatim: r.redactedSummary).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                if activeReceipts.count > receiptDisplayLimit {
                    Button("Show more receipts (\(activeReceipts.count - receiptDisplayLimit) remaining)") { receiptDisplayLimit += 25 }.controlSize(.small)
                }
            }
        }
    }

    private func codeEditor(_ text: Binding<String>, minHeight: CGFloat = 48, monospaced: Bool = true) -> some View {
        TextEditor(text: text)
            .font(monospaced ? .caption.monospaced() : .callout)
            .frame(minHeight: minHeight)
            .padding(4)
            .background(Color(nsColor: .textBackgroundColor).opacity(0.6), in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.primary.opacity(0.14), lineWidth: 0.75))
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
