import AppKit
import CloakControl
import SwiftUI
import UniformTypeIdentifiers

/// Upgrade #2: Two-Column Molecule Airlock ("On Your Mac IP X-Ray" <-> "Molecule Lab Data Room").
struct BioMoleculeAirlockView: View {
    @Bindable var store: BioStore
    let activeSnap: ScienceWorkspaceSnapshotDTO?
    let activeLabFiles: [LabFileEntryDTO]
    let activeLabRoles: [LabRoleAssignmentDTO]
    let activeLabProvenance: [LabProvenanceRecordDTO]
    let activeStagedPayload: StagedSciencePayloadDTO?
    let openNotebook: @MainActor (String) -> Void
    @State private var isDropTargeted = false
    @State private var showInlineComposer = false
    @State private var showRoleComposer = false
    @State private var showNewLabComposer = false
    @State private var newLabName = ""
    @State private var newLabSummary = ""
    @State private var roleMemberID = ""
    @State private var roleTarget = "contributor"
    @State private var labFilesQuery = ""
    @ScaledMetric(relativeTo: .caption) private var draftMinH: CGFloat = 88
    @ScaledMetric(relativeTo: .caption) private var draftMaxH: CGFloat = 168

    private var labs: [MoleculeLabDTO] { activeSnap?.labs ?? [] }
    private var activeLab: MoleculeLabDTO? {
        labs.first(where: { $0.labId == store.selectedLabID }) ?? labs.first
    }
    private var isLocalWritableLab: Bool { activeLab?.category == "localDraft" }
    private var firstLocalDraftLab: MoleculeLabDTO? { labs.first(where: { $0.category == "localDraft" }) }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 14) {
                    macAirlockColumn.frame(minWidth: 320, maxWidth: .infinity)
                    moleculeRoomColumn.frame(minWidth: 340, maxWidth: .infinity)
                }
                VStack(alignment: .leading, spacing: 14) {
                    macAirlockColumn
                    moleculeRoomColumn
                }
            }
            legalAndContractsCard
        }
    }

    // MARK: - Left Column: On Your Mac (IP X-Ray Airlock)

    private var macAirlockColumn: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text("Scan Before Sharing").font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                Text("Stays on this Mac").font(.caption).foregroundStyle(.secondary)
            }

            VStack(spacing: 8) {
                Image(systemName: isDropTargeted ? "arrow.down.doc.fill" : "doc.badge.gearshape")
                    .font(.title2).foregroundStyle(isDropTargeted ? Color.accentColor : .secondary)
                    .accessibilityHidden(true)
                Text("Drop a file to check before sharing")
                    .font(.callout.weight(.medium)).multilineTextAlignment(.center)
                Text("Removes file metadata and checks for secrets, personal info, and private terms on this Mac.")
                    .font(.caption2).foregroundStyle(.secondary).multilineTextAlignment(.center)
                TMFlowLayout(spacing: 8) {
                    Button("Choose File…") { Task { await store.pickAndStageLabFile() } }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                    Button(showInlineComposer ? "Cancel" : "Paste Text") {
                        showInlineComposer.toggle()
                    }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity)
            .background(isDropTargeted ? Color.accentColor.opacity(0.09) : Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(isDropTargeted ? Color.accentColor : Color.primary.opacity(0.14), style: StrokeStyle(lineWidth: 1, dash: [5, 4])))
            .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
                FileDropHelper.handleFileURLs(providers, firstOnly: true) { urls in
                    if let url = urls.first, url.isFileURL { Task { await store.stageLabFile(at: url) } }
                }
            }

            HStack(spacing: 6) {
                Text("Private Terms").font(.caption.weight(.medium)).foregroundStyle(.secondary)
                TextField("Project codenames to keep private (e.g. CMPD-409)", text: $store.customPrivateTerms)
                    .textFieldStyle(.roundedBorder).font(.caption)
            }

            if showInlineComposer {
                let draftBytes = store.inlineDraftText.utf8.count
                VStack(alignment: .leading, spacing: 6) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        TextField("Draft filename", text: $store.inlineDraftName)
                            .textFieldStyle(.roundedBorder).font(.caption).frame(maxWidth: 200)
                    } trailing: {
                        Button("Check Text") { Task { await store.stageInlineDraft() } }
                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            .disabled(store.inlineDraftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
                    }
                    TextEditor(text: $store.inlineDraftText)
                        .font(.system(.caption, design: .monospaced))
                        .scrollContentBackground(.hidden).autocorrectionDisabled()
                        .frame(minHeight: draftMinH, maxHeight: draftMaxH)
                        .environment(\.layoutDirection, .leftToRight)
                        .cloakTextWell(cornerRadius: 6)
                    Text(verbatim: "\(ScienceUI.fileSize(UInt64(draftBytes))) / 2 MiB")
                        .font(.caption2).foregroundStyle(draftBytes > 2 * 1024 * 1024 ? .red : .secondary).monospacedDigit()
                }
            }

            if let staged = activeStagedPayload { xrayReportCard(staged) }
        }
        .bioCard(pad: 14, radius: 10, fill: 0.035)
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.labs.airlock",
                tier: .group,
                title: "IP X-Ray Airlock",
                summary: "Local staging area that scrubs metadata, runs Two-Way Disclosure (secrets, PII, privateTerms, local RAG corpus), and freezes SHA-256 before human approval.",
                fields: [
                    CloakAgentField("Selected Lab", activeLab?.labId ?? store.selectedLabID, monospaced: true),
                    CloakAgentField("Default Visibility", "localConfidential"),
                    CloakAgentField("Remote Host Paths", "Blocked (remote_host_path_forbidden)"),
                ],
                mcpTools: ["cloak_mol_stage_upload", "cloak_mol_propose_upload"]
            ),
            settings: store.settings
        )
    }

    @ViewBuilder
    private var localRoomSwitchLink: some View {
        if let localLab = firstLocalDraftLab {
            AppleBlueLink(title: "Switch to Local Room") {
                Task { await store.selectLab(localLab.labId) }
            }
            .font(.caption)
        } else {
            AppleBlueLink(title: "New Local Room") { showNewLabComposer = true }
                .font(.caption)
        }
    }

    private func xrayReportCard(_ staged: StagedSciencePayloadDTO) -> some View {
        let scan = staged.disclosure?.leakScan
        let scrub = staged.disclosure?.metadataScrubbed
        let passed = staged.readyForReview
        let cleanFile = ScienceUI.singleLine(staged.fileName, "file")
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                HStack(spacing: 8) {
                    Circle()
                        .fill(passed ? Color.green : Color.red)
                        .frame(width: 8, height: 8)
                    Text(verbatim: cleanFile).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight).help(cleanFile)
                }
                .frame(minWidth: 0, alignment: .leading)
            } trailing: {
                Text(verbatim: "\(passed ? "Clear" : "Blocked") · \(ScienceUI.fileSize(UInt64(max(0, staged.sizeBytes))))")
                    .font(.caption.weight(.medium)).monospacedDigit().fixedSize()
                    .foregroundStyle(passed ? Color.green : Color.red)
            }

            LazyVGrid(columns: [GridItem(.adaptive(minimum: 110), spacing: 8)], spacing: 8) {
                xrayCounter("Secrets", count: scan?.secretCount ?? 0, alertWhenNonZero: true)
                xrayCounter("PII", count: scan?.piiCount ?? 0, alertWhenNonZero: true)
                xrayCounter("Private Hits", count: scan?.privateTermHits.count ?? 0, alertWhenNonZero: true)
                xrayCounter("Meta Stripped", count: scrub?.removedFields.count ?? 0, alertWhenNonZero: false)
            }

            Text("Fingerprint verified locally")
                .font(.caption).foregroundStyle(.secondary)
                .help("SHA-256: \(staged.frozenSha256)")

            let allFindings = (scan?.findings ?? [])
                + (scan?.privateTermHits.map { "Private term matched: \($0)" } ?? [])
                + (scan?.corpusOverlapHits.map { "Private corpus overlap: \($0)" } ?? [])
            if !allFindings.isEmpty {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(allFindings.prefix(8).enumerated()), id: \.offset) { _, finding in
                        ScienceUI.wrappedNote("• \(finding)", color: .red)
                    }
                    if allFindings.count > 8 {
                        ScienceUI.wrappedNote("+ \((allFindings.count - 8).formatted()) more", color: .red).monospacedDigit()
                    }
                }
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.red.opacity(0.07), in: RoundedRectangle(cornerRadius: 6))
            }

            if let preview = staged.disclosure?.exactPreview, !preview.isEmpty {
                Text(verbatim: String(preview.prefix(600)))
                    .font(.system(.caption2, design: .monospaced))
                    .lineLimit(6).padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .environment(\.layoutDirection, .leftToRight)
                    .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
            }

            let envelopeBlocked = store.stageVisibility == "privateEncryptedLocally" && activeSnap?.envelopeVerified != true
            let canPrepare = passed && isLocalWritableLab && !envelopeBlocked && !store.isBusy
            if !passed {
                ScienceUI.wrappedNote(
                    "Remove flagged items above or update Private Terms, then re-check to unlock Prepare for Lab.",
                    color: .orange
                )
            } else if !isLocalWritableLab {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    ScienceUI.wrappedNote(
                        "Selected Base Lab is read-only until officially verified. "
                            + "Switch to a local room to commit files.",
                        color: .orange
                    )
                } trailing: { localRoomSwitchLink }
            } else if envelopeBlocked {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    ScienceUI.wrappedNote(
                        "Encrypted Molecule cloud sync awaits upstream cipher verification. "
                            + "Choose Local Confidential to save locally now.",
                        color: .orange
                    )
                } trailing: {
                    AppleBlueLink(title: "Use Local Confidential") {
                        store.stageVisibility = "localConfidential"
                    }
                    .font(.caption)
                }
            }

            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                Picker("Visibility", selection: $store.stageVisibility) {
                    Text("Local Confidential").tag("localConfidential")
                    Text("Private (Encrypted · Molecule Key Service)").tag("privateEncryptedLocally")
                    Text("Public").tag("public")
                }.labelsHidden().controlSize(.small).frame(maxWidth: 220)
            } trailing: {
                Button("Prepare for Lab") { Task { await store.proposeStagedUpload() } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(!canPrepare)
            }
        }
        .padding(10)
        .background(Color.primary.opacity(0.02), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder((passed ? Color.green : Color.red).opacity(0.28), lineWidth: 0.75))
    }

    private func xrayCounter(_ title: String, count: Int, alertWhenNonZero: Bool) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(verbatim: count.formatted())
                .font(.callout.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.85)
                .foregroundStyle(alertWhenNonZero && count > 0 ? Color.red : Color.primary)
            Text(verbatim: title).font(.caption2).foregroundStyle(.secondary).lineLimit(2).minimumScaleFactor(0.85)
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
    }

    // MARK: - Right Column: Molecule Lab Room (Honest Key-Access & Lineage)

    private var moleculeRoomColumn: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                HStack(spacing: 7) {
                    BrandLogoView(asset: .molecule, size: 18)
                    Text("Molecule Lab")
                }
                .font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if !labs.isEmpty {
                        Picker("Lab", selection: $store.selectedLabID) {
                            ForEach(labs) { lab in
                                Text(verbatim: ScienceUI.singleLine(lab.name, lab.labId)).tag(lab.labId)
                            }
                        }
                        .labelsHidden().controlSize(.small).frame(maxWidth: 200)
                        .onChange(of: store.selectedLabID) { _, id in
                            showRoleComposer = false
                            Task { await store.selectLab(id) }
                        }
                    }
                    Button(showNewLabComposer ? "Cancel" : "New Local Room") {
                        showNewLabComposer.toggle()
                    }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }

            if showNewLabComposer {
                VStack(alignment: .leading, spacing: 6) {
                    TextField("Local room name (e.g. Senolytics Cohort Room)", text: $newLabName)
                        .textFieldStyle(.roundedBorder).font(.caption)
                    AdaptiveSplitRow(spacing: 6, verticalSpacing: 6) {
                        TextField("Short summary (optional)", text: $newLabSummary)
                            .textFieldStyle(.roundedBorder).font(.caption)
                    } trailing: {
                        Button("Create Room") {
                            let n = newLabName; let s = newLabSummary
                            newLabName = ""; newLabSummary = ""; showNewLabComposer = false
                            Task { await store.createLocalLab(name: n, summary: s) }
                        }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(newLabName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
                    }
                }
                .padding(8)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 7))
            }

            if let lab = activeLab {
                let labSummary = ScienceUI.nonEmpty(lab.summary, "")
                let ev = ScienceUI.evidenceStatus(lab.evidenceState, readOnlySuffix: true)
                let envelopeText = activeSnap?.envelopeVerified == true ? "Verified" : "Unverified (local-only until verified)"
                VStack(alignment: .leading, spacing: 10) {
                    if !labSummary.isEmpty {
                        ScienceUI.wrappedNote(labSummary, color: .primary, lineLimit: 3).help(labSummary)
                    }
                    HStack(alignment: .top, spacing: 6) {
                        Image(systemName: "exclamationmark.shield").font(.caption).foregroundStyle(.orange)
                        ScienceUI.wrappedNote("Private files are encrypted locally with access for Contributors, Owner, and Molecule's key service (not zero-knowledge). Unknown files stay Local Confidential.", color: .orange)
                    }
                    if !activeLabRoles.isEmpty {
                        AppleSettingsGroup {
                            LazyVStack(alignment: .leading, spacing: 0) {
                                ForEach(Array(activeLabRoles.enumerated()), id: \.element.id) { idx, r in
                                    if idx > 0 { Divider().padding(.leading, 14) }
                                    AppleSettingsRow(ScienceUI.singleLine(r.memberId, "Member")) {
                                        Text(verbatim: ScienceUI.roleLabel(r.role))
                                            .font(.callout)
                                            .foregroundStyle(.secondary)
                                            .fixedSize()
                                    }
                                }
                            }
                        }
                    }
                    if !isLocalWritableLab {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                            HStack(alignment: .top, spacing: 6) {
                                Image(systemName: "eye").font(.caption).foregroundStyle(.orange)
                                ScienceUI.wrappedNote(
                                    "Read-only observed Base contract until verified against an official Molecule registry. "
                                        + "Switch to a local room to add files or members.",
                                    color: .orange
                                )
                            }
                        } trailing: { localRoomSwitchLink }
                    }
                    HStack(spacing: 8) {
                        Button("Open Notebook") {
                            Task {
                                await store.analyzeInNotebook(
                                    title: "Lab Analysis: \(ScienceUI.nonEmpty(lab.name, lab.labId))",
                                    summary: lab.summary,
                                    citations: activeLabFiles.prefix(25).map { "\($0.path) (sha256:\($0.contentSha256.prefix(12)))" },
                                    onOpenNotebook: openNotebook
                                )
                            }
                        }.buttonStyle(.cloakPush).controlSize(.small)
                        Button(showRoleComposer ? "Cancel" : "Add Member…") {
                            showRoleComposer.toggle()
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        .disabled(!isLocalWritableLab)
                        .help(
                            isLocalWritableLab
                                ? "Propose a Contributor, Viewer, or Agent Contributor role for this local room."
                                : "Observed Base labs are read-only until verified against an official Molecule registry."
                        )
                    }
                    if showRoleComposer && isLocalWritableLab {
                        let memberField = TextField("Handle or wallet address", text: $roleMemberID)
                            .textFieldStyle(.roundedBorder).font(.caption).environment(\.layoutDirection, .leftToRight)
                        let rolePicker = Picker("Role", selection: $roleTarget) {
                            Text("Contributor").tag("contributor")
                            Text("Viewer").tag("viewer")
                            Text("Agent Contributor").tag("agentContributor")
                        }.labelsHidden().controlSize(.small).frame(maxWidth: 160)
                        let queueBtn = Button("Request") {
                            let member = roleMemberID; let role = roleTarget; roleMemberID = ""
                            Task { await store.proposeRoleChange(memberID: member, role: role) }
                        }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(roleMemberID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
                        VStack(alignment: .leading, spacing: 6) {
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 6) { memberField.frame(minWidth: 150); rolePicker; queueBtn }
                                VStack(alignment: .leading, spacing: 6) {
                                    memberField
                                    AdaptiveSplitRow(spacing: 6, verticalSpacing: 6) { rolePicker } trailing: { queueBtn }
                                }
                            }
                            Text("Owner role changes require direct human action and cannot be delegated to agents.")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                        .padding(10)
                        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8))
                    }
                }
                .padding(.vertical, 2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .cloakAgentDetails(
                    CloakAgentDetailSpec(
                        elementID: "bio.labs.room",
                        tier: .group,
                        title: ScienceUI.nonEmpty(lab.name, lab.labId),
                        summary: "Molecule Lab data room with honest non-ZK encryption disclosure and owner-only role roster.",
                        fields: [
                            CloakAgentField("Lab ID", lab.labId, monospaced: true),
                            CloakAgentField("Category", lab.category),
                            CloakAgentField("Evidence Grade", ev.title),
                            CloakAgentField("Chain ID", "\(lab.chainId)", monospaced: true),
                            CloakAgentField("Contract", lab.contractAddress, monospaced: true),
                            CloakAgentField("Envelope Status", envelopeText),
                        ],
                        mcpTools: ["cloak_mol_list_labs", "cloak_mol_get_lab", "cloak_mol_list_files", "cloak_mol_propose_role_change"]
                    ),
                    settings: store.settings
                )
            }

            if activeLab == nil {
                ScienceUI.wrappedNote("No Molecule Lab selected or loaded.")
            } else if activeLabFiles.isEmpty {
                ScienceUI.wrappedNote("No files in this Molecule Lab yet.")
            } else {
                if activeLabFiles.count > 4 {
                    TextField("Filter lab files…", text: $labFilesQuery)
                        .textFieldStyle(.roundedBorder)
                        .font(.caption)
                }
                let filteredFiles = activeLabFiles.filter {
                    ScienceUI.filterMatches(
                        labFilesQuery,
                        in: [$0.path, $0.encryptionLabel, $0.agentContributionBadge ?? ""]
                    )
                }
                if filteredFiles.isEmpty {
                    ScienceUI.wrappedNote("No lab files match '\(labFilesQuery)'.")
                } else {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(filteredFiles) { file in
                            let prov = activeLabProvenance.first(where: { $0.fileId == file.fileId })
                            MoleculeFileLineageCard(file: file, provenance: prov, settings: store.settings)
                        }
                    }
                }
            }
        }.bioCard(pad: 14, radius: 10, fill: 0.035)
    }

    private var legalAndContractsCard: some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: activeSnap?.rightsInterpretation ?? "Rights interpretation: Not computed by Cloak")
                    .font(.callout.weight(.semibold)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("cloak.bio.rightsNotComputed")
                ScienceUI.wrappedNote("Holding a LabNFT or IP Token does not establish legal patent ownership.")
            }
        } trailing: {
            AppleBlueLink(title: "Funding & IP…") { store.selectedSubTab = .fundingAndIP }
        }
        .bioCard(pad: 14, radius: 10, fill: 0.03)
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.labs.rights",
                tier: .notice,
                title: "Legal Rights Separation",
                summary: "Cloak never equates onchain token balances with legal patent ownership or allows agents to accept legal terms.",
                fields: [
                    CloakAgentField("Rights Interpretation", activeSnap?.rightsInterpretation ?? "Rights interpretation: Not computed by Cloak"),
                    CloakAgentField("Agent Legal Acceptance", "Blocked (legal_non_delegable)"),
                ],
                mcpTools: ["cloak_mol_get_tokenization", "cloak_mol_propose_tokenization"]
            ),
            settings: store.settings
        )
    }
}

