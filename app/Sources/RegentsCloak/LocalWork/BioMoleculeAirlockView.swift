import AppKit
import CloakControl
import SwiftUI
import UniformTypeIdentifiers

/// Upgrade #2: Two-Column Molecule Airlock ("On Your Mac IP X-Ray" <-> "Molecule Lab Data Room").
struct BioMoleculeAirlockView: View {
    @Bindable var store: BioStore
    let activeSnap: ScienceWorkspaceSnapshotDTO?
    let activeLabFiles: [LabFileEntryDTO]
    let openNotebook: @MainActor (String) -> Void
    @State private var isDropTargeted = false
    @State private var showInlineComposer = false
    @State private var showRoleComposer = false
    @State private var roleMemberID = ""
    @State private var roleTarget = "contributor"
    @State private var labFilesLimit = 25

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
            HStack {
                Label("On Your Mac · IP X-Ray Airlock", systemImage: "viewfinder")
                    .font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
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
                handleFileDrop(providers)
            }

            HStack(spacing: 6) {
                Text("Private Terms").font(.caption.weight(.medium)).foregroundStyle(.secondary)
                TextField("Comma-separated codenames (e.g. CMPD-409, TARGET-X)", text: $store.customPrivateTerms)
                    .textFieldStyle(.roundedBorder).font(.caption)
            }

