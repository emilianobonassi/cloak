import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct NotebookLibraryView: View {
    @Bindable var settings: AppSettings
    @Bindable var selection: LocalWorkspaceView.Selection
    @State private var store: NotebookStore
    @State private var showAllWarnings = false
    @State private var confirmExternalURL: URL?

    init(settings: AppSettings, selection: LocalWorkspaceView.Selection) {
        self.settings = settings
        self.selection = selection
        self._store = State(initialValue: NotebookStore(settings: settings))
    }

    private var activeSnapshot: NotebookLibrarySnapshotDTO? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let mock = BreakUIStore.shared.notebookBreakSnapshot { return mock }
        #endif
        return store.snapshot
    }

    private var activeDocument: NotebookDocumentDTO? {
        guard let list = activeSnapshot?.notebooks else { return nil }
        return store.selectedNotebookID.flatMap { id in list.first { $0.documentId == id } } ?? list.first
    }

    var body: some View {
        @Bindable var store = store
        HSplitView {
            sidebarPane.frame(minWidth: 220, idealWidth: 250, maxWidth: 300)
            documentPane.frame(minWidth: 360, maxWidth: .infinity, maxHeight: .infinity)
            if store.showInspector, let doc = activeDocument {
                inspectorPane(doc).frame(minWidth: 260, idealWidth: 300, maxWidth: 340)
            }
        }
        .task(id: selection.selectedNotebookID) { await store.loadSnapshot(selecting: selection.selectedNotebookID) }
        .onChange(of: store.selectedNotebookID) { _, _ in showAllWarnings = false }
        .onChange(of: settings.offlineSessionEnforced) { _, _ in store.handlePolicyChange() }
        .onChange(of: settings.securityProfile) { _, _ in store.handlePolicyChange() }
        .onDisappear { store.stopActiveSession() }
        .cloakExternalBrowserSheet($confirmExternalURL)
    }

    private var sidebarPane: some View {
        @Bindable var store = store
        return VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Notebooks").font(.headline).accessibilityAddTraits(.isHeader)
                    Spacer()
                    StatusPill("marimo \(activeSnapshot?.pinnedMarimoVersion ?? "0.26.1")", .off)
                }
                HStack(spacing: 6) {
                    TextField("New notebook title…", text: $store.newNotebookTitle)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await store.createNotebook() } }
                    Button("New") { Task { await store.createNotebook() } }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                        .accessibilityIdentifier("cloak.notebooks.createButton")
                }
                Button { Task { await store.importIpynbFromPanel() } } label: {
                    Label("Import .ipynb (Source Only)…", systemImage: "square.and.arrow.down")
                }.buttonStyle(.cloakPush).controlSize(.small)
            }.padding(12)
            Divider()
            List(activeSnapshot?.notebooks ?? [], selection: $store.selectedNotebookID) { doc in
                let displayTitle = ScienceUI.nonEmpty(doc.title, "Untitled Notebook")
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        Text(verbatim: displayTitle).font(.callout.weight(.medium))
                            .lineLimit(1).truncationMode(.tail).help(displayTitle)
                            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        StatusPill(doc.provenance.origin, .off)
                    }
                    HStack(spacing: 6) {
                        StatusPill(trustShortLabel(doc.trustState), doc.trustState == "sourceOnly" ? .attention : .ready)
                        Text(verbatim: "rev \(doc.localDocumentRevision.formatted()) · \(ScienceUI.plural(doc.cells.count, "cell", "cells"))")
                            .font(.caption2).monospacedDigit().foregroundStyle(.secondary).lineLimit(1)
                    }
                }.padding(.vertical, 2).tag(doc.documentId)
            }.listStyle(.sidebar)
        }
    }

    @ViewBuilder
    private var documentPane: some View {
        if let doc = activeDocument {
            VStack(spacing: 0) {
                documentToolbar(doc)
                Divider()
                if let err = store.errorText { InlineNoticeBanner(err, tone: .blocked).padding(.horizontal, 12).padding(.top, 8) }
                if let note = store.noticeText { InlineNoticeBanner(note, tone: .working).padding(.horizontal, 12).padding(.top, 8) }
                if doc.trustState == "sourceOnly" { trustBanner(doc) }
                if doc.dirtyTransientOutputsLost {
                    InlineNoticeBanner(
                        "Crash recovery restored durable .py source (sha256 \(doc.sourceSha256.prefix(12))…). Transient Python kernel outputs were lost.",
                        tone: .attention
                    ).padding(.horizontal, 12).padding(.top, 6)
                }
                if !doc.conversionWarnings.isEmpty { warningsBox(doc.conversionWarnings) }
                let pendingDiffs = doc.proposedEdits.filter { !$0.committed }
                if let url = store.activeEditorURL, let spec = store.activeLaunchSpec, spec.documentId == doc.documentId {
                    if !pendingDiffs.isEmpty {
                        ScrollView {
                            VStack(spacing: 8) {
                                ForEach(pendingDiffs.prefix(3)) { prop in
                                    let oldCode = doc.cells.first(where: { $0.cellId == prop.cellId })?.code ?? ""
                                    NotebookCellDiffCard(
                                        proposal: prop, existingCode: oldCode,
                                        networkLabel: doc.networkPolicy.label, fileGrantsCount: doc.fileGrants.count,
                                        isBusy: store.isBusy,
                                        onCommit: { Task { await store.commitProposal(docID: doc.documentId, proposalID: prop.proposalId) } },
                                        onDismiss: { Task { await store.dismissProposal(docID: doc.documentId, proposalID: prop.proposalId) } }
                                    )
                                }
                            }.padding(10)
                        }.frame(maxHeight: 220)
                        Divider()
                    }
                    MarimoWebView(url: url, allowedPort: spec.port) { target in
                        confirmExternalURL = target
                    }.frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    sourcePreviewPane(doc)
                }
            }
        } else {
            ContentUnavailableView {
                Label("First-Class marimo Notebooks", systemImage: "doc.text.magnifyingglass")
            } description: {
                Text("Create a local-first .py notebook or import a .ipynb file. Execution defaults to Source Only with network Off and zero wallet exposure.")
            } actions: {
                Button("Create Notebook") { Task { await store.createNotebook() } }.buttonStyle(.cloakProminent)
            }
        }
    }

    private func warningsBox(_ warnings: [String]) -> some View {
        let visible = showAllWarnings ? warnings : Array(warnings.prefix(3))
        return VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(verbatim: "Import Warnings (\(warnings.count.formatted()))")
                    .font(.caption.weight(.semibold)).foregroundStyle(.orange).monospacedDigit()
                Spacer()
                if warnings.count > 3 {
                    Button(showAllWarnings ? "Collapse" : "Show all \(warnings.count.formatted())") { showAllWarnings.toggle() }
                        .buttonStyle(.cloakPush).controlSize(.mini)
                }
            }
            ForEach(Array(visible.enumerated()), id: \.offset) { _, w in
                ScienceUI.wrappedNote("• \(w)")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10).background(Color.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
        .padding(.horizontal, 12).padding(.top, 6)
    }

    private func documentToolbar(_ doc: NotebookDocumentDTO) -> some View {
        let displayTitle = ScienceUI.nonEmpty(doc.title, "Untitled Notebook")
        return HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: displayTitle).font(.headline).lineLimit(1).truncationMode(.tail).help(displayTitle)
                TMFlowLayout(spacing: 6) {
                    StatusPill("Local · \(doc.networkPolicy.label)", .ready, symbol: "lock.shield")
                    StatusPill(trustShortLabel(doc.trustState), doc.trustState == "sourceOnly" ? .attention : .working)
                    let pendingCount = doc.proposedEdits.filter { !$0.committed }.count
                    if pendingCount > 0 {
                        StatusPill(ScienceUI.plural(pendingCount, "Agent Diff", "Agent Diffs"), .working, symbol: "sparkles")
                    }
                }
            }.frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                if store.activeEditorURL != nil && store.activeLaunchSpec?.documentId == doc.documentId {
                    Button("Interrupt / Stop") { Task { await store.interruptActiveRun(docID: doc.documentId) } }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                } else {
                    Button("Launch Editor") { Task { await store.launchEmbeddedEditor(docID: doc.documentId) } }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(doc.trustState == "sourceOnly")
                }
                Button { store.showInspector.toggle() } label: { Image(systemName: "sidebar.right") }
                    .buttonStyle(.cloakPush).controlSize(.small)
                    .accessibilityLabel(store.showInspector ? "Hide Inspector" : "Show Inspector")
            }.fixedSize()
        }.padding(.horizontal, 14).padding(.vertical, 8).background(.bar.opacity(0.65))
    }

    private func trustBanner(_ doc: NotebookDocumentDTO) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Label("Untrusted · Source Only — zero Python executed. Review source before choosing a runtime.", systemImage: "shield.lefthalf.filled")
                .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            TMFlowLayout(spacing: 6) {
                Button("Run WASM") { Task { await store.updateTrustAndRuntime(docID: doc.documentId, trust: .wasm, runtime: .wasm) } }.buttonStyle(.cloakPush).controlSize(.small)
                Button("Run Sealed") { Task { await store.updateTrustAndRuntime(docID: doc.documentId, trust: .sealed, runtime: .sealedVm) } }.buttonStyle(.cloakPush).controlSize(.small)
                Button("Trust Locally") { Task { await store.updateTrustAndRuntime(docID: doc.documentId, trust: .localTrusted, runtime: .localPython) } }.buttonStyle(.cloakProminent).controlSize(.small)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(10).background(Color.orange.opacity(0.09))
        .accessibilityIdentifier("cloak.notebooks.trustBanner")
    }

    private func sourcePreviewPane(_ doc: NotebookDocumentDTO) -> some View {
        let pending = doc.proposedEdits.filter { !$0.committed }
        let knownCellIDs = Set(doc.cells.map(\.cellId))
        let newCellProposals = pending.filter { !knownCellIDs.contains($0.cellId) }
        return ScrollView {
            LazyVStack(alignment: .leading, spacing: 10) {
                ForEach(newCellProposals) { prop in
                    NotebookCellDiffCard(
                        proposal: prop, existingCode: "",
                        networkLabel: doc.networkPolicy.label, fileGrantsCount: doc.fileGrants.count,
                        isBusy: store.isBusy,
                        onCommit: { Task { await store.commitProposal(docID: doc.documentId, proposalID: prop.proposalId) } },
                        onDismiss: { Task { await store.dismissProposal(docID: doc.documentId, proposalID: prop.proposalId) } }
                    )
                }
                if doc.cells.isEmpty {
                    ScienceUI.wrappedNote("This notebook has no cells yet.")
                } else {
                    ForEach(doc.cells) { cell in
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(pending.filter { $0.cellId == cell.cellId }) { prop in
                                NotebookCellDiffCard(
                                    proposal: prop, existingCode: cell.code,
                                    networkLabel: doc.networkPolicy.label, fileGrantsCount: doc.fileGrants.count,
                                    isBusy: store.isBusy,
                                    onCommit: { Task { await store.commitProposal(docID: doc.documentId, proposalID: prop.proposalId) } },
                                    onDismiss: { Task { await store.dismissProposal(docID: doc.documentId, proposalID: prop.proposalId) } }
                                )
                            }
                            HStack {
                                Text(verbatim: ScienceUI.nonEmpty(cell.name, cell.cellId))
                                    .font(.caption.monospaced().weight(.semibold)).lineLimit(1).truncationMode(.tail)
                                StatusPill(cell.cellType.uppercased(), .off)
                                Spacer()
                            }
                            Text(verbatim: cell.code).font(.system(.caption, design: .monospaced))
                                .frame(maxWidth: .infinity, alignment: .leading).padding(8)
                                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                        }
                    }
                }
            }.padding(14)
        }.textSelection(.enabled)
    }

    private func inspectorPane(_ doc: NotebookDocumentDTO) -> some View {
        @Bindable var store = store
        return VStack(spacing: 0) {
            TMFlowLayout(spacing: 4) {
                ForEach(NotebookInspectorTab.allCases) { tab in
                    let sel = store.inspectorTab == tab
                    Button { store.inspectorTab = tab } label: {
                        Text(verbatim: tab.rawValue).font(.caption2.weight(sel ? .semibold : .medium))
                            .padding(.horizontal, 8).padding(.vertical, 4)
                            .background(sel ? Color.accentColor.opacity(0.18) : Color.primary.opacity(0.05), in: Capsule())
                            .foregroundStyle(sel ? Color.accentColor : .secondary)
                    }.buttonStyle(.plain).accessibilityAddTraits(sel ? .isSelected : [])
                }
            }.frame(maxWidth: .infinity, alignment: .leading).padding(8)
            Divider()
            Form {
                switch store.inspectorTab {
                case .runtime:
                    Section("Runtime & Isolation") {
                        LabeledContent("Runtime", value: doc.runtimeKind)
                        LabeledContent("Trust Level", value: trustShortLabel(doc.trustState))
                        LabeledContent("Network", value: doc.networkPolicy.label)
                        LabeledContent("Wallet Signing", value: "Forbidden (Proposals Only)")
                        Text(verbatim: activeSnapshot?.sandboxHonestyNotice ?? "").font(.caption2).foregroundStyle(.orange)
                        Button("Check WASM (MW) Compatibility") { Task { await store.checkWasm(docID: doc.documentId) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                        if let rep = store.wasmReport {
                            StatusPill(rep.compatible ? "WASM Compatible" : "WASM Incompatible (\(rep.incompatiblePackages.joined(separator: ", ")))", rep.compatible ? .ready : .blocked)
                            Text(verbatim: rep.equivalenceNotice).font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                    Section("PEP 723 Dependencies") {
                        if doc.dependencies.isEmpty {
                            Text("Only pinned marimo runtime configured.").font(.caption2).foregroundStyle(.secondary)
                        } else {
                            ForEach(doc.dependencies, id: \.self) { dep in Text(verbatim: dep).font(.caption.monospaced()) }
                        }
                        HStack {
                            TextField("e.g. polars>=1.0", text: $store.newDependencySpec).textFieldStyle(.roundedBorder)
                            Button("Add") { Task { await store.addDependency(docID: doc.documentId) } }.controlSize(.small)
                        }
                    }
                case .access:
                    Section("Explicit File Grants (Zero $HOME Access)") {
                        if doc.fileGrants.isEmpty {
                            ScienceUI.wrappedNote("Isolated workspace only. No host folders mounted.")
                        } else {
                            ForEach(doc.fileGrants.prefix(25)) { g in
                                VStack(alignment: .leading) {
                                    Text(verbatim: ScienceUI.nonEmpty(g.label, g.grantId)).font(.caption.weight(.medium)).lineLimit(1).truncationMode(.middle)
                                    Text(verbatim: "\(g.readOnly ? "Read-only" : "Read-write") · \(g.path)").font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(g.path)
                                }
                            }
                        }
                        Button("Grant Read-Only File…") { Task { await store.attachReadOnlyFile(docID: doc.documentId) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                    }
                case .provenance:
                    Section("Reproducible Provenance") {
                        LabeledContent("Origin", value: doc.provenance.origin)
                        LabeledContent("marimo", value: doc.provenance.marimoVersion)
                        LabeledContent("Python", value: doc.provenance.pythonVersion)
                        LabeledContent("Source SHA-256") { Text(verbatim: String(doc.sourceSha256.prefix(16)) + "…").font(.caption.monospaced()).help(doc.sourceSha256) }
                        LabeledContent("Executions", value: doc.executionHistory.count.formatted()).monospacedDigit()
                        Button("X-Ray Stage .py for Molecule") {
                            Task { await store.stageNotebookToMoleculeAirlock(doc: doc) }
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        .disabled(store.isBusy)
                        .help("Scan durable .py for secrets/PII and freeze SHA-256 in the local Molecule IP X-Ray Airlock.")
                    }
                case .agent:
                    Section("Least-Privilege Agent Policy") {
                        TMFlowLayout(spacing: 6) {
                            ForEach(["inspect", "suggest", "drive"], id: \.self) { p in
                                Button(p.capitalized) { Task { await store.applyAgentPreset(docID: doc.documentId, preset: p) } }.controlSize(.small)
                            }
                        }
                        LabeledContent("Read Source", value: doc.permission.readSource ? "Yes" : "No")
                        LabeledContent("Propose / Commit", value: "\(doc.permission.proposeEdits ? "Yes" : "No") / \(doc.permission.commitEdits ? "Yes" : "No")")
                        LabeledContent("Run Cells", value: doc.permission.runCells ? "Authorized" : "Denied")
                        LabeledContent("Install Packages", value: doc.permission.installPackages ? "Yes" : "No")
                        Button("Preview Agent Cell Diff") { Task { await store.proposeSampleAgentEdit(doc: doc) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .help("Queue a sample Claude Code cell proposal to test inline diff review.")
                    }
                case .export:
                    Section("Export with Provenance") {
                        TMFlowLayout(spacing: 6) {
                            ForEach(["html", "pdf", "ipynb", "script", "markdown", "wasmHtml", "sessionSnapshot"], id: \.self) { fmt in
                                Button(fmt) { Task { await store.exportNotebook(docID: doc.documentId, format: fmt) } }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                            }
                        }
                        if let exp = store.lastExport {
                            Text(verbatim: "Last: \(exp.format) (\(ScienceUI.fileSize(UInt64(max(0, exp.byteLen))))) · sha256 \(exp.sha256.prefix(12))…")
                                .font(.caption2.monospaced().monospacedDigit()).foregroundStyle(.secondary)
                        }
                    }
                }
            }.formStyle(.grouped).scrollContentBackground(.hidden)
        }
    }

    private func trustShortLabel(_ raw: String) -> String {
        switch raw {
        case "wasm": "WASM"
        case "sealed": "Sealed VM"
        case "localTrusted": "Local Trusted"
        default: "Source Only"
        }
    }
}