private struct MoleculeFileLineageCard: View {
    let file: LabFileEntryDTO
    let provenance: LabProvenanceRecordDTO?
    let settings: AppSettings
    @State private var isHovered = false
    @State private var showHistory = false

    var body: some View {
        let displayPath = ScienceUI.singleLine(file.path, file.fileId)
        let badge = file.agentContributionBadge.map { ScienceUI.singleLine($0, "") } ?? ""
        let authorRole = badge.isEmpty ? "Human Author" : badge
        let revCount = provenance?.revisions.count ?? 1
        VStack(alignment: .leading, spacing: 4) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text(verbatim: displayPath)
                    .font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle)
                    .environment(\.layoutDirection, .leftToRight).help(displayPath)
                    .frame(minWidth: 0, alignment: .leading)
            } trailing: {
                Text(verbatim: "v\(file.version.formatted()) · \(authorRole)")
                    .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    .lineLimit(1).truncationMode(.tail).help("v\(file.version.formatted()) · \(authorRole)")
            }
            ScienceUI.wrappedNote(file.encryptionLabel, color: file.encryptedLocally ? .secondary : .orange)
            AdaptiveSplitRow(spacing: 6, verticalSpacing: 4) {
                Text(verbatim: "\(ScienceUI.fileSize(file.sizeBytes)) · \(ScienceUI.plural(revCount, "revision", "revisions"))")
                    .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            } trailing: {
                if let provenance, !provenance.revisions.isEmpty {
                    AppleBlueLink(title: showHistory ? "Hide History" : "History…") { showHistory.toggle() }
                        .font(.caption)
                }
            }
            if showHistory, let provenance {
                let cleanAuthor = ScienceUI.singleLine(provenance.authorIdentity, "Unknown")
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: "Author: \(cleanAuthor)")
                        .font(.caption2).foregroundStyle(.secondary)
                        .lineLimit(2).truncationMode(.middle).help(cleanAuthor)
                    if let svc = provenance.serviceModelProvenance.map({ ScienceUI.singleLine($0, "") }), !svc.isEmpty {
                        Text(verbatim: "Service / Agent: \(svc)")
                            .font(.caption2).foregroundStyle(.secondary)
                            .lineLimit(2).truncationMode(.middle).help(svc)
                    }
                    ForEach(provenance.revisions.prefix(6)) { rev in
                        let revAuthor = ScienceUI.singleLine(rev.authorIdentity, "Unknown")
                        let revLine = "v\(rev.version.formatted()) · \(revAuthor) · \(rev.contentSha256.prefix(12))…"
                        Text(verbatim: revLine)
                            .font(.caption2.monospaced()).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle)
                            .environment(\.layoutDirection, .leftToRight)
                            .help(revLine)
                    }
                    if provenance.revisions.count > 6 {
                        Text(verbatim: "+ \((provenance.revisions.count - 6).formatted()) more revisions")
                            .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                    }
                }
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
            }
        }
        .bioCard(pad: 10, radius: 9, fill: isHovered ? 0.05 : 0.03, stroke: 0.07)
        .onHover { isHovered = $0 }
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.labs.file.\(file.fileId)",
                tier: .row,
                title: displayPath,
                summary: "Versioned Molecule Lab file entry.",
                fields: [
                    CloakAgentField("File ID", file.fileId, monospaced: true),
                    CloakAgentField("SHA-256", file.contentSha256, monospaced: true),
                    CloakAgentField("Encryption", file.encryptionLabel),
                    CloakAgentField("Zero-Knowledge", "No"),
                    CloakAgentField("Attribution", authorRole),
                ],
                mcpTools: ["cloak_mol_list_files", "cloak_mol_get_provenance"]
            ),
            settings: settings
        )
    }
}
