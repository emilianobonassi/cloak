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
    let openNotebook: @MainActor (String) -> Void
    @State private var isDropTargeted = false
    @State private var showInlineComposer = false
    @State private var showRoleComposer = false
    @State private var showNewLabComposer = false
    @State private var newLabName = ""
    @State private var newLabSummary = ""
    @State private var roleMemberID = ""
    @State private var roleTarget = "contributor"
    @State private var labFilesLimit = 25
    @ScaledMetric(relativeTo: .caption) private var draftMinH: CGFloat = 88
    @ScaledMetric(relativeTo: .caption) private var draftMaxH: CGFloat = 168

    private var labs: [MoleculeLabDTO] { activeSnap?.labs ?? [] }
    private var activeLab: MoleculeLabDTO? {
        labs.first(where: { $0.labId == store.selectedLabID }) ?? labs.first
    }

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
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                Label("On Your Mac · IP X-Ray Airlock", systemImage: "viewfinder")
                    .font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                StatusPill("Stays Local Until Approved", .ready, symbol: "lock.shield")
            }

            VStack(spacing: 8) {
                Image(systemName: isDropTargeted ? "arrow.down.doc.fill" : "doc.badge.gearshape")
                    .font(.title2).foregroundStyle(isDropTargeted ? Color.accentColor : .secondary)
                    .accessibilityHidden(true)
                Text("Drop .fasta, .pdb, .pdf, .csv, or marimo .py to X-Ray scan")
                    .font(.callout.weight(.medium)).multilineTextAlignment(.center)
                Text("Scrubs metadata, scans secrets/PII & private terms, and freezes SHA-256 locally.")
                    .font(.caption2).foregroundStyle(.secondary).multilineTextAlignment(.center)
                TMFlowLayout(spacing: 8) {
                    Button("Pick File to Scan…") { Task { await store.pickAndStageLabFile() } }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                    Button(showInlineComposer ? "Hide Draft Box" : "Paste Sequence / Note") {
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
                TextField("Comma-separated codenames (e.g. CMPD-409, TARGET-X)", text: $store.customPrivateTerms)
                    .textFieldStyle(.roundedBorder).font(.caption)
            }

            if showInlineComposer {
                let draftBytes = store.inlineDraftText.utf8.count
                VStack(alignment: .leading, spacing: 6) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        TextField("Draft filename", text: $store.inlineDraftName)
                            .textFieldStyle(.roundedBorder).font(.caption).frame(maxWidth: 200)
                    } trailing: {
                        Button("Run X-Ray Scan") { Task { await store.stageInlineDraft() } }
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

            if let staged = store.stagedPayload { xrayReportCard(staged) }
        }.bioCard(pad: 14, radius: 12, fill: 0.025)
    }

    private func xrayReportCard(_ staged: StagedSciencePayloadDTO) -> some View {
        let scan = staged.disclosure?.leakScan
        let scrub = staged.disclosure?.metadataScrubbed
        let passed = staged.readyForReview
        return VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 6) {
                StatusPill(passed ? "X-Ray Clear" : "X-Ray Blocked", passed ? .ready : .blocked, symbol: passed ? "checkmark.shield.fill" : "exclamationmark.shield.fill")
                Text(verbatim: staged.fileName).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                    .environment(\.layoutDirection, .leftToRight).help(staged.fileName)
                Text(verbatim: ScienceUI.fileSize(UInt64(max(0, staged.sizeBytes))))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }

            LazyVGrid(columns: [GridItem(.adaptive(minimum: 110), spacing: 8)], spacing: 8) {
                xrayCounter("Secrets", count: scan?.secretCount ?? 0, alertWhenNonZero: true)
                xrayCounter("PII", count: scan?.piiCount ?? 0, alertWhenNonZero: true)
                xrayCounter("Private Hits", count: scan?.privateTermHits.count ?? 0, alertWhenNonZero: true)
                xrayCounter("Meta Stripped", count: scrub?.removedFields.count ?? 0, alertWhenNonZero: false)
            }

            Text(verbatim: "Frozen SHA-256: \(staged.frozenSha256)")
                .font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                .environment(\.layoutDirection, .leftToRight).help(staged.frozenSha256)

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

            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                Picker("Visibility", selection: $store.stageVisibility) {
                    Text("Local Confidential (Default)").tag("localConfidential")
                    Text("Private · Client-Encrypted (Not ZK)").tag("privateEncryptedLocally")
                    Text("Public").tag("public")
                }.labelsHidden().controlSize(.small).frame(maxWidth: 220)
            } trailing: {
                Button("Queue for Lab Approval") { Task { await store.proposeStagedUpload() } }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .disabled(!passed || store.isBusy)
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
                    BrandLogoView(asset: .molecule, size: 17)
                    Text("Molecule Lab Data Room")
                }
                .font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if !labs.isEmpty {
                        Picker("Lab", selection: $store.selectedLabID) {
                            ForEach(labs) { lab in
                                Text(verbatim: ScienceUI.nonEmpty(lab.name, lab.labId)).tag(lab.labId)
                            }
                        }
                        .labelsHidden().controlSize(.small).frame(maxWidth: 200)
                        .onChange(of: store.selectedLabID) { _, id in Task { await store.selectLab(id) } }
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
                VStack(alignment: .leading, spacing: 6) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill(ev.title, ev.tone)
                        StatusPill("Chain \(lab.chainId)", .off)
                        StatusPill(activeSnap?.envelopeVerified == true ? "Envelope Verified" : "Envelope Unverified · Fail-Closed", .attention)
                    }
                    if !labSummary.isEmpty { ScienceUI.wrappedNote(labSummary, color: .primary, lineLimit: 3).help(labSummary) }
                    HStack(alignment: .top, spacing: 6) {
                        Image(systemName: "key.horizontal").font(.caption).foregroundStyle(.orange)
                        ScienceUI.wrappedNote("Key access map: Private files are encrypted locally with Contributors + Owner + Molecule key service (NOT zero-knowledge). Unknown visibility defaults to Local Confidential.", color: .orange)
                    }
                    if !activeLabRoles.isEmpty {
                        TMFlowLayout(spacing: 6) {
                            ForEach(activeLabRoles.prefix(12)) { r in
                                StatusPill(
                                    "\(r.memberId) · \(ScienceUI.roleLabel(r.role))",
                                    r.role == "owner" ? .ready : (r.role == "agentContributor" ? .working : .off),
                                    symbol: r.role == "agentContributor" ? "cpu" : "person"
                                )
                            }
                        }
                    }
                    TMFlowLayout(spacing: 6) {
                        Button("Analyze Room in marimo") {
                            Task {
                                await store.analyzeInNotebook(
                                    title: "Lab Analysis: \(ScienceUI.nonEmpty(lab.name, lab.labId))",
                                    summary: lab.summary,
                                    citations: activeLabFiles.prefix(25).map { "\($0.path) (sha256:\($0.contentSha256.prefix(12)))" },
                                    onOpenNotebook: openNotebook
                                )
                            }
                        }.buttonStyle(.cloakPush).controlSize(.small)
                        Button(showRoleComposer ? "Hide Role Proposal" : "Propose Role…") {
                            showRoleComposer.toggle()
                        }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                    if showRoleComposer {
                        let memberField = TextField("Member handle or 0x address", text: $roleMemberID)
                            .textFieldStyle(.roundedBorder).font(.caption).environment(\.layoutDirection, .leftToRight)
                        let rolePicker = Picker("Role", selection: $roleTarget) {
                            Text("Contributor").tag("contributor")
                            Text("Viewer").tag("viewer")
                            Text("Agent Contributor").tag("agentContributor")
                        }.labelsHidden().controlSize(.small).frame(maxWidth: 160)
                        let queueBtn = Button("Queue") {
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
                            Text("Owner role changes are blocked in automation and require direct human action.")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                        .padding(8)
                        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }

            if activeLab == nil {
                ScienceUI.wrappedNote("No Molecule Lab selected or loaded.")
            } else if activeLabFiles.isEmpty {
                ScienceUI.wrappedNote("No files in this Molecule Lab yet.")
            } else {
                ForEach(activeLabFiles.prefix(labFilesLimit)) { file in
                    let prov = activeLabProvenance.first(where: { $0.fileId == file.fileId })
                    MoleculeFileLineageCard(file: file, provenance: prov)
                }
                BioPagedFooter(total: activeLabFiles.count, limit: $labFilesLimit, step: 25, noun: "files")
            }
        }.bioCard(pad: 14, radius: 12, fill: 0.025)
    }

    private var legalAndContractsCard: some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: activeSnap?.rightsInterpretation ?? "Rights interpretation: Not computed by Cloak")
                    .font(.callout.weight(.semibold)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("cloak.bio.rightsNotComputed")
                ScienceUI.wrappedNote("Holding a LabNFT or IP Token does not establish legal patent ownership. Inspect full Base Labs & Legacy IP-NFT contracts in Funding & IP.")
            }
        } trailing: {
            Button("Open Funding & IP") { store.selectedSubTab = .fundingAndIP }
                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
        }
        .bioCard(pad: 14, radius: 12, fill: 0.02)
    }
}

