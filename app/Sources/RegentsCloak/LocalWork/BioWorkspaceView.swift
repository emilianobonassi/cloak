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
    @State private var showGovernanceDrawer = false

    init(
        settings: AppSettings,
        supervisor: Supervisor,
        openNotebook: @escaping @MainActor (String) -> Void,
        onExternalURL: @escaping (URL) -> Void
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
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if let err = store.errorText {
                        noticeCard(err, icon: "exclamationmark.triangle.fill", color: .red)
                    }
                    if let note = store.noticeText {
                        noticeCard(note, icon: "checkmark.shield.fill", color: .accentColor)
                    }
                    switch store.selectedSubTab {
                    case .explore: exploreWorkbench
                    case .research:
                        BioEvidenceWorkbenchView(
                            store: store, activeSnap: activeSnap,
                            openNotebook: openNotebook, onExternalURL: onExternalURL
                        )
                    case .labs:
                        BioMoleculeAirlockView(
                            store: store, activeSnap: activeSnap,
                            activeLabFiles: activeLabFiles, openNotebook: openNotebook
                        )
                    }
                    identitiesAndOpsDisclosure
                }
                .padding(18)
                .frame(maxWidth: 1120, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
            .textSelection(.enabled)
        }
        .task { store.refreshLocalEnvChecks() }
        .task(id: [settings.securityProfile.rawValue, "\(settings.offlineSessionEnforced)", supervisor.torSocket ?? ""]) {
            await store.syncAndLoad()
        }
    }

    private func noticeCard(_ text: String, icon: String, color: Color) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon).foregroundStyle(color)
            ScienceUI.wrappedNote(text, color: color == .red ? .red : .primary)
            Spacer()
        }
        .padding(10)
        .background(color.opacity(0.08), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(color.opacity(0.22), lineWidth: 0.75))
    }

    private var headerBar: some View {
        @Bindable var store = store
        let gateAllowed = activeSnap?.networkGate.allowed == true
        let viaTor = activeSnap?.networkGate.viaTor == true
        return VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 8) {
                Text("Bio & Molecule").font(.headline).accessibilityAddTraits(.isHeader)
                StatusPill("Literature & Conformational Science Only", .ready, symbol: "book.closed")
                StatusPill(
                    gateAllowed ? (viaTor ? "Tor-Routed" : "Network Open") : "Local-Only · 0 B Outbound",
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
                Button {
                    store.refreshLocalEnvChecks()
                    Task { await store.syncAndLoad() }
                } label: { Image(systemName: "arrow.clockwise") }
                    .buttonStyle(.cloakPush).controlSize(.small).accessibilityLabel("Refresh Bio & Molecule")
            }
            HStack(spacing: 12) {
                ViewThatFits(in: .horizontal) {
                    Picker("Bio Section", selection: $store.selectedSubTab) {
                        ForEach(BioSubTab.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                    }.pickerStyle(.segmented).labelsHidden().frame(maxWidth: 340)
                    Picker("Bio Section", selection: $store.selectedSubTab) {
                        ForEach(BioSubTab.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                    }.pickerStyle(.menu).labelsHidden()
                }.accessibilityIdentifier("cloak.bio.subTabs")
                if let reason = activeSnap?.networkGate.reason {
                    Text(verbatim: reason).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail).help(reason)
                }
            }
        }
        .padding(.horizontal, 18).padding(.vertical, 10).background(.bar.opacity(0.7))
    }

    @ViewBuilder
    private var exploreWorkbench: some View {
        @Bindable var store = store
        let isLocalOnly = activeSnap?.networkGate.allowed != true
        BioHardwareGaugeStrip(store: store, openNotebook: openNotebook, onExternalURL: onExternalURL)
        BioConformationStudioView(isLocalOnly: isLocalOnly) { pdbURL, summary in
            Task { await store.openBioEmu2Notebook(pdbURL: pdbURL, summary: summary, onOpenNotebook: openNotebook) }
        }
        openLabsIndexSection
        transportControlsCard
    }

    private var openLabsIndexSection: some View {
        let projects = activeSnap?.openlabs ?? []
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("OpenLabs Index").font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                Text(verbatim: ScienceUI.plural(projects.count, "study", "studies"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            if projects.isEmpty {
                ScienceUI.wrappedNote("No OpenLabs projects loaded yet.")
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 300), spacing: 12)], spacing: 12) {
                    ForEach(projects.prefix(openlabsLimit)) { proj in
                        OpenLabsExploreCard(
                            project: proj,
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
                if projects.count > openlabsLimit {
                    Button("Show more (\(openlabsLimit.formatted()) of \(projects.count.formatted()))") { openlabsLimit += 25 }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
    }

    private var transportControlsCard: some View {
        @Bindable var store = store
        return VStack(alignment: .leading, spacing: 8) {
            Text("Transport & Anonymity Policy").font(.subheadline.weight(.semibold))
            Toggle("Require Tor SOCKS5 (fail closed — zero clearnet fallback)", isOn: $store.requireTor)
                .font(.callout)
                .onChange(of: store.requireTor) { _, _ in Task { await store.syncAndLoad() } }
            Toggle("Allow Anon-mode public reads over Tor only", isOn: $store.allowAnonPublicReads)
                .font(.callout)
                .onChange(of: store.allowAnonPublicReads) { _, _ in Task { await store.syncAndLoad() } }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private var identitiesAndOpsDisclosure: some View {
        let ops = activeSnap?.operations ?? []
        let idents = activeSnap?.identities ?? []
        return DisclosureGroup(isExpanded: $showGovernanceDrawer) {
            VStack(alignment: .leading, spacing: 10) {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 8)], spacing: 8) {
                    ForEach(idents) { ident in
                        HStack {
                            Text(verbatim: ident.label).font(.caption.weight(.medium))
                            Spacer()
                            StatusPill(ident.configured ? "Configured" : "Not Set", ident.configured ? .ready : .off)
                            Text("No Agent").font(.caption2).foregroundStyle(.secondary)
                        }
                        .padding(8)
                        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
                    }
                }
                if ops.isEmpty {
                    ScienceUI.wrappedNote("No queued Bio/Molecule operations yet.")
                } else {
                    ForEach(ops.prefix(10)) { op in
                        HStack(alignment: .top, spacing: 8) {
                            VStack(alignment: .leading, spacing: 2) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: op.summary).font(.caption.weight(.medium))
                                    StatusPill(op.phase, op.phase == "reconciling" ? .attention : .working)
                                }
                                Text(verbatim: "sha256 \(op.payloadSha256.prefix(16))… · \(op.exactEffect)").font(.caption2).foregroundStyle(.secondary)
                            }
                            Spacer()
                            HStack(spacing: 6) {
                                if op.phase == "prepared" {
                                    Button("Approve") { Task { await store.approveOperation(op) } }
                                        .buttonStyle(.cloakProminent).controlSize(.mini)
                                        .disabled(store.isBusy)
                                        .help("Human-only approval binding payload sha256:\(op.payloadSha256.prefix(12))…")
                                }
                                if op.phase == "prepared" || op.phase == "approved" {
                                    Button("Cancel") { Task { await store.cancelOperation(opID: op.opId) } }
                                        .buttonStyle(.cloakPush).controlSize(.mini)
                                        .disabled(store.isBusy)
                                }
                            }
                        }
                        .padding(8)
                        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
                    }
                }
            }.padding(.top, 8)
        } label: {
            HStack(spacing: 8) {
                Text("5 Isolated Identities & Durable Operation Journal").font(.subheadline.weight(.semibold))
                StatusPill(ScienceUI.plural(ops.count, "op", "ops"), ops.isEmpty ? .off : .working)
            }
        }
        .padding(14)
        .background(Color.primary.opacity(0.02), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }
}

private struct OpenLabsExploreCard: View {
    let project: OpenLabsProjectDTO
    let onAnalyze: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: ScienceUI.nonEmpty(project.title, "Untitled Project")).font(.callout.weight(.semibold))
                StatusPill(project.evidenceState == "liveVerified" ? "Live-verified" : (project.evidenceState == "sourceObserved" ? "Source-observed" : "Documented"), project.evidenceState == "liveVerified" ? .ready : .off)
                Text(verbatim: ScienceUI.plural(Int(project.citationCount), "citation", "citations"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            ScienceUI.wrappedNote(project.hypothesisSummary, lineLimit: 4)
            Spacer(minLength: 2)
            TMFlowLayout(spacing: 8) {
                Button("Analyze in marimo", action: onAnalyze).buttonStyle(.cloakProminent).controlSize(.small)
                if let url = URL(string: project.browserUrl), url.scheme == "https" {
                    Button("Open in Browser") { onExternalURL(url) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(isHovered ? 0.045 : 0.025), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
        .onHover { isHovered = $0 }
    }
}
