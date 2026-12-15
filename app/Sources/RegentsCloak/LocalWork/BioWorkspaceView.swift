import AppKit
import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

struct BioWorkspaceView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    let openNotebook: @MainActor (String) -> Void
    let openDraft: ((String) -> Void)?
    let onExternalURL: (URL) -> Void
    @State private var store: BioStore
    @State private var openlabsLimit = 25
    @State private var identsLimit = 25
    @State private var opsLimit = 20
    @State private var showGovernanceDrawer = false
    @State private var showOpenLabsDraftComposer = false
    @State private var copiedRuntimeSetup = false
    @State private var editingIdentity: ScienceIdentityStatusDTO?
    @State private var identitySecretInput = ""

    init(
        settings: AppSettings,
        supervisor: Supervisor,
        openNotebook: @escaping @MainActor (String) -> Void,
        openDraft: ((String) -> Void)? = nil,
        onExternalURL: @escaping (URL) -> Void
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.openNotebook = openNotebook
        self.openDraft = openDraft
        self.onExternalURL = onExternalURL
        self._store = State(initialValue: BioStore(settings: settings, supervisor: supervisor))
    }

    private var activeSnap: ScienceWorkspaceSnapshotDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.bioBreakTuple?.0 { return mock }
        #endif
        return store.snap
    }

    private var activeLabFiles: [LabFileEntryDTO] {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.bioBreakTuple?.1 { return mock }
        #endif
        return store.labFiles
    }

    private var activeLabRoles: [LabRoleAssignmentDTO] {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.bioBreakExtras?.roles { return mock }
        #endif
        return store.labRoles
    }

    private var activeLabProvenance: [LabProvenanceRecordDTO] {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.bioBreakExtras?.provenance { return mock }
        #endif
        return store.labProvenance
    }

    private var activeResearchPreview: BioResearchPreviewResponseDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.bioBreakExtras?.researchPreview { return mock }
        #endif
        return store.researchPreview
    }

    private var activeStagedPayload: StagedSciencePayloadDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.bioBreakExtras?.stagedPayload { return mock }
        #endif
        return store.stagedPayload
    }

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            headerBar
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if let err = store.errorText {
                        InlineNoticeBanner(err, tone: .blocked, symbol: "exclamationmark.triangle.fill", onDismiss: { store.errorText = nil })
                    }
                    if let note = store.noticeText {
                        InlineNoticeBanner(note, tone: .working, symbol: "checkmark.shield.fill", onDismiss: { store.noticeText = nil })
                    }
                    switch store.selectedSubTab {
                    case .explore: exploreWorkbench
                    case .research:
                        BioEvidenceWorkbenchView(
                            store: store, activeSnap: activeSnap,
                            activeResearchPreview: activeResearchPreview,
                            openNotebook: openNotebook, openDraft: openDraft, onExternalURL: onExternalURL
                        )
                    case .labs:
                        BioMoleculeAirlockView(
                            store: store, activeSnap: activeSnap,
                            activeLabFiles: activeLabFiles,
                            activeLabRoles: activeLabRoles,
                            activeLabProvenance: activeLabProvenance,
                            activeStagedPayload: activeStagedPayload,
                            openNotebook: openNotebook
                        )
                    case .fundingAndIP:
                        BioFundingIPView(
                            store: store, activeSnap: activeSnap, onExternalURL: onExternalURL
                        )
                    }
                    identitiesAndOpsDisclosure
                }
                .padding(18)
                .frame(maxWidth: 1120, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .textSelection(.enabled)
        .sheet(item: $editingIdentity) { ident in
            identityCredentialSheet(ident)
                .applyBreakUILayoutDirection()
        }
        .task { store.refreshLocalEnvChecks() }
        .task(id: syncTaskID) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return }
            #endif
            await store.syncAndLoad()
        }
    }

    private var syncTaskID: [String] {
        var parts = [
            settings.securityProfile.rawValue,
            "\(settings.offlineSessionEnforced)",
            "\(settings.tokenTor)",
            supervisor.torSocket ?? "",
        ]
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        parts.append("\(BreakUIStore.shared.isActive)")
        #endif
        return parts
    }

    private var headerBar: some View {
        @Bindable var store = store
        let gateAllowed = activeSnap?.networkGate.allowed == true
        let viaTor = activeSnap?.networkGate.viaTor == true
        let gateReason = activeSnap?.networkGate.reason.map { ScienceUI.nonEmpty($0, "") } ?? ""
        return VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 12, verticalSpacing: 6) {
                HStack(spacing: 8) {
                    BrandLogoView(asset: .bio, size: 20)
                    BrandLogoView(asset: .molecule, size: 18)
                    Text("Bio & Molecule").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
                    if store.isBusy { ProgressView().controlSize(.small) }
                }
            } trailing: {
                HStack(spacing: 10) {
                    Text(verbatim: store.globalNetworkSummary)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .help("Controlled by Cloak's global Security setting (Local, Tor, or Allow All).")
                    Button {
                        store.refreshLocalEnvChecks()
                        Task { await store.syncAndLoad(clearError: true) }
                    } label: { Image(systemName: "arrow.clockwise") }
                        .buttonStyle(.cloakPush).controlSize(.small).accessibilityLabel("Refresh Bio & Molecule")
                }
            }
            AdaptiveSegmentedPicker(title: "Bio Section", selection: $store.selectedSubTab) {
                ForEach(BioSubTab.allCases) { Text(verbatim: $0.rawValue).tag($0) }
            }
            .accessibilityIdentifier("cloak.bio.subTabs")
        }
        .padding(.horizontal, 18).padding(.vertical, 12).background(.bar.opacity(0.6))
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.header",
                tier: .surface,
                title: "Bio & Molecule Workspace",
                summary: "Science workspace governed strictly by Cloak's global Security Profile. Literature, patents, clinical trials, and benign conformational analysis only.",
                fields: [
                    CloakAgentField("Global Network Mode", store.globalNetworkSummary),
                    CloakAgentField("Gate Allowed", gateAllowed ? (viaTor ? "Yes (Tor)" : "Yes (Direct)") : "No (0 B outbound)"),
                    CloakAgentField("Gate Detail", gateReason.isEmpty ? "Inherited from global Security Profile" : gateReason),
                    CloakAgentField("Safety Boundary", "Literature & Conformational Science Only (binder design, sequence optimization, wet-lab protocols, and pathogen engineering permanently blocked)"),
                ],
                mcpTools: ["cloak_bio_search_research", "cloak_bio_research", "cloak_mol_list_labs", "cloak_science_list_ops"]
            ),
            settings: settings
        )
    }

    @ViewBuilder
    private var exploreWorkbench: some View {
        @Bindable var store = store
        let isLocalOnly = activeSnap?.networkGate.allowed != true
        BioHardwareGaugeStrip(store: store, openNotebook: openNotebook, onExternalURL: onExternalURL)
        BioConformationStudioView(store: store, settings: settings, isLocalOnly: isLocalOnly) { pdbURL, summary in
            Task { await store.openBioEmu2Notebook(pdbURL: pdbURL, summary: summary, onOpenNotebook: openNotebook) }
        }
        openLabsIndexSection
    }

    private var openLabsIndexSection: some View {
        @Bindable var store = store
        let projects = activeSnap?.openlabs ?? []
        return VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text("OpenLabs Index").font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    Text(verbatim: ScienceUI.plural(projects.count, "study", "studies"))
                        .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                    Button(showOpenLabsDraftComposer ? "Cancel" : "New Draft") {
                        showOpenLabsDraftComposer.toggle()
                    }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            if showOpenLabsDraftComposer {
                openLabsDraftCard
            }
            if projects.isEmpty {
                ScienceUI.wrappedNote("No OpenLabs projects loaded yet.")
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
                    ForEach(projects.prefix(openlabsLimit)) { proj in
                        OpenLabsExploreCard(
                            project: proj,
                            settings: settings,
                            isBusy: store.isBusy,
                            onAnalyze: {
                                Task {
                                    await store.analyzeInNotebook(
                                        title: ScienceUI.nonEmpty(proj.title, "Bio Analysis"),
                                        summary: proj.hypothesisSummary,
                                        citations: ["OpenLabs: \(proj.projectId) (\(proj.browserUrl))"],
                                        onOpenNotebook: openNotebook
                                    )
                                }
                            },
                            onExternalURL: onExternalURL
                        )
                    }
                }
                BioPagedFooter(total: projects.count, limit: $openlabsLimit, step: 25, noun: "studies")
            }
        }
    }

    private var openLabsDraftCard: some View {
        @Bindable var store = store
        let canScan = !store.openLabsDraftTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.openLabsDraftBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return VStack(alignment: .leading, spacing: 8) {
            Text("New OpenLabs Draft").font(.subheadline.weight(.semibold))
            TextField("Study or hypothesis title…", text: $store.openLabsDraftTitle)
                .textFieldStyle(.roundedBorder).font(.callout)
            TextEditor(text: $store.openLabsDraftBody)
                .font(.caption).scrollContentBackground(.hidden).frame(minHeight: 72, maxHeight: 140)
                .cloakTextWell(cornerRadius: 6)
            TextField("Citations (comma- or newline-separated DOIs or URLs)", text: $store.openLabsDraftCitations)
                .textFieldStyle(.roundedBorder).font(.caption)
            TMFlowLayout(spacing: 8) {
                Button("Check Draft") { Task { await store.stageOpenLabsDraft() } }
                    .buttonStyle(.cloakProminent).controlSize(.small)
                    .disabled(!canScan || store.isBusy)
                ScienceUI.wrappedNote("Checks for secrets and private terms on this Mac before opening OpenLabs in your browser.")
            }
            if let draft = store.stagedOpenLabsDraft ?? activeSnap?.openlabsDrafts?.first {
                AppleSettingsGroup {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(spacing: 8) {
                            Text(verbatim: draft.title).font(.callout.weight(.medium)).lineLimit(1)
                            Spacer(minLength: 8)
                            Text(draft.readyForReview ? "Ready" : "Held back")
                                .font(.caption.weight(.medium))
                                .foregroundStyle(draft.readyForReview ? Color.green : Color.red)
                        }
                        Text("Fingerprint verified locally")
                            .font(.caption).foregroundStyle(.secondary)
                            .help("SHA-256: \(draft.frozenSha256)")
                        TMFlowLayout(spacing: 10) {
                            Button("Save for Review") { Task { await store.proposeOpenLabsDraft(draft) } }
                                .buttonStyle(.cloakPush).controlSize(.small)
                                .disabled(!draft.readyForReview || store.isBusy)
                            if draft.readyForReview, let url = URL(string: draft.browserUrl), url.scheme == "https" {
                                AppleBlueLink(title: "Copy & Open OpenLabs", external: true) {
                                    NSPasteboard.general.clearContents()
                                    NSPasteboard.general.setString(draft.disclosure?.exactPreview ?? draft.body, forType: .string)
                                    store.noticeText = "Copied OpenLabs draft to clipboard."
                                    onExternalURL(url)
                                }
                            }
                        }
                    }
                    .padding(12)
                }
            }
        }
        .bioCard(pad: 14, radius: 10, fill: 0.035)
    }

    private var identitiesAndOpsDisclosure: some View {
        let ops = activeSnap?.operations ?? []
        let idents = activeSnap?.identities ?? []
        let setupCmd = "uv tool install marimo==0.26.1 && uv pip install mlx bioemu"
        let readyCount = store.envChecks.filter(\.ready).count
        return AppleSettingsGroup {
            Button {
                showGovernanceDrawer.toggle()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: showGovernanceDrawer ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold)).foregroundStyle(.secondary).frame(width: 12)
                    Text("Setup, Keys & Activity")
                        .font(.callout.weight(.medium))
                    Spacer(minLength: 4)
                    Text(verbatim: "\(ScienceUI.plural(idents.count, "key", "keys")) · \(ScienceUI.plural(ops.count, "item", "items"))")
                        .font(.callout).foregroundStyle(.secondary).monospacedDigit()
                }
                .padding(.horizontal, 14).padding(.vertical, 11)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if showGovernanceDrawer {
                Divider()
                VStack(alignment: .leading, spacing: 0) {
                    AppleSettingsRow(
                        "Local Science Runtime",
                        subtitle: store.envChecks.map { "\($0.name) (\($0.ready ? "Ready" : "Not installed"))" }.joined(separator: " · ")
                    ) {
                        HStack(spacing: 8) {
                            Text(verbatim: "\(readyCount)/\(store.envChecks.count) ready")
                                .font(.callout).foregroundStyle(.secondary).monospacedDigit()
                            Button(copiedRuntimeSetup ? "Copied" : "Copy Setup") {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(setupCmd, forType: .string)
                                copiedRuntimeSetup = true
                            }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .help(setupCmd)
                        }
                    }
                    Divider().padding(.leading, 14)
                    ForEach(Array(idents.prefix(identsLimit).enumerated()), id: \.element.id) { idx, ident in
                        if idx > 0 { Divider().padding(.leading, 14) }
                        let identLabel = ScienceUI.singleLine(ident.label, ident.kind)
                        let hintText = ScienceUI.nonEmpty(ident.configuredHint ?? "", ident.configured ? "Saved locally" : "Not configured")
                        AppleSettingsRow(
                            identLabel,
                            subtitle: hintText
                        ) {
                            HStack(spacing: 8) {
                                Text(ident.configured ? "Set" : "Not set")
                                    .font(.callout).foregroundStyle(.secondary)
                                if ident.configurableInGui == true {
                                    Button(ident.configured ? "Edit…" : "Set…") {
                                        identitySecretInput = ""
                                        editingIdentity = ident
                                    }.buttonStyle(.cloakPush).controlSize(.small)
                                    if ident.configured {
                                        Button("Clear") { Task { await store.clearIdentity(kind: ident.kind) } }
                                            .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                                    }
                                }
                            }
                        }
                    }
                    if idents.count > identsLimit {
                        BioPagedFooter(total: idents.count, limit: $identsLimit, step: 25, noun: "keys")
                            .padding(.horizontal, 14).padding(.vertical, 8)
                    }
                    Divider()
                    if ops.isEmpty {
                        Text("No pending actions.")
                            .font(.caption).foregroundStyle(.secondary)
                            .padding(.horizontal, 14).padding(.vertical, 10)
                    } else {
                        ForEach(Array(ops.prefix(opsLimit).enumerated()), id: \.element.id) { idx, op in
                            if idx > 0 { Divider().padding(.leading, 14) }
                            let phase = ScienceUI.opPhaseStatus(op.phase)
                            AppleSettingsRow(
                                ScienceUI.singleLine(op.summary, op.opId),
                                subtitle: ScienceUI.nonEmpty(op.exactEffect, "Fingerprint \(op.payloadSha256.prefix(12))…")
                            ) {
                                HStack(spacing: 8) {
                                    Text(verbatim: phase.title)
                                        .font(.caption)
                                        .foregroundStyle(op.phase == "prepared" ? Color.orange : .secondary)
                                    if op.phase == "prepared" {
                                        Button("Approve") { Task { await store.approveOperation(op) } }
                                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                                            .disabled(store.isBusy)
                                    }
                                    if op.phase == "reconciling" || op.phase == "challengeRequested" {
                                        Button("Mark Failed") { Task { await store.reconcileOperation(op, remoteCompleted: false) } }
                                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                            .disabled(store.isBusy)
                                    }
                                    if op.phase == "prepared" || op.phase == "approved" || op.phase == "reconciling" || op.phase == "challengeRequested" {
                                        Button("Cancel") { Task { await store.cancelOperation(opID: op.opId) } }
                                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                            .disabled(store.isBusy)
                                    }
                                }
                            }
                        }
                        if ops.count > opsLimit {
                            BioPagedFooter(total: ops.count, limit: $opsLimit, step: 20, noun: "actions")
                                .padding(.horizontal, 14).padding(.vertical, 8)
                        }
                    }
                }
            }
        }
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.governance.identities",
                tier: .group,
                title: "Isolated Identities & Operation Journal",
                summary: "5 isolated identities (owner-only 0600 custody, never exposed to MCP) and crash-safe durable operation journal.",
                fields: [
                    CloakAgentField("Identities", "\(idents.count)"),
                    CloakAgentField("Journal Ops", "\(ops.count)"),
                    CloakAgentField("Owner Signing Gate", "Touch ID / OwnerAuth (bypassGrace: true)"),
                ],
                mcpTools: ["cloak_science_list_ops", "cloak_science_get_op", "cloak_science_reconcile_op"]
            ),
            settings: settings
        )
    }

    private func identityCredentialSheet(_ ident: ScienceIdentityStatusDTO) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(verbatim: ident.label).font(.headline)
            ScienceUI.wrappedNote("Stored owner-only (0600) in Cloak's local science vault. Never returned to MCP tools or connected agents.")
            SecureField("Paste API key or contributor token…", text: $identitySecretInput)
                .textFieldStyle(.roundedBorder)
                .environment(\.layoutDirection, .leftToRight)
            if let err = store.errorText {
                ScienceUI.wrappedNote(err, color: .red)
            }
            HStack {
                Spacer()
                Button("Cancel") {
                    identitySecretInput = ""
                    editingIdentity = nil
                }.buttonStyle(.cloakPush)
                Button("Save Locally") {
                    let raw = identitySecretInput
                    let kind = ident.kind
                    Task {
                        if await store.configureIdentity(kind: kind, secret: raw) {
                            identitySecretInput = ""
                            editingIdentity = nil
                        }
                    }
                }
                .buttonStyle(.cloakProminent)
                .disabled(identitySecretInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
            }
        }
        .padding(18)
        .frame(minWidth: 380, maxWidth: 460)
        .textSelection(.enabled)
    }
}