private struct MoleculeFileLineageCard: View {
    let file: LabFileEntryDTO
    let provenance: LabProvenanceRecordDTO?
    @State private var isHovered = false
    @State private var showHistory = false

    var body: some View {
        let displayPath = ScienceUI.nonEmpty(file.path, file.fileId)
        let badge = file.agentContributionBadge.map { ScienceUI.nonEmpty($0, "") } ?? ""
        let revCount = provenance?.revisions.count ?? 1
        VStack(alignment: .leading, spacing: 4) {
            TMFlowLayout(spacing: 6) {
                Image(systemName: file.encryptedLocally ? "lock.doc" : "doc.text")
                    .font(.caption).foregroundStyle(file.encryptedLocally ? Color.accentColor : .orange)
                Text(verbatim: displayPath)
                    .font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle)
                    .environment(\.layoutDirection, .leftToRight).help(displayPath)
                StatusPill("v\(file.version.formatted())", .off)
                if !badge.isEmpty {
                    StatusPill(badge, .working, symbol: "cpu")
                } else {
                    StatusPill("Human Author", .off, symbol: "person")
                }
            }
            ScienceUI.wrappedNote(file.encryptionLabel, color: file.encryptedLocally ? .secondary : .orange)
            Text(verbatim: "SHA-256 \(file.contentSha256)").font(.caption2.monospaced()).foregroundStyle(.secondary)
                .lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help(file.contentSha256)
            AdaptiveSplitRow(spacing: 6, verticalSpacing: 4) {
                Text(verbatim: "\(ScienceUI.fileSize(file.sizeBytes)) · Zero-Knowledge: No · \(ScienceUI.plural(revCount, "revision", "revisions"))")
                    .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            } trailing: {
                if let provenance, !provenance.revisions.isEmpty {
                    Button(showHistory ? "Hide Provenance" : "Provenance") { showHistory.toggle() }
                        .buttonStyle(.cloakPush).controlSize(.mini)
                }
            }
            if showHistory, let provenance {
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: "Author: \(provenance.authorIdentity)").font(.caption2).foregroundStyle(.secondary)
                    if let svc = provenance.serviceModelProvenance, !svc.isEmpty {
                        Text(verbatim: "Service / Agent: \(svc)").font(.caption2).foregroundStyle(.secondary)
                    }
                    ForEach(provenance.revisions.prefix(6)) { rev in
                        Text(verbatim: "v\(rev.version) · \(rev.authorIdentity) · \(rev.contentSha256.prefix(12))…")
                            .font(.caption2.monospaced()).foregroundStyle(.secondary)
                            .environment(\.layoutDirection, .leftToRight)
                    }
                }
                .padding(6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
            }
        }
        .bioCard(pad: 9, radius: 8, fill: isHovered ? 0.045 : 0.02, stroke: 0.07)
        .onHover { isHovered = $0 }
    }
}
