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
    @State private var identsLimit = 25
    @State private var opsLimit = 20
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
        }
        .textSelection(.enabled)
        .task { store.refreshLocalEnvChecks() }
        .task(id: [settings.securityProfile.rawValue, "\(settings.offlineSessionEnforced)", supervisor.torSocket ?? ""]) {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return }
            #endif
            await store.syncAndLoad()
        }
    }

    private var headerBar: some View {
        @Bindable var store = store
        let gateAllowed = activeSnap?.networkGate.allowed == true
        let viaTor = activeSnap?.networkGate.viaTor == true
        let gateReason = activeSnap?.networkGate.reason.map { ScienceUI.nonEmpty($0, "") } ?? ""
        return VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 8) {
                HStack(spacing: 6) {
                    BrandLogoView(asset: .bio, size: 18)
                    BrandLogoView(asset: .molecule, size: 18)
                    Text("Bio & Molecule").font(.headline).accessibilityAddTraits(.isHeader)
                }
                StatusPill("Literature & Conformation Only", .ready, symbol: "book.closed")
                    .help("Literature & Conformational Science Only — binder design, sequence optimization, wet-lab protocols, and pathogen engineering are permanently blocked.")
                StatusPill(
                    gateAllowed ? (viaTor ? "Tor-Routed" : "Network Open") : "Local-Only · 0 B Outbound",
                    gateAllowed ? (viaTor ? .ready : .working) : .off,
                    symbol: gateAllowed ? "network" : "lock.shield"
                )
                if store.isBusy { ProgressView().controlSize(.small) }
                Picker("Privacy Profile", selection: $store.privacyProfile) {
                    ForEach(BioPrivacyProfileOption.allCases) { Text(verbatim: $0.title).tag($0) }
                }
                .labelsHidden().controlSize(.small).frame(maxWidth: 200)
                .accessibilityIdentifier("cloak.bio.privacyProfile")
                .onChange(of: store.privacyProfile) { _, _ in Task { await store.syncAndLoad() } }
                Button {
                    store.refreshLocalEnvChecks()
                    Task { await store.syncAndLoad() }
                } label: { Image(systemName: "arrow.clockwise") }
                    .buttonStyle(.cloakPush).controlSize(.small).accessibilityLabel("Refresh Bio & Molecule")
            }
            AdaptiveSplitRow(spacing: 12, verticalSpacing: 6) {
                AdaptiveSegmentedPicker(title: "Bio Section", selection: $store.selectedSubTab) {
                    ForEach(BioSubTab.allCases) { Text(verbatim: $0.rawValue).tag($0) }
                }.accessibilityIdentifier("cloak.bio.subTabs")
            } trailing: {
                if !gateReason.isEmpty {
                    Text(verbatim: gateReason).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail).help(gateReason)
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
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text("OpenLabs Index").font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                Text(verbatim: ScienceUI.plural(projects.count, "study", "studies"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            if projects.isEmpty {
                ScienceUI.wrappedNote("No OpenLabs projects loaded yet.")
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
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
                BioPagedFooter(total: projects.count, limit: $openlabsLimit, step: 25, noun: "studies")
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
        .bioCard(pad: 14, radius: 12, fill: 0.025)
    }

    private var identitiesAndOpsDisclosure: some View {
        let ops = activeSnap?.operations ?? []
        let idents = activeSnap?.identities ?? []
        return DisclosureGroup(isExpanded: $showGovernanceDrawer) {
            VStack(alignment: .leading, spacing: 10) {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 8)], spacing: 8) {
                    ForEach(idents.prefix(identsLimit)) { ident in
                        let identLabel = ScienceUI.nonEmpty(ident.label, ident.kind)
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                            Text(verbatim: identLabel).font(.caption.weight(.medium)).lineLimit(2)
                                .frame(minWidth: 0, alignment: .leading).help(identLabel)
                        } trailing: {
                            TMFlowLayout(spacing: 6) {
                                StatusPill(ident.configured ? "Configured" : "Not Set", ident.configured ? .ready : .off).fixedSize()
                                Text("No Agent").font(.caption2).foregroundStyle(.secondary).fixedSize()
                            }
                        }
                        .padding(8)
                        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
                    }
                }
                BioPagedFooter(total: idents.count, limit: $identsLimit, step: 25, noun: "identities")
                if ops.isEmpty {
                    ScienceUI.wrappedNote("No queued Bio/Molecule operations yet.")
                } else {
                    ForEach(ops.prefix(opsLimit)) { op in
                        AdaptiveSplitRow(alignment: .top, spacing: 8, verticalSpacing: 6) {
                            VStack(alignment: .leading, spacing: 2) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: op.summary).font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                                    StatusPill(op.phase, op.phase == "reconciling" ? .attention : .working)
                                }
                                Text(verbatim: "sha256 \(op.payloadSha256)").font(.caption2.monospaced()).foregroundStyle(.secondary)
                                    .lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).help(op.payloadSha256)
                                if !ScienceUI.nonEmpty(op.exactEffect, "").isEmpty {
                                    ScienceUI.wrappedNote(op.exactEffect)
                                }
                            }.frame(minWidth: 0, alignment: .leading)
                        } trailing: {
                            TMFlowLayout(spacing: 6) {
                                if op.phase == "prepared" {
                                    Button("Approve") { Task { await store.approveOperation(op) } }
                                        .buttonStyle(.cloakProminent).controlSize(.mini).fixedSize()
                                        .disabled(store.isBusy)
                                        .help("Human-only approval binding payload sha256:\(op.payloadSha256)")
                                }
                                if op.phase == "prepared" || op.phase == "approved" {
                                    Button("Cancel") { Task { await store.cancelOperation(opID: op.opId) } }
                                        .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                                        .disabled(store.isBusy)
                                }
                            }
                        }
                        .padding(8)
                        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
                    }
                    BioPagedFooter(total: ops.count, limit: $opsLimit, step: 20, noun: "ops")
                }
            }.padding(.top, 8)
        } label: {
            TMFlowLayout(spacing: 8) {
                Text(verbatim: "\(ScienceUI.plural(idents.count, "Isolated Identity", "Isolated Identities")) & Durable Operation Journal")
                    .font(.subheadline.weight(.semibold)).monospacedDigit()
                StatusPill(ScienceUI.plural(ops.count, "op", "ops"), ops.isEmpty ? .off : .working)
            }
        }
        .bioCard(pad: 14, radius: 12, fill: 0.02)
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
    let onAnalyze: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    var body: some View {
        let title = ScienceUI.nonEmpty(project.title, "Untitled Project")
        let summary = ScienceUI.nonEmpty(project.hypothesisSummary, "")
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: title).font(.callout.weight(.semibold)).lineLimit(2).help(title)
                StatusPill(project.evidenceState == "liveVerified" ? "Live-verified" : (project.evidenceState == "sourceObserved" ? "Source-observed" : "Documented"), project.evidenceState == "liveVerified" ? .ready : .off)
                Text(verbatim: ScienceUI.plural(Int(project.citationCount), "citation", "citations"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            if !summary.isEmpty { ScienceUI.wrappedNote(summary, lineLimit: 4).help(summary) }
            Spacer(minLength: 2)
            TMFlowLayout(spacing: 8) {
                Button("Analyze in marimo", action: onAnalyze).buttonStyle(.cloakProminent).controlSize(.small)
                if let url = URL(string: project.browserUrl), url.scheme == "https" {
                    Button("Open in Browser") { onExternalURL(url) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        .bioCard(pad: 12, radius: 10, fill: isHovered ? 0.045 : 0.025)
        .onHover { isHovered = $0 }
    }
}
