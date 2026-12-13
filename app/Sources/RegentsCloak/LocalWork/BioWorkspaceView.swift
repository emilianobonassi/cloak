import AppKit
import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

struct BioWorkspaceView: View {
    @Bindable var settings: AppSettings
    let supervisor: Supervisor
    let openNotebook: @MainActor (String) -> Void
    let onExternalURL: (URL) -> Void
    @State private var store: BioStore
    @State private var openlabsLimit = 25
    @State private var labFilesLimit = 25

    init(
        settings: AppSettings,
        supervisor: Supervisor,
        openNotebook: @escaping @MainActor (String) -> Void,
        onExternalURL: @escaping (URL) -> Void = { NSWorkspace.shared.open($0) }
    ) {
        self.settings = settings
        self.supervisor = supervisor
        self.openNotebook = openNotebook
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

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            headerBar
            Divider()
            Form {
                if let err = store.errorText {
                    Section { noticeLabel(err, icon: "exclamationmark.triangle.fill", color: .red) }
                }
                if let note = store.noticeText {
                    Section { noticeLabel(note, icon: "checkmark.shield.fill", color: .secondary) }
                }
                switch store.selectedSubTab {
                case .explore: exploreSections
                case .research: researchSections
                case .labs: labsSections
                }
                identitiesAndOpsSection
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .contentMargins(.top, 8, for: .scrollContent)
            .textSelection(.enabled)
        }
        .task(id: [settings.securityProfile.rawValue, "\(settings.offlineSessionEnforced)", supervisor.torSocket ?? ""]) {
            await store.syncAndLoad()
        }
    }

    private func noticeLabel(_ text: String, icon: String, color: Color) -> some View {
        Label { ScienceUI.wrappedNote(text, color: color) } icon: { Image(systemName: icon).foregroundStyle(color) }
    }