struct BioPagedFooter: View {
    let total: Int; @Binding var limit: Int; let step: Int; let noun: String
    var body: some View {
        if total > step {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text(verbatim: "Showing \(min(limit, total).formatted()) of \(total.formatted()) \(noun)")
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    PagedListFooter(total: total, visible: $limit, step: step, style: .push)
                    if limit > step { Button("Show fewer") { limit = step }.buttonStyle(.cloakPush).controlSize(.small) }
                }
            }
        }
    }
}

extension View {
    func bioCard(pad: CGFloat = 14, radius: CGFloat = 12, fill: Double = 0.025, stroke: Double = 0.08) -> some View {
        padding(pad).frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(fill), in: RoundedRectangle(cornerRadius: radius, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).strokeBorder(Color.primary.opacity(stroke), lineWidth: 0.75))
    }
}

private struct OpenLabsExploreCard: View {
    let project: OpenLabsProjectDTO
    let settings: AppSettings
    let isBusy: Bool
    let onAnalyze: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    var body: some View {
        let title = ScienceUI.singleLine(project.title, "Untitled Project")
        let summary = ScienceUI.nonEmpty(project.hypothesisSummary, "")
        let ev = ScienceUI.evidenceStatus(project.evidenceState)
        let citeCount = Int(project.citationCount)
        VStack(alignment: .leading, spacing: 8) {
            Text(verbatim: title).font(.callout.weight(.semibold)).lineLimit(2).truncationMode(.tail).help(title)
            if !summary.isEmpty { ScienceUI.wrappedNote(summary, lineLimit: 3).help(summary) }
            Text(verbatim: ScienceUI.compactPlural(citeCount, "citation", "citations"))
                .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                .help(ScienceUI.plural(citeCount, "citation", "citations"))
            Spacer(minLength: 2)
            HStack(spacing: 12) {
                Button("Open Notebook", action: onAnalyze).buttonStyle(.cloakPush).controlSize(.small).disabled(isBusy)
                if let url = URL(string: project.browserUrl), url.scheme == "https" {
                    AppleBlueLink(title: "OpenLabs", external: true) { onExternalURL(url) }
                }
            }
        }
        .bioCard(pad: 14, radius: 10, fill: isHovered ? 0.05 : 0.035)
        .onHover { isHovered = $0 }
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.explore.study.\(project.projectId)",
                tier: .row,
                title: title,
                summary: "OpenLabs Index catalog entry.",
                fields: [
                    CloakAgentField("Project ID", project.projectId, monospaced: true),
                    CloakAgentField("Evidence Grade", ev.title),
                    CloakAgentField("Citations", "\(project.citationCount)"),
                    CloakAgentField("Browser URL", project.browserUrl, monospaced: true),
                ],
                mcpTools: ["cloak_bio_get_project", "cloak_bio_search_research", "cloak_notebook_create"]
            ),
            settings: settings
        )
    }
}