            if showInlineComposer {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        TextField("Draft filename", text: $store.inlineDraftName)
                            .textFieldStyle(.roundedBorder).font(.caption).frame(maxWidth: 200)
                        Spacer()
                        Button("Run X-Ray Scan") { Task { await store.stageInlineDraft() } }
                            .buttonStyle(.cloakProminent).controlSize(.small)
                            .disabled(store.inlineDraftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
                    }
                    TextEditor(text: $store.inlineDraftText)
                        .font(.system(.caption, design: .monospaced))
                        .frame(height: 88)
                        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.primary.opacity(0.12), lineWidth: 0.75))
                }
            }

            if let staged = store.stagedPayload {
                xrayReportCard(staged)
            }
        }
        .padding(14)
        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private func xrayReportCard(_ staged: StagedSciencePayloadDTO) -> some View {
        let scan = staged.disclosure?.leakScan
        let scrub = staged.disclosure?.metadataScrubbed
        let passed = staged.readyForReview
        return VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 6) {
                StatusPill(passed ? "X-Ray Clear" : "X-Ray Blocked", passed ? .ready : .blocked, symbol: passed ? "checkmark.shield.fill" : "exclamationmark.shield.fill")
                Text(verbatim: staged.fileName).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                Text(verbatim: ScienceUI.fileSize(UInt64(max(0, staged.sizeBytes))))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }

            HStack(spacing: 8) {
                xrayCounter("Secrets", count: scan?.secretCount ?? 0, alertWhenNonZero: true)
                xrayCounter("PII", count: scan?.piiCount ?? 0, alertWhenNonZero: true)
                xrayCounter("Private Hits", count: scan?.privateTermHits.count ?? 0, alertWhenNonZero: true)
                xrayCounter("Meta Stripped", count: scrub?.removedFields.count ?? 0, alertWhenNonZero: false)
            }

            Text(verbatim: "Frozen SHA-256: \(staged.frozenSha256.prefix(24))…")
                .font(.caption2.monospaced()).foregroundStyle(.secondary).help(staged.frozenSha256)

            let allFindings = (scan?.findings ?? [])
                + (scan?.privateTermHits.map { "Private term matched: \($0)" } ?? [])
                + (scan?.corpusOverlapHits.map { "Private corpus overlap: \($0)" } ?? [])
            if !allFindings.isEmpty {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(allFindings.prefix(8).enumerated()), id: \.offset) { _, finding in
                        ScienceUI.wrappedNote("• \(finding)", color: .red)
                    }
                }
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.red.opacity(0.07), in: RoundedRectangle(cornerRadius: 6))
            }

            if let preview = staged.disclosure?.exactPreview, !preview.isEmpty {
                Text(verbatim: String(preview.prefix(600)))
                    .font(.system(.caption2, design: .monospaced))
                    .lineLimit(6)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
            }

            HStack(spacing: 8) {
                Picker("Visibility", selection: $store.stageVisibility) {
                    Text("Local Confidential (Default)").tag("localConfidential")
                    Text("Private · Client-Encrypted (Not ZK)").tag("privateEncryptedLocally")
                    Text("Public").tag("public")
                }.labelsHidden().controlSize(.small)
                Spacer()
                Button("Queue for Lab Approval") { Task { await store.proposeStagedUpload() } }
                    .buttonStyle(.cloakProminent).controlSize(.small)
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
                .font(.callout.weight(.semibold)).monospacedDigit()
                .foregroundStyle(alertWhenNonZero && count > 0 ? Color.red : Color.primary)
            Text(verbatim: title).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
    }

    // MARK: - Right Column: Molecule Lab Room (Honest Key-Access & Lineage)

    private var moleculeRoomColumn: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("Molecule Lab Data Room", systemImage: "folder.badge.person.crop")
                    .font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                if !labs.isEmpty {
                    Picker("Lab", selection: $store.selectedLabID) {
                        ForEach(labs) { lab in
                            Text(verbatim: ScienceUI.nonEmpty(lab.name, lab.labId)).tag(lab.labId)
                        }
                    }
                    .labelsHidden().controlSize(.small).fixedSize()
                    .onChange(of: store.selectedLabID) { _, id in Task { await store.selectLab(id) } }
                }
            }

            if let lab = activeLab {
                VStack(alignment: .leading, spacing: 6) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill(lab.evidenceState == "liveVerified" ? "Live-verified" : (lab.evidenceState == "sourceObserved" ? "Source-observed (Read-Only)" : "Documented"), lab.evidenceState == "liveVerified" ? .ready : .attention)
                        StatusPill("Chain \(lab.chainId)", .off)
                        StatusPill(activeSnap?.envelopeVerified == true ? "Envelope Verified" : "Envelope Unverified · Fail-Closed", .attention)
                    }
                    ScienceUI.wrappedNote(lab.summary, color: .primary, lineLimit: 3)
                    HStack(alignment: .top, spacing: 6) {
                        Image(systemName: "key.horizontal").font(.caption).foregroundStyle(.orange)
                        ScienceUI.wrappedNote("Key access map: Private files are encrypted locally with Contributors + Owner + Molecule key service (NOT zero-knowledge). Unknown visibility defaults to Local Confidential.", color: .orange)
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
                        VStack(alignment: .leading, spacing: 6) {
                            HStack(spacing: 6) {
                                TextField("Member handle or 0x address", text: $roleMemberID)
                                    .textFieldStyle(.roundedBorder).font(.caption)
                                Picker("Role", selection: $roleTarget) {
                                    Text("Contributor").tag("contributor")
                                    Text("Viewer").tag("viewer")
                                    Text("Agent Contributor").tag("agentContributor")
                                }.labelsHidden().controlSize(.small).fixedSize()
                                Button("Queue") {
                                    let member = roleMemberID
                                    let role = roleTarget
                                    roleMemberID = ""
                                    Task { await store.proposeRoleChange(memberID: member, role: role) }
                                }
                                .buttonStyle(.cloakProminent).controlSize(.small)
                                .disabled(roleMemberID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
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

            if activeLabFiles.isEmpty {
                ScienceUI.wrappedNote("No files in this Molecule Lab yet.")
            } else {
                ForEach(activeLabFiles.prefix(labFilesLimit)) { file in
                    MoleculeFileLineageCard(file: file)
                }
                if activeLabFiles.count > labFilesLimit {
                    Button("Show more files (\(labFilesLimit.formatted()) of \(activeLabFiles.count.formatted()))") { labFilesLimit += 25 }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        .padding(14)
        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private var legalAndContractsCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(verbatim: activeSnap?.rightsInterpretation ?? "Rights interpretation: Not computed by Cloak")
                    .font(.callout.weight(.semibold)).foregroundStyle(.orange)
                    .accessibilityIdentifier("cloak.bio.rightsNotComputed")
                Spacer()
                StatusPill("Owner Role: Human Only", .working, symbol: "person.badge.shield.checkmark")
            }
            ScienceUI.wrappedNote("Holding a LabNFT or IP Token does not establish legal patent ownership. Base Labs contracts stay read-only until verified against an official Molecule deployment registry.")
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 260), spacing: 8)], spacing: 8) {
                ForEach((activeSnap?.contracts ?? []).prefix(10)) { c in
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: "\(c.name) · Chain \(c.chainId)").font(.caption.weight(.medium)).monospacedDigit()
                            Text(verbatim: c.address).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(c.address)
                        }.frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        StatusPill(c.evidenceState == "liveVerified" ? "Verified" : (c.evidenceState == "sourceObserved" ? "Observed" : "Docs"), c.evidenceState == "liveVerified" ? .ready : .attention)
                    }
                    .padding(8)
                    .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
                }
            }
        }
        .padding(14)
        .background(Color.primary.opacity(0.02), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private func handleFileDrop(_ providers: [NSItemProvider]) -> Bool {
        guard let provider = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) }) else {
            return false
        }
        provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
            let url: URL? = if let data = item as? Data {
                URL(dataRepresentation: data, relativeTo: nil)
            } else if let u = item as? URL {
                u
            } else {
                nil
            }
            guard let url, url.isFileURL else { return }
            Task { @MainActor in await store.stageLabFile(at: url) }
        }
        return true
    }
}

private struct MoleculeFileLineageCard: View {
    let file: LabFileEntryDTO
    @State private var isHovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            TMFlowLayout(spacing: 6) {
                Image(systemName: file.encryptedLocally ? "lock.doc" : "doc.text")
                    .font(.caption).foregroundStyle(file.encryptedLocally ? Color.accentColor : .orange)
                Text(verbatim: ScienceUI.nonEmpty(file.path, file.fileId))
                    .font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle).help(file.path)
                StatusPill("v\(file.version.formatted())", .off)
                if let badge = file.agentContributionBadge, !badge.isEmpty {
                    StatusPill(badge, .working, symbol: "cpu")
                } else {
                    StatusPill("Human Author", .off, symbol: "person")
                }
            }
            ScienceUI.wrappedNote(file.encryptionLabel, color: file.encryptedLocally ? .secondary : .orange)
            Text(verbatim: "SHA-256 \(file.contentSha256.prefix(18))… · \(ScienceUI.fileSize(file.sizeBytes)) · Zero-Knowledge: No")
                .font(.caption2.monospaced().monospacedDigit()).foregroundStyle(.secondary)
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(isHovered ? 0.045 : 0.02), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.07), lineWidth: 0.75))
        .onHover { isHovered = $0 }
    }
}