    private var headerBar: some View {
        @Bindable var store = store
        let gateAllowed = activeSnap?.networkGate.allowed == true
        let viaTor = activeSnap?.networkGate.viaTor == true
        return VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 8) {
                Text("Bio & Molecule").font(.headline).accessibilityAddTraits(.isHeader)
                StatusPill("Literature & Evidence Only", .ready, symbol: "book.closed")
                StatusPill(
                    gateAllowed ? (viaTor ? "Tor-Routed" : "Network Open") : "Local-Only · Zero Outbound",
                    gateAllowed ? (viaTor ? .ready : .working) : .off,
                    symbol: gateAllowed ? "network" : "lock.shield"
                )
                if store.isBusy { ProgressView().controlSize(.small) }
                Picker("Privacy Profile", selection: $store.privacyProfile) {
                    ForEach(BioPrivacyProfileOption.allCases) { Text(verbatim: $0.title).tag($0) }
                }
                .labelsHidden().controlSize(.small).fixedSize()
                .accessibilityIdentifier("cloak.bio.privacyProfile")
                .onChange(of: store.privacyProfile) { _, _ in Task { await store.syncAndLoad() } }
                Button { Task { await store.syncAndLoad() } } label: { Image(systemName: "arrow.clockwise") }
                    .buttonStyle(.cloakPush).controlSize(.small).accessibilityLabel("Refresh Bio & Molecule")
            }
            ViewThatFits(in: .horizontal) {
                Picker("Bio Section", selection: $store.selectedSubTab) {
                    ForEach(BioSubTab.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                }.pickerStyle(.segmented).labelsHidden().frame(maxWidth: 360)
                Picker("Bio Section", selection: $store.selectedSubTab) {
                    ForEach(BioSubTab.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                }.pickerStyle(.menu).labelsHidden()
            }.accessibilityIdentifier("cloak.bio.subTabs")
            if let reason = activeSnap?.networkGate.reason {
                noticeLabel(reason, icon: "hand.raised.fill", color: .secondary)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10).background(.bar.opacity(0.65))
    }

    @ViewBuilder
    private var exploreSections: some View {
        let hw = MacHardwareProfile.current
        let scienceModels = LocalModelCatalog.records(for: .science, memoryGiB: hw.memoryGiB, chipTier: Self.localChipTier(hw.tier))
        if !scienceModels.isEmpty {
            Section("Local Metal Scientific Models (On-Device · Data Stays on Mac)") {
                ForEach(scienceModels) { model in
                    let fits = model.fits(memoryGiB: hw.memoryGiB)
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: model.name).font(.callout.weight(.semibold))
                            if let badge = model.highlightBadge { StatusPill(badge, .ready, symbol: "atom") }
                            StatusPill(fits ? "Fits \(hw.memoryGiB) GB Mac" : "Needs \(model.minMacRAMGiB) GB", fits ? .ready : .attention)
                            StatusPill(model.license, .off)
                        }
                        Text(verbatim: model.resourceSummary).font(.caption).foregroundStyle(.secondary).monospacedDigit()
                        ScienceUI.wrappedNote(model.usedFor, color: .primary)
                        Text(verbatim: store.localScienceEnvSummary).font(.caption2.monospaced()).foregroundStyle(.secondary)
                        TMFlowLayout(spacing: 8) {
                            Button("Open BioEmu2-MLX Notebook in marimo") {
                                Task { await store.openBioEmu2Notebook(onOpenNotebook: openNotebook) }
                            }.buttonStyle(.cloakProminent).controlSize(.small)
                            if let url = model.repositoryURL {
                                Button("Open on Hugging Face") { onExternalURL(url) }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                            }
                        }
                    }.padding(.vertical, 3)
                }
            }
        }
        Section("OpenLabs & OpenLabs Index (Science-First)") {
            let projects = activeSnap?.openlabs ?? []
            if projects.isEmpty {
                ScienceUI.wrappedNote("No OpenLabs projects loaded yet.")
            } else {
                ForEach(projects.prefix(openlabsLimit)) { proj in
                    VStack(alignment: .leading, spacing: 5) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: ScienceUI.nonEmpty(proj.title, "Untitled Project")).font(.callout.weight(.semibold))
                            StatusPill(evidenceLabel(proj.evidenceState), evidenceTone(proj.evidenceState))
                            StatusPill(ScienceUI.plural(Int(proj.citationCount), "citation", "citations"), .off)
                        }
                        ScienceUI.wrappedNote(proj.hypothesisSummary, lineLimit: 5)
                        TMFlowLayout(spacing: 8) {
                            Button("Analyze in Notebook") {
                                Task {
                                    await store.analyzeInNotebook(
                                        title: ScienceUI.nonEmpty(proj.title, "Bio Analysis"),
                                        summary: proj.hypothesisSummary,
                                        citations: ["OpenLabs: \(proj.projectId) (\(proj.browserUrl))"],
                                        onOpenNotebook: openNotebook
                                    )
                                }
                            }.buttonStyle(.cloakProminent).controlSize(.small)
                            if let url = URL(string: proj.browserUrl), url.scheme == "https" {
                                Button("Open in Browser") { onExternalURL(url) }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                            }
                        }
                    }.padding(.vertical, 2)
                }
                if projects.count > openlabsLimit {
                    Button("Show more (\(openlabsLimit.formatted()) of \(projects.count.formatted()))") { openlabsLimit += 25 }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        Section("Privacy & Transport Controls") {
            Toggle("Require Tor SOCKS5 (fail closed — zero clearnet fallback)", isOn: $store.requireTor)
                .onChange(of: store.requireTor) { _, _ in Task { await store.syncAndLoad() } }
            Toggle("Allow Anon-mode public reads over Tor only", isOn: $store.allowAnonPublicReads)
                .onChange(of: store.allowAnonPublicReads) { _, _ in Task { await store.syncAndLoad() } }
        }
    }

    @ViewBuilder
    private var researchSections: some View {
        @Bindable var store = store
        Section("BIOS Literature & Evidence Query (Safety Boundary Enforced)") {
            ScienceUI.wrappedNote(
                "Strictly limited to papers, patents, clinical trials, public databases, and evidence synthesis. "
                    + "Binder design, sequence optimization, wet-lab execution, and pathogen engineering are excluded."
            )
            TMFlowLayout(spacing: 8) {
                Picker("Query Kind", selection: $store.researchQueryKind) {
                    Text("Papers").tag("papers")
                    Text("Patents").tag("patents")
                    Text("Clinical Trials").tag("clinicalTrials")
                    Text("Public Database").tag("publicDatabase")
                    Text("Evidence Synthesis").tag("evidenceSynthesis")
                }.labelsHidden().fixedSize()
                TextField("Ask a literature or evidence synthesis question…", text: $store.researchQuestion)
                    .textFieldStyle(.roundedBorder).frame(minWidth: 200, maxWidth: .infinity)
                Button("Disclosure Preview") { Task { await store.previewLiteratureResearch() } }
                    .buttonStyle(.cloakProminent).controlSize(.small)
                    .disabled(store.researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
            }
            if let prev = store.researchPreview {
                VStack(alignment: .leading, spacing: 4) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill(prev.mode, .ready)
                        StatusPill("SHA-256 \(prev.disclosurePreview.payloadSha256.prefix(12))…", .working)
                        StatusPill(prev.disclosurePreview.reversible ? "Reversible" : "Non-reversible if sent", .attention)
                    }
                    Text(verbatim: prev.disclosurePreview.exactPreview)
                        .font(.caption.monospaced()).padding(6)
                        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                    Text(verbatim: prev.note).font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
        Section("Cached Research Notebooks (Separated Provenance · Peer Review · Correctness)") {
            let items = activeSnap?.cachedResearch ?? []
            if items.isEmpty {
                ScienceUI.wrappedNote("No cached literature syntheses yet.")
            } else {
                ForEach(items.prefix(25)) { item in
                    VStack(alignment: .leading, spacing: 5) {
                        Text(verbatim: ScienceUI.nonEmpty(item.question, "Untitled Query")).font(.callout.weight(.semibold))
                        ScienceUI.wrappedNote(item.synthesisMarkdown, color: .primary, lineLimit: 6)
                        TMFlowLayout(spacing: 6) {
                            StatusPill("Provenance: \(item.authorIdentity)", .off)
                            StatusPill("Peer Review: \(item.peerReviewStatus)", .attention)
                            StatusPill("Correctness: \(item.correctnessAssessment)", .working)
                        }
                        Button("Analyze in Notebook") {
                            Task {
                                await store.analyzeInNotebook(
                                    title: "Research: \(item.researchId)",
                                    summary: "\(item.question)\n\n\(item.synthesisMarkdown)",
                                    citations: item.citations,
                                    onOpenNotebook: openNotebook
                                )
                            }
                        }.buttonStyle(.cloakPush).controlSize(.small)
                    }.padding(.vertical, 2)
                }
            }
        }
    }

    @ViewBuilder
    private var labsSections: some View {
        @Bindable var store = store
        let labs = activeSnap?.labs ?? []
        let activeLab = labs.first(where: { $0.labId == store.selectedLabID }) ?? labs.first
        Section("Molecule Labs") {
            if labs.isEmpty {
                ScienceUI.wrappedNote("No Molecule Labs configured yet.")
            } else {
                Picker("Lab", selection: $store.selectedLabID) {
                    ForEach(labs) { lab in
                        Text(verbatim: "\(ScienceUI.nonEmpty(lab.name, lab.labId)) (\(lab.category))").tag(lab.labId)
                    }
                }.onChange(of: store.selectedLabID) { _, id in Task { await store.selectLab(id) } }
                if let lab = activeLab {
                    VStack(alignment: .leading, spacing: 6) {
                        TMFlowLayout(spacing: 6) {
                            StatusPill(evidenceLabel(lab.evidenceState), evidenceTone(lab.evidenceState))
                            StatusPill("Chain \(lab.chainId)", .off)
                            StatusPill(activeSnap?.envelopeVerified == true ? "Envelope Verified" : "Envelope Unverified (Fail-Closed)", .attention)
                        }
                        ScienceUI.wrappedNote(lab.summary, lineLimit: 4)
                        ScienceUI.wrappedNote(lab.privacyNote, color: .orange)
                        TMFlowLayout(spacing: 8) {
                            Button("Pick File & Stage Locally…") { Task { await store.pickAndStageLabFile() } }
                                .buttonStyle(.cloakProminent).controlSize(.small)
                            Button("Analyze Lab in Notebook") {
                                Task {
                                    await store.analyzeInNotebook(
                                        title: "Lab Analysis: \(ScienceUI.nonEmpty(lab.name, lab.labId))",
                                        summary: lab.summary,
                                        citations: activeLabFiles.prefix(25).map { "\($0.path) (sha256:\($0.contentSha256.prefix(12)))" },
                                        onOpenNotebook: openNotebook
                                    )
                                }
                            }.buttonStyle(.cloakPush).controlSize(.small)
                        }
                    }
                }
            }
        }
        Section("Data Room Files (Honest Non-ZK Encryption & Agent Attribution)") {
            if activeLabFiles.isEmpty {
                ScienceUI.wrappedNote("No files in this Molecule Lab yet.")
            } else {
                ForEach(activeLabFiles.prefix(labFilesLimit)) { file in
                    VStack(alignment: .leading, spacing: 4) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: ScienceUI.nonEmpty(file.path, file.fileId))
                                .font(.callout.weight(.medium)).lineLimit(2).truncationMode(.middle).help(file.path)
                            StatusPill("v\(file.version.formatted())", .off)
                            if let badge = file.agentContributionBadge, !badge.isEmpty { StatusPill(badge, .working, symbol: "cpu") }
                        }
                        ScienceUI.wrappedNote(file.encryptionLabel, color: file.encryptedLocally ? .blue : .orange)
                        Text(verbatim: "SHA-256 \(file.contentSha256.prefix(20))… · \(ScienceUI.fileSize(file.sizeBytes)) · Zero-Knowledge: No")
                            .font(.caption2.monospaced().monospacedDigit()).foregroundStyle(.secondary)
                    }.padding(.vertical, 2)
                }
                if activeLabFiles.count > labFilesLimit {
                    Button("Show more files (\(labFilesLimit.formatted()) of \(activeLabFiles.count.formatted()))") { labFilesLimit += 25 }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        Section("Legal Rights & Read-Only Contract Manifest") {
            Text(verbatim: activeSnap?.rightsInterpretation ?? "Rights interpretation: Not computed by Cloak")
                .font(.callout.weight(.semibold)).foregroundStyle(.orange)
                .accessibilityIdentifier("cloak.bio.rightsNotComputed")
            ScienceUI.wrappedNote("Holding a LabNFT or IP Token does not establish legal patent ownership. Base Labs contracts stay read-only until verified against an official Molecule deployment registry.")
            ForEach((activeSnap?.contracts ?? []).prefix(10)) { c in
                HStack(alignment: .top, spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: "\(c.name) (Chain \(c.chainId))").font(.caption.weight(.semibold)).monospacedDigit()
                        Text(verbatim: c.address).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(c.address)
                    }.frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                    StatusPill(evidenceLabel(c.evidenceState), evidenceTone(c.evidenceState))
                }
            }
        }
    }

    @ViewBuilder
    private var identitiesAndOpsSection: some View {
        Section("5 Isolated Identities & Durable Operation Journal") {
            ForEach(activeSnap?.identities ?? []) { ident in
                HStack {
                    Text(verbatim: ident.label).font(.caption)
                    Spacer()
                    StatusPill(ident.configured ? "Configured" : "Not Set", ident.configured ? .ready : .off)
                    StatusPill("Agent Access: Never", .working)
                }
            }
            ForEach((activeSnap?.operations ?? []).prefix(10)) { op in
                VStack(alignment: .leading, spacing: 2) {
                    TMFlowLayout(spacing: 6) {
                        Text(verbatim: op.summary).font(.caption.weight(.medium))
                        StatusPill(op.phase, op.phase == "reconciling" ? .attention : .working)
                    }
                    Text(verbatim: "sha256 \(op.payloadSha256.prefix(16))… · \(op.exactEffect)").font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
    }

    private static func localChipTier(_ tier: MacHardwareProfile.ChipTier) -> LocalChipTier {
        switch tier {
        case .base: .base
        case .pro: .pro
        case .max: .max
        case .ultra: .ultra
        }
    }

    private func evidenceLabel(_ raw: String) -> String {
        switch raw {
        case "liveVerified": "Live-verified"
        case "sourceObserved": "Source-observed"
        default: "Documented"
        }
    }

    private func evidenceTone(_ raw: String) -> Tone {
        switch raw {
        case "liveVerified": .ready
        case "sourceObserved": .attention
        default: .off
        }
    }
}
