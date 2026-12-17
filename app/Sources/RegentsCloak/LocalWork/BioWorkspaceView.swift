import AppKit
import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

struct BioWorkspaceView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    let isVisible: Bool
    let openNotebook: @MainActor (String) -> Void
    let openDraft: ((String) -> Void)?
    let onExternalURL: (URL) -> Void
    @State private var store: BioStore
    @State private var openlabsQuery = ""
    @State private var opsQuery = ""
    @State private var showGovernanceDrawer = false
    @State private var showOpenLabsDraftComposer = false
    @State private var copiedRuntimeSetup = false
    @State private var editingIdentity: ScienceIdentityStatusDTO?
    @State private var identitySecretInput = ""

    init(
        settings: AppSettings,
        supervisor: Supervisor,
        isVisible: Bool = true,
        openNotebook: @escaping @MainActor (String) -> Void,
        openDraft: ((String) -> Void)? = nil,
        onExternalURL: @escaping (URL) -> Void
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.isVisible = isVisible
        self.openNotebook = openNotebook
        self.openDraft = openDraft
        self.onExternalURL = onExternalURL
        self._store = State(initialValue: BioStore(settings: settings, supervisor: supervisor))
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private var activeSnap: ScienceWorkspaceSnapshotDTO? { BreakUIStore.shared.bioBreakTuple?.0 ?? store.snap }
    private var activeLabFiles: [LabFileEntryDTO] { BreakUIStore.shared.bioBreakTuple?.1 ?? store.labFiles }
    private var activeLabRoles: [LabRoleAssignmentDTO] { BreakUIStore.shared.bioBreakExtras?.roles ?? store.labRoles }
    private var activeLabProvenance: [LabProvenanceRecordDTO] { BreakUIStore.shared.bioBreakExtras?.provenance ?? store.labProvenance }
    private var activeResearchPreview: BioResearchPreviewResponseDTO? {
        BreakUIStore.shared.bioBreakExtras?.researchPreview ?? store.researchPreview
    }
    private var activeStagedPayload: StagedSciencePayloadDTO? { BreakUIStore.shared.bioBreakExtras?.stagedPayload ?? store.stagedPayload }
    #else
    private var activeSnap: ScienceWorkspaceSnapshotDTO? { store.snap }
    private var activeLabFiles: [LabFileEntryDTO] { store.labFiles }
    private var activeLabRoles: [LabRoleAssignmentDTO] { store.labRoles }
    private var activeLabProvenance: [LabProvenanceRecordDTO] { store.labProvenance }
    private var activeResearchPreview: BioResearchPreviewResponseDTO? { store.researchPreview }
    private var activeStagedPayload: StagedSciencePayloadDTO? { store.stagedPayload }
    #endif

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
                    pendingActionsBanner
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
        .task(id: isVisible) {
            if isVisible { store.refreshLocalEnvChecks() }
        }
        .task(id: syncTaskID) {
            guard isVisible else { return }
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return }
            #endif
            await store.syncAndLoad()
        }
        .onReceive(NotificationCenter.default.publisher(for: .cloakScienceDomainUpdated)) { _ in
            guard isVisible else { return }
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return }
            #endif
            Task { await store.syncAndLoad() }
        }
    }

    private var syncTaskID: [String] {
        var parts = [
            "\(isVisible)",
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
                TMFlowLayout(spacing: 8) {
                    Text(verbatim: store.globalNetworkSummary)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .help("Controlled by Cloak's global Security setting (Local, Tor, or Allow All).")
                    Menu {
                        ForEach(ScienceUI.agentWorkflows) { wf in
                            if let openDraft {
                                Button("Chat: \(wf.title)") { openDraft(wf.prompt) }
                            }
                            Button("Copy Prompt: \(wf.title)") {
                                Clipboard.copy(wf.prompt)
                                store.setNotice("Copied '\(wf.title)' prompt for Claude Code / Codex.")
                            }
                        }
                    } label: {
                        Label("Agent", systemImage: "sparkles")
                    }
                    .controlSize(.small)
                    .help("Launch or copy local Cloak Agent & Incognito scientific workflows.")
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
        BioConformationStudioView(
            store: store,
            settings: settings,
            isLocalOnly: isLocalOnly,
            isVisible: isVisible,
            openBioEmu2Notebook: { pdbURL, summary in
                Task { await store.openBioEmu2Notebook(pdbURL: pdbURL, summary: summary, onOpenNotebook: openNotebook) }
            },
            onStageToAirlock: { pdbURL in
                store.selectedSubTab = .labs
                Task { await store.stageLabFile(at: pdbURL) }
            }
        )
        openLabsIndexSection
    }

    private var openLabsIndexSection: some View {
        @Bindable var store = store
        let allProjects = activeSnap?.openlabs ?? []
        let projects = allProjects.filter {
            ScienceUI.filterMatches(openlabsQuery, in: [$0.title, $0.hypothesisSummary, $0.projectId])
        }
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
            if allProjects.count > 4 {
                TextField("Filter OpenLabs studies…", text: $openlabsQuery)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)
            }
            if showOpenLabsDraftComposer {
                openLabsDraftCard
            }
            if projects.isEmpty {
                ScienceUI.wrappedNote(
                    allProjects.isEmpty
                        ? "No OpenLabs projects loaded yet."
                        : "No OpenLabs studies match '\(openlabsQuery)'."
                )
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
                    ForEach(projects) { proj in
                        OpenLabsExploreCard(
                            project: proj,
                            settings: settings,
                            isBusy: store.isBusy,
                            onAnalyze: {
                                Task { await store.analyzeOpenLabsProject(proj, onOpenNotebook: openNotebook) }
                            },
                            onExternalURL: onExternalURL
                        )
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var pendingActionsBanner: some View {
        let actionable = (activeSnap?.operations ?? []).filter { op in
            op.phase == "prepared"
                || op.phase == "reconciling"
                || op.phase == "challengeRequested"
                || (op.phase == "approved" && op.kind == "stageOpenLabsPost")
        }
        if !actionable.isEmpty {
            AppleSettingsGroup {
                VStack(alignment: .leading, spacing: 0) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                        HStack(spacing: 6) {
                            Image(systemName: "person.badge.shield.checkmark")
                                .font(.callout)
                                .foregroundStyle(.orange)
                            Text(verbatim: "Pending Approval (\(actionable.count.formatted()))")
                                .font(.callout.weight(.semibold))
                                .monospacedDigit()
                        }
                    } trailing: {
                        AppleBlueLink(title: showGovernanceDrawer ? "Hide Activity" : "All Activity") {
                            showGovernanceDrawer.toggle()
                        }
                        .font(.caption)
                    }
                    .padding(.horizontal, 14).padding(.vertical, 10)
                    ForEach(Array(actionable.prefix(5).enumerated()), id: \.element.id) { _, op in
                        Divider().padding(.leading, 14)
                        operationSettingsRow(op)
                    }
                    if actionable.count > 5 {
                        Divider().padding(.leading, 14)
                        Text(verbatim: "+ \((actionable.count - 5).formatted()) more in Setup, Keys & Activity below")
                            .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                            .padding(.horizontal, 14).padding(.vertical, 8)
                    }
                }
            }
            .accessibilityIdentifier("cloak.bio.pendingActionsGroup")
        }
    }

    @ViewBuilder
    private func opActionButton(_ title: String, prominent: Bool = false, _ work: @escaping () async -> Void) -> some View {
        let btn = Button(title) { Task { await work() } }.controlSize(.small).fixedSize().disabled(store.isBusy)
        if prominent { btn.buttonStyle(.cloakProminent) } else { btn.buttonStyle(.cloakPush) }
    }

    @ViewBuilder
    private func operationSettingsRow(_ op: ScienceOperationDTO) -> some View {
        let isLegalHandoff = op.privacyProfile == "legal" || op.kind == "moleculeTokenizationProposal"
        let isOpenLabsApproved = op.phase == "approved" && op.kind == "stageOpenLabsPost"
        let phase = isLegalHandoff && op.phase == "prepared"
            ? (title: "Browser Handoff", tone: Tone.attention)
            : ScienceUI.opPhaseStatus(op.phase)
        let title = ScienceUI.singleLine(op.summary, op.opId)
        let rawSub = ScienceUI.nonEmpty(op.exactEffect, "Fingerprint \(op.payloadSha256.prefix(12))…")
        let proposedNote = op.proposedBy.map { ScienceUI.singleLine($0, "") }.flatMap { $0.isEmpty ? nil : "Proposed by \($0)" }
        let subtitle = ScienceUI.joinedNonEmpty([proposedNote ?? "", rawSub])
        AppleSettingsRow(title, subtitle: subtitle) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: phase.title)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(op.phase == "prepared" || op.phase == "reconciling" ? Color.orange : .secondary)
                if op.phase == "prepared" && isLegalHandoff {
                    if let url = URL(string: "https://app.molecule.xyz") {
                        AppleBlueLink(title: "Open Molecule", external: true) { onExternalURL(url) }.font(.caption)
                    }
                    opActionButton("Dismiss") { await store.cancelOperation(opID: op.opId) }
                } else {
                    if op.phase == "prepared" {
                        opActionButton("Approve", prominent: true) { await store.approveOperation(op) }
                    }
                    if isOpenLabsApproved {
                        if let url = URL(string: "https://openlabs.bio") {
                            AppleBlueLink(title: "Open OpenLabs", external: true) { onExternalURL(url) }.font(.caption)
                        }
                        opActionButton("Mark Posted", prominent: true) { await store.reconcileOperation(op, remoteCompleted: true) }
                    }
                    if op.phase == "reconciling" || op.phase == "challengeRequested" {
                        opActionButton("Mark Failed") { await store.reconcileOperation(op, remoteCompleted: false) }
                    }
                    if ["prepared", "approved", "reconciling", "challengeRequested"].contains(op.phase) {
                        opActionButton("Cancel") { await store.cancelOperation(opID: op.opId) }
                    }
                }
            }
        }
    }

    private var openLabsDraftCard: some View {
        @Bindable var store = store
        let canScan = !store.openLabsDraftTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.openLabsDraftBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let recentDrafts = activeSnap?.openlabsDrafts ?? []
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
                ScienceUI.wrappedNote(
                    canScan && store.stagedOpenLabsDraft == nil
                        ? "Draft edited — click Check Draft to run an on-device privacy check before saving."
                        : "Checks for secrets and private terms on this Mac before opening OpenLabs in your browser."
                )
            }
            if let draft = store.stagedOpenLabsDraft {
                openLabsCheckedDraftCard(draft, headingPrefix: nil)
            } else if let latest = recentDrafts.first {
                openLabsCheckedDraftCard(latest, headingPrefix: "Last Checked Draft")
            }
        }
        .bioCard(pad: 14, radius: 10, fill: 0.035)
    }

    private func openLabsCheckedDraftCard(_ draft: OpenLabsPostDraftDTO, headingPrefix: String?) -> some View {
        let cleanTitle = ScienceUI.singleLine(draft.title, "Untitled Draft")
        return AppleSettingsGroup {
            VStack(alignment: .leading, spacing: 8) {
                if let headingPrefix {
                    Text(verbatim: headingPrefix)
                        .font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    Text(verbatim: cleanTitle)
                        .font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(cleanTitle)
                } trailing: {
                    Text(draft.readyForReview ? "Ready" : "Held back")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(draft.readyForReview ? Color.green : Color.red)
                }
                Text(draft.readyForReview
                     ? "Privacy check passed locally"
                     : "Held back — remove flagged secrets or private terms and click Check Draft again.")
                    .font(.caption).foregroundStyle(draft.readyForReview ? .secondary : Color.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .help("SHA-256: \(draft.frozenSha256)")
                TMFlowLayout(spacing: 10) {
                    Button("Save for Review") { Task { await store.proposeOpenLabsDraft(draft) } }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        .disabled(!draft.readyForReview || store.isBusy)
                    if draft.readyForReview, let url = URL(string: draft.browserUrl), url.scheme == "https" {
                        AppleBlueLink(title: "Copy & Open OpenLabs", external: true) {
                            Clipboard.copy(draft.disclosure?.exactPreview ?? draft.body)
                            store.noticeText = "Copied OpenLabs draft to clipboard."
                            onExternalURL(url)
                        }
                    }
                }
            }
            .padding(12)
        }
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
                    let envSubtitle = store.envChecks.map { "\($0.name) (\($0.ready ? "Ready" : "Setup"))" }.joined(separator: " · ")
                    let marimoReady = store.envChecks.first(where: { $0.name == "marimo" })?.ready == true
                    AppleSettingsRow("Local Science Runtime", subtitle: envSubtitle) {
                        TMFlowLayout(spacing: 8) {
                            Text(verbatim: "\(readyCount)/\(store.envChecks.count) ready")
                                .font(.callout).foregroundStyle(.secondary).monospacedDigit()
                            if !marimoReady {
                                AppleBlueLink(title: "Install in Notebooks") {
                                    AppDelegate.current?.showLocalWorkspace(page: .notebooks, returnTo: ScienceUI.bioReturnLink)
                                }
                                .font(.caption)
                            }
                            Button(copiedRuntimeSetup ? "Copied" : "Copy Setup") {
                                Clipboard.copy(setupCmd)
                                copiedRuntimeSetup = true
                            }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .help(setupCmd)
                        }
                    }
                    .help(envSubtitle)
                    Divider().padding(.leading, 14)
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(idents.enumerated()), id: \.element.id) { idx, ident in
                            if idx > 0 { Divider().padding(.leading, 14) }
                            let identLabel = ScienceUI.singleLine(ident.label, ident.kind)
                            let defaultHint = ident.configured
                                ? "Saved locally"
                                : "Optional — not needed for offline work"
                            let baseHint = ScienceUI.singleLine(ident.configuredHint ?? "", defaultHint)
                            let purpose = identityPurposeText(ident.kind, configured: ident.configured)
                            let subtitle = ScienceUI.joinedNonEmpty([baseHint, purpose])
                            AppleSettingsRow(
                                identLabel,
                                subtitle: subtitle
                            ) {
                                TMFlowLayout(spacing: 8) {
                                    Text(ident.configured ? "Set" : (ident.kind == "cloakWallet" ? "Wallet" : "Optional"))
                                        .font(.callout).foregroundStyle(.secondary)
                                    if ident.kind == "cloakWallet" {
                                        AppleBlueLink(title: "Open Wallet") {
                                            AppDelegate.current?.showCloudAndFunds(returnTo: ScienceUI.bioReturnLink)
                                        }
                                        .font(.caption)
                                    } else if ident.configurableInGui == true {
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
                    }
                    Divider()
                    if ops.count > 6 {
                        TextField("Filter activity journal…", text: $opsQuery)
                            .textFieldStyle(.roundedBorder)
                            .font(.caption)
                            .padding(.horizontal, 14)
                            .padding(.top, 10)
                    }
                    let filteredOps = ops.filter {
                        ScienceUI.filterMatches(opsQuery, in: [$0.summary, $0.exactEffect, $0.phase, $0.proposedBy ?? ""])
                    }
                    if filteredOps.isEmpty {
                        Text(ops.isEmpty ? "No pending actions." : "No actions match '\(opsQuery)'.")
                            .font(.caption).foregroundStyle(.secondary)
                            .padding(.horizontal, 14).padding(.vertical, 10)
                    } else {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            ForEach(Array(filteredOps.enumerated()), id: \.element.id) { idx, op in
                                if idx > 0 { Divider().padding(.leading, 14) }
                                operationSettingsRow(op)
                            }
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

    private func identityPurposeText(_ kind: String, configured: Bool) -> String {
        switch kind {
        case "cloakUser": "Approves local lab changes with Touch ID"
        case "bioServiceIdentity": configured ? "Ready for BIOS/OpenLabs sync" : "Needed only for live BIOS sync"
        case "moleculeApiCredential": configured ? "Ready for Molecule owner sync" : "Needed only for remote Molecule Lab sync"
        case "moleculeAgentContributor": configured ? "Attributes agent lab drafts" : "Optional attribution for connected agents"
        case "cloakWallet": "Managed in Cloud & Funds when paid x402 or Launchpad writes open"
        default: ""
        }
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

extension View {
    func bioCard(pad: CGFloat = 14, radius: CGFloat = 12, fill: Double = 0.025, stroke: Double = 0.11) -> some View {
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
