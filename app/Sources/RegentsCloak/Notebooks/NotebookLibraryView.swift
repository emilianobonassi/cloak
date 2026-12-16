import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct NotebookLibraryView: View {
    @Bindable var settings: AppSettings
    @Bindable var selection: LocalWorkspaceView.Selection
    let isVisible: Bool
    let store: NotebookStore
    @State private var showAllWarnings = false
    @State private var copiedInstallCommand = false
    @State private var copiedLocalAddress = false
    @State private var confirmImportRunDoc: NotebookDocumentDTO?
    @State private var confirmExternalURL: URL?
    @State private var hubTokenDraft = ""
    @State private var showSourceCode = false

    init(settings: AppSettings, selection: LocalWorkspaceView.Selection, isVisible: Bool = true) {
        self.settings = settings
        self.selection = selection
        self.isVisible = isVisible
        self.store = selection.notebookStore(settings: settings)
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
        .textSelection(.enabled)
        .task(id: "\(selection.selectedNotebookID ?? ""):\(selection.autoLaunchNonce)") {
            await store.loadSnapshot(selecting: selection.selectedNotebookID)
            if let autoID = selection.autoLaunchNotebookID,
               autoID == selection.selectedNotebookID,
               let doc = store.snapshot?.notebooks.first(where: { $0.documentId == autoID }),
               doc.provenance.origin != "import",
               doc.proposedEdits.allSatisfy(\.committed),
               (store.activeEditorURL == nil || store.activeLaunchSpec?.documentId != doc.documentId),
               store.hasLocalMarimoBinary {
                selection.autoLaunchNotebookID = nil
                await store.runNotebook(doc)
            } else if selection.autoLaunchNotebookID == selection.selectedNotebookID {
                selection.autoLaunchNotebookID = nil
            }
        }
        .onChange(of: store.selectedNotebookID) { _, newID in
            if selection.selectedNotebookID != newID {
                selection.selectedNotebookID = newID
            }
            showAllWarnings = false
            copiedInstallCommand = false
            copiedLocalAddress = false
            showSourceCode = false
        }
        .onChange(of: settings.offlineSessionEnforced) { _, _ in store.handlePolicyChange() }
        .onChange(of: settings.securityProfile) { _, _ in store.handlePolicyChange() }
        .onReceive(NotificationCenter.default.publisher(for: .cloakScienceDomainUpdated)) { _ in
            guard isVisible else { return }
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.notebookBreakSnapshot != nil { return }
            #endif
            Task { await store.loadSnapshot(selecting: store.selectedNotebookID) }
        }
        .alert(
            "Run imported notebook?",
            isPresented: Binding(
                get: { confirmImportRunDoc != nil },
                set: { if !$0 { confirmImportRunDoc = nil } }
            ),
            presenting: confirmImportRunDoc
        ) { doc in
            Button("Cancel", role: .cancel) { confirmImportRunDoc = nil }
            Button("Run Locally") {
                confirmImportRunDoc = nil
                Task { await store.runNotebook(doc) }
            }
        } message: { doc in
            Text("“\(ScienceUI.nonEmpty(doc.title, "Untitled Notebook"))” was imported from outside Cloak and will run through local marimo on your Mac (network proxy off by default). Review the code first if you do not trust its source.")
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
    }

    private var sidebarPane: some View {
        @Bindable var store = store
        return VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Notebooks").font(.headline).accessibilityAddTraits(.isHeader)
                HStack(spacing: 6) {
                    TextField("New notebook title…", text: $store.newNotebookTitle)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await store.createNotebook() } }
                    Button("New") { Task { await store.createNotebook() } }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                        .disabled(store.isBusy)
                        .accessibilityIdentifier("cloak.notebooks.createButton")
                }
                HStack(spacing: 6) {
                    Menu("Templates") {
                        ForEach(ScienceUI.scienceTemplates, id: \.id) { tpl in
                            Button(tpl.title) { Task { await store.createFromTemplate(tpl.id) } }
                        }
                    }
                    .controlSize(.small)
                    .disabled(store.isBusy)
                    Button { Task { await store.importNotebookFromPanel() } } label: {
                        Label("Import…", systemImage: "square.and.arrow.down")
                    }.buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                }
            }.padding(12)
            Divider()
            List(activeSnapshot?.notebooks ?? [], selection: $store.selectedNotebookID) { doc in
                let displayTitle = ScienceUI.singleLine(doc.title, "Untitled Notebook")
                let isRunning = store.isRunning(docID: doc.documentId)
                let isStarting = store.isStarting(docID: doc.documentId)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(verbatim: displayTitle).font(.callout.weight(.medium))
                            .lineLimit(1).truncationMode(.middle).help(displayTitle)
                            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        if isRunning {
                            Circle().fill(Color.green).frame(width: 6, height: 6)
                                .accessibilityLabel("Running")
                        } else if isStarting {
                            Circle().fill(Color.orange).frame(width: 6, height: 6)
                                .accessibilityLabel("Starting")
                        }
                    }
                    let meta = doc.provenance.origin == "import"
                        ? "Imported · \(ScienceUI.plural(doc.cells.count, "cell", "cells"))"
                        : ScienceUI.plural(doc.cells.count, "cell", "cells")
                    Text(verbatim: meta)
                        .font(.caption2).monospacedDigit().foregroundStyle(.secondary).lineLimit(1)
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
                if doc.provenance.origin == "import" && doc.trustState == "sourceOnly" {
                    InlineNoticeBanner(
                        "Imported from outside Cloak. Review the cells below before clicking Run.",
                        tone: .attention,
                        symbol: "doc.text.magnifyingglass"
                    )
                    .padding(.horizontal, 12).padding(.top, 8)
                    .accessibilityIdentifier("cloak.notebooks.importReviewNotice")
                }
                if doc.dirtyTransientOutputsLost {
                    InlineNoticeBanner(
                        "Recovered your saved notebook file after an unexpected stop. Click Run to refresh outputs.",
                        tone: .attention
                    ).padding(.horizontal, 12).padding(.top, 6)
                }
                if !doc.conversionWarnings.isEmpty { warningsBox(doc.conversionWarnings) }
                if let setupSpec = store.runtimeSetupSpec, setupSpec.documentId == doc.documentId {
                    localRuntimeActionCard(spec: setupSpec, docID: doc.documentId)
                        .padding(.horizontal, 12).padding(.top, 8)
                } else if case .installed(let ver) = store.runtimeInstallState {
                    InlineNoticeBanner(
                        "Notebook Runtime installed (marimo \(ver)).",
                        tone: .ready,
                        onDismiss: { store.runtimeInstallState = .idle }
                    ).padding(.horizontal, 12).padding(.top, 8)
                }
                if let staged = store.lastAirlockStage {
                    notebookAirlockResultBar(staged)
                        .padding(.horizontal, 12).padding(.top, 8)
                }
                let pendingDiffs = doc.proposedEdits.filter { !$0.committed }
                if let url = store.activeEditorURL, let spec = store.activeLaunchSpec, spec.documentId == doc.documentId {
                    runningLocalBar(spec: spec)
                    Divider()
                    if !pendingDiffs.isEmpty {
                        ScrollView {
                            LazyVStack(alignment: .leading, spacing: 8) {
                                if pendingDiffs.count > 1 {
                                    batchDiffBar(doc: doc, count: pendingDiffs.count)
                                }
                                ForEach(pendingDiffs) { prop in
                                    let oldCode = doc.cells.first(where: { $0.cellId == prop.cellId })?.code ?? ""
                                    diffCard(doc, prop, existingCode: oldCode)
                                }
                            }.padding(10)
                        }.frame(maxHeight: 240)
                        Divider()
                    }
                    MarimoWebView(url: url, allowedPort: spec.port) { target in
                        confirmExternalURL = target
                    } onLoadFailure: { reason in
                        store.handleWebViewRecovery(docID: doc.documentId, reason: reason)
                    }.frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    sourcePreviewPane(doc)
                }
            }
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Private Notebooks").font(.title3.weight(.semibold))
                        Text("Interactive local marimo notebooks with internet off by default. Start from a Science template or create a blank notebook.")
                            .font(.callout).foregroundStyle(.secondary)
                    }
                    AppleSettingsGroup {
                        ForEach(Array(ScienceUI.scienceTemplates.enumerated()), id: \.element.id) { idx, tpl in
                            if idx > 0 { Divider().padding(.leading, 14) }
                            AppleSettingsRow(tpl.title, subtitle: tpl.subtitle) {
                                if idx == 0 {
                                    Button("Open") { Task { await store.createFromTemplate(tpl.id) } }
                                        .buttonStyle(.cloakProminent).controlSize(.small).disabled(store.isBusy)
                                } else {
                                    Button("Open") { Task { await store.createFromTemplate(tpl.id) } }
                                        .buttonStyle(.cloakPush).controlSize(.small).disabled(store.isBusy)
                                }
                            }
                        }
                    }
                    HStack(spacing: 10) {
                        Button("Blank Notebook") { Task { await store.createNotebook() } }.buttonStyle(.cloakPush).disabled(store.isBusy)
                        Button("Import .ipynb / .py…") { Task { await store.importNotebookFromPanel() } }.buttonStyle(.cloakPush).disabled(store.isBusy)
                    }
                }
                .padding(24)
                .frame(maxWidth: 640, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
    }

    private func runningLocalBar(spec: MarimoLaunchSpecDTO) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
            HStack(spacing: 8) {
                Circle().fill(Color.green).frame(width: 7, height: 7).accessibilityHidden(true)
                Button {
                    store.openLoopbackInBrowser(spec: spec)
                } label: {
                    HStack(spacing: 4) {
                        Text(verbatim: "View notebook running locally at 127.0.0.1:\(spec.port)")
                            .lineLimit(1).truncationMode(.middle)
                        Image(systemName: "arrow.up.forward.square").font(.caption2)
                    }
                    .font(.caption.weight(.medium))
                }
                .buttonStyle(.link)
                .help("Open this notebook in your default browser on 127.0.0.1:\(spec.port)")
            }
            .frame(minWidth: 0, alignment: .leading)
        } trailing: {
            Button {
                guard let authedURL = NotebookLaunchDefaults.validatedLoopbackURL(
                    loopbackURL: spec.loopbackUrl,
                    port: spec.port,
                    isRunning: true
                ) else { return }
                Clipboard.copy(authedURL.absoluteString)
                copiedLocalAddress = true
            } label: {
                Label(copiedLocalAddress ? "Copied" : "Copy Address", systemImage: copiedLocalAddress ? "checkmark" : "doc.on.doc")
            }
            .buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
            .help("Copy the local notebook URL (includes this session's one-time access token).")
        }
        .padding(.horizontal, 14).padding(.vertical, 6)
        .background(Color.primary.opacity(0.03))
    }

    private func localRuntimeActionCard(spec: MarimoLaunchSpecDTO, docID: String) -> some View {
        let blockedReason = store.runtimeInstallBlockedReason
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                Label("Notebook Runtime needed to run locally", systemImage: "shippingbox")
                    .font(.callout.weight(.semibold))
                Spacer(minLength: 8)
                Button {
                    store.runtimeSetupSpec = nil
                } label: {
                    Label("Dismiss", systemImage: "xmark").labelStyle(.iconOnly).foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
            }

            switch store.runtimeInstallState {
            case .installing(let phase):
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(verbatim: phase).font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    Button("Cancel") { store.cancelRuntimeInstall() }
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            case .failed(let message):
                CaptionNote(message, color: .red)
                runtimeInstallButtons(title: "Retry Install", docID: docID, blockedReason: blockedReason)
            case .idle, .installed:
                CaptionNote(
                    "Install Cloak's Notebook Runtime once to open this notebook automatically on "
                        + "127.0.0.1:\(spec.port), or copy the command to install marimo yourself."
                )
                if let blockedReason { CaptionNote(blockedReason, color: .orange) }
                runtimeInstallButtons(title: "Install Runtime Pack", docID: docID, blockedReason: blockedReason)
                    .accessibilityIdentifier("cloak.notebooks.installRuntimeButton")
            }

            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text(verbatim: store.marimoInstallCommand)
                    .font(.caption2.monospaced()).foregroundStyle(.secondary)
                    .lineLimit(1).truncationMode(.middle)
                    .environment(\.layoutDirection, .leftToRight)
                    .help(store.marimoInstallCommand)
            } trailing: {
                Button(store.marimoSourceURL.absoluteString) {
                    confirmExternalURL = store.marimoSourceURL
                }
                .buttonStyle(.link).font(.caption2.monospaced())
                .lineLimit(1).truncationMode(.middle)
                .environment(\.layoutDirection, .leftToRight)
                .help("Inspect marimo package source on PyPI")
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Color.accentColor.opacity(0.22), lineWidth: 0.75))
        .accessibilityIdentifier("cloak.notebooks.runtimeSetupCard")
    }

    private func runtimeInstallButtons(title: String, docID: String, blockedReason: String?) -> some View {
        TMFlowLayout(spacing: 8) {
            Button(title) { Task { await store.installNotebookRuntime(autoLaunchDocID: docID) } }
                .buttonStyle(.cloakProminent).controlSize(.small).disabled(blockedReason != nil)
            copyMarimoButton
            if blockedReason != nil {
                Button("Open Settings") { AppDelegate.current?.showSettings(on: .general) }
                    .buttonStyle(.cloakPush).controlSize(.small)
            }
        }
    }

    private var copyMarimoButton: some View {
        Button {
            Clipboard.copy(store.marimoInstallCommand)
            copiedInstallCommand = true
        } label: {
            Label(
                copiedInstallCommand ? "Copied Install Command" : "Copy Install Command",
                systemImage: copiedInstallCommand ? "checkmark" : "doc.on.doc"
            )
        }
        .buttonStyle(.cloakPush).controlSize(.small)
        .help(store.marimoInstallCommand)
        .accessibilityIdentifier("cloak.notebooks.copyInstallCommandButton")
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

    private func triggerRun(_ doc: NotebookDocumentDTO) {
        if doc.provenance.origin == "import" && doc.trustState == "sourceOnly" {
            confirmImportRunDoc = doc
        } else {
            Task { await store.runNotebook(doc) }
        }
    }

    private func documentToolbar(_ doc: NotebookDocumentDTO) -> some View {
        let displayTitle = ScienceUI.singleLine(doc.title, "Untitled Notebook")
        let isRunning = store.isRunning(docID: doc.documentId)
        let isStarting = store.isStarting(docID: doc.documentId)
        let pendingCount = doc.proposedEdits.filter { !$0.committed }.count
        return AdaptiveSplitRow(spacing: 10, verticalSpacing: 6) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: displayTitle).font(.headline).lineLimit(1).truncationMode(.middle).help(displayTitle)
                TMFlowLayout(spacing: 6) {
                    Label(
                        doc.networkPolicy == .off ? "Private · Offline" : doc.networkPolicy.label,
                        systemImage: doc.networkPolicy == .off ? "lock.shield" : "network"
                    )
                    .font(.caption).foregroundStyle(.secondary)
                    if pendingCount > 0 {
                        Text(verbatim: "· \(ScienceUI.compactPlural(pendingCount, "suggested edit", "suggested edits"))")
                            .font(.caption.weight(.medium)).monospacedDigit().foregroundStyle(Color.accentColor)
                            .help(ScienceUI.plural(pendingCount, "suggested edit", "suggested edits"))
                    }
                }
            }.frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        } trailing: {
            HStack(spacing: 6) {
                if isRunning || isStarting {
                    if isStarting {
                        ProgressView().controlSize(.small)
                        Text("Starting…").font(.caption).foregroundStyle(.secondary)
                    }
                    Button("Stop") { Task { await store.interruptActiveRun(docID: doc.documentId) } }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                } else {
                    Button("Run") { triggerRun(doc) }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(store.isBusy || store.runtimeInstallState.isInstalling)
                        .help("Run on this Mac with network proxy off by default. Adjust runtime policy in Inspector → Runtime.")
                        .accessibilityIdentifier("cloak.notebooks.runButton")
                }
                Button {
                    Task { await store.stageNotebookToMoleculeAirlock(doc: doc) }
                } label: {
                    Label("Airlock", systemImage: "shield.lefthalf.filled")
                }
                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                .disabled(store.isBusy || (doc.sourcePath ?? "").isEmpty)
                .help("Scan this notebook with Molecule IP X-Ray before sharing.")
                Button { store.showInspector.toggle() } label: { Image(systemName: "sidebar.right") }
                    .buttonStyle(.cloakPush).controlSize(.small)
                    .accessibilityLabel(store.showInspector ? "Hide Inspector" : "Show Inspector")
            }.fixedSize()
        }.padding(.horizontal, 14).padding(.vertical, 8).background(.bar.opacity(0.65))
    }

    private func batchDiffBar(doc: NotebookDocumentDTO, count: Int) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
            Text(verbatim: "\(ScienceUI.plural(count, "suggested edit", "suggested edits")) awaiting review")
                .font(.caption.weight(.semibold))
                .monospacedDigit()
        } trailing: {
            HStack(spacing: 6) {
                Button("Dismiss All") {
                    Task { await store.dismissAllProposals(docID: doc.documentId) }
                }
                .buttonStyle(.cloakPush).controlSize(.mini).fixedSize().disabled(store.isBusy)
                Button("Approve All") {
                    Task { await store.commitAllProposals(docID: doc.documentId) }
                }
                .buttonStyle(.cloakProminent).controlSize(.mini).fixedSize().disabled(store.isBusy)
            }
        }
    }

    private func notebookAirlockResultBar(_ staged: StagedSciencePayloadDTO) -> some View {
        let passed = staged.readyForReview
        let scan = staged.disclosure?.leakScan
        let summary = passed
            ? "IP X-Ray Clear: \(staged.fileName) ready for Molecule Lab."
            : "IP X-Ray Held Back: \(scan?.secretCount ?? 0) secret(s), \(scan?.piiCount ?? 0) PII, "
                + "\(scan?.privateTermHits.count ?? 0) private term(s)."
        return AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: passed ? "checkmark.shield.fill" : "exclamationmark.shield.fill")
                    .font(.caption).foregroundStyle(passed ? Color.green : Color.red)
                Text(verbatim: summary).font(.caption.weight(.medium)).lineLimit(2)
            }
        } trailing: {
            HStack(spacing: 8) {
                AppleBlueLink(title: "Open Molecule Labs") {
                    AppDelegate.current?.showMain(sphere: .localWork)
                    AppDelegate.current?.mainSelection.localWorkTab = .bio
                }
                .font(.caption)
                Button("Dismiss") { store.lastAirlockStage = nil }
                    .buttonStyle(.cloakPush).controlSize(.mini)
            }
        }
        .padding(.horizontal, 10).padding(.vertical, 7)
        .background((passed ? Color.green : Color.red).opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder((passed ? Color.green : Color.red).opacity(0.28), lineWidth: 0.75))
    }

    private func diffCard(_ doc: NotebookDocumentDTO, _ prop: ProposedCellEditDTO, existingCode: String) -> some View {
        NotebookCellDiffCard(
            proposal: prop, existingCode: existingCode,
            networkLabel: doc.networkPolicy.label, fileGrantsCount: doc.fileGrants.count,
            isBusy: store.isBusy,
            onCommit: { Task { await store.commitProposal(docID: doc.documentId, proposalID: prop.proposalId) } },
            onDismiss: { Task { await store.dismissProposal(docID: doc.documentId, proposalID: prop.proposalId) } }
        )
    }

    private func sourcePreviewPane(_ doc: NotebookDocumentDTO) -> some View {
        let pending = doc.proposedEdits.filter { !$0.committed }
        let knownCellIDs = Set(doc.cells.map(\.cellId))
        let newCellProposals = pending.filter { !knownCellIDs.contains($0.cellId) }
        let isImported = doc.provenance.origin == "import"
        let revealSource = isImported || showSourceCode || !pending.isEmpty
        return ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                if !isImported {
                    let cleanDocTitle = ScienceUI.singleLine(doc.title, "Untitled Notebook")
                    AppleSettingsGroup {
                        VStack(alignment: .leading, spacing: 10) {
                            AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8) {
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(verbatim: cleanDocTitle)
                                        .font(.headline).lineLimit(2).truncationMode(.middle).help(cleanDocTitle)
                                    Text(verbatim: "\(ScienceUI.plural(doc.cells.count, "cell", "cells")) · Runs privately on this Mac with internet off by default")
                                        .font(.callout).foregroundStyle(.secondary).monospacedDigit()
                                }
                                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                            } trailing: {
                                Button(store.isStarting(docID: doc.documentId) ? "Starting…" : "Run Notebook") {
                                    triggerRun(doc)
                                }
                                .buttonStyle(.cloakProminent).controlSize(.regular).fixedSize()
                                .disabled(store.isBusy || store.runtimeInstallState.isInstalling || store.isStarting(docID: doc.documentId))
                            }
                            Divider()
                            HStack(spacing: 12) {
                                AppleBlueLink(title: showSourceCode ? "Hide Source Code" : "View Source Code") {
                                    showSourceCode.toggle()
                                }
                                .font(.callout)
                                Spacer()
                                AppleBlueLink(title: store.showInspector ? "Hide Inspector" : "Show Inspector") {
                                    store.showInspector.toggle()
                                }
                                .font(.callout)
                            }
                        }
                        .padding(14)
                    }
                }
                if pending.count > 1 {
                    batchDiffBar(doc: doc, count: pending.count)
                }
                ForEach(newCellProposals) { prop in
                    diffCard(doc, prop, existingCode: "")
                }
                if revealSource {
                    if doc.cells.isEmpty {
                        ScienceUI.wrappedNote("This notebook has no cells yet.")
                    } else {
                        ForEach(doc.cells) { cell in
                            VStack(alignment: .leading, spacing: 6) {
                                ForEach(pending.filter { $0.cellId == cell.cellId }) { prop in
                                    diffCard(doc, prop, existingCode: cell.code)
                                }
                                HStack {
                                    let cellHeading = ScienceUI.singleLine(cell.name, cell.cellId)
                                    Text(verbatim: cellHeading)
                                        .font(.caption.monospaced().weight(.semibold)).lineLimit(1).truncationMode(.middle)
                                        .help(cellHeading)
                                    Text(verbatim: cell.cellType.uppercased())
                                        .font(.caption2).foregroundStyle(.secondary)
                                    Spacer()
                                }
                                ScrollView(.horizontal) {
                                    Text(verbatim: cell.code).font(.system(.caption, design: .monospaced))
                                        .frame(maxWidth: .infinity, alignment: .leading).padding(8)
                                }
                                .environment(\.layoutDirection, .leftToRight)
                                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                            }
                        }
                    }
                }
            }
            .padding(18)
            .frame(maxWidth: isImported || showSourceCode ? .infinity : 680, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }

    private func inspectorPane(_ doc: NotebookDocumentDTO) -> some View {
        @Bindable var store = store
        let selectedMode = Binding<NotebookRunModeSelection>(
            get: {
                if doc.trustState == "sourceOnly" { return .sourceOnly }
                return .runtime(NotebookRuntimeOption(rawValue: doc.runtimeKind) ?? .wasm)
            },
            set: { next in
                let (trust, runtime): (NotebookTrustOption, NotebookRuntimeOption) = switch next {
                case .sourceOnly: (.sourceOnly, .localPython)
                case .runtime(.wasm): (.wasm, .wasm)
                case .runtime(.sealedVm): (.sealed, .sealedVm)
                case .runtime(.localPython): (.localTrusted, .localPython)
                }
                Task {
                    await store.updateTrustAndRuntime(
                        docID: doc.documentId,
                        trust: trust,
                        runtime: runtime,
                        network: doc.networkPolicy
                    )
                }
            }
        )
        return VStack(spacing: 0) {
            Picker("Inspector Section", selection: $store.inspectorTab) {
                ForEach(NotebookInspectorTab.allCases) { tab in
                    Image(systemName: inspectorSymbol(tab))
                        .help(tab.rawValue)
                        .accessibilityLabel(tab.rawValue)
                        .tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(.horizontal, 10).padding(.vertical, 8)
            Divider()
            Form {
                switch store.inspectorTab {
                case .runtime:
                    Section("Run Mode & Privacy") {
                        Picker("Run Mode", selection: selectedMode) {
                            Text("Source Only (Not Yet Run)")
                                .help("Code is viewed as source only until you click Run or select a runtime.")
                                .tag(NotebookRunModeSelection.sourceOnly)
                            Text("WebAssembly (Default)")
                                .help("Marks notebook for WebAssembly-compatible packages. Export WebAssembly HTML for browser preview.")
                                .tag(NotebookRunModeSelection.runtime(.wasm))
                            Text("Sealed Sandbox")
                                .help("Marks notebook for isolated sandbox execution with internet off.")
                                .tag(NotebookRunModeSelection.runtime(.sealedVm))
                            Text("This Mac (Local Python)")
                                .help("Runs directly on Apple Silicon (needed for Metal GPU models like BioEmu2-MLX) with internet off by default.")
                                .tag(NotebookRunModeSelection.runtime(.localPython))
                        }
                        .help("Choose the runtime policy for this notebook.")
                        Text(verbatim: runtimeModeSummary(selectedMode.wrappedValue, doc: doc))
                            .font(.caption2).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        LabeledContent("Network", value: doc.networkPolicy.label)
                        LabeledContent("Cloak Mode") {
                            HStack(spacing: 6) {
                                Text(verbatim: store.globalNetworkSummary).font(.caption).foregroundStyle(.secondary)
                                if settings.offlineSessionEnforced || settings.effectiveSecurityProfile != .privateCloud {
                                    AppleBlueLink(title: "Settings…") { AppDelegate.current?.showSettings(on: .general) }
                                        .font(.caption)
                                }
                            }
                        }
                        LabeledContent("Wallet Access", value: "Blocked")
                        Text(verbatim: activeSnapshot?.sandboxHonestyNotice ?? "").font(.caption2).foregroundStyle(.orange)
                        Button("Check WebAssembly Compatibility") { Task { await store.checkWasm(docID: doc.documentId) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .disabled(store.isBusy)
                        if let rep = store.wasmReport {
                            let shownBad = rep.incompatiblePackages.prefix(6).joined(separator: ", ")
                            let extraCount = rep.incompatiblePackages.count - 6
                            let extraBad = extraCount > 0 ? " +\(extraCount.formatted()) more" : ""
                            let fullBad = rep.incompatiblePackages.joined(separator: ", ")
                            LabeledContent("WebAssembly") {
                                Text(verbatim: rep.compatible ? "Compatible" : "Needs Local Python (\(shownBad)\(extraBad))")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(rep.compatible ? Color.green : Color.orange)
                                    .lineLimit(2).truncationMode(.tail)
                                    .help(rep.compatible ? "Compatible" : fullBad)
                            }
                            Text(verbatim: rep.equivalenceNotice).font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                    Section("Packages") {
                        if doc.dependencies.isEmpty {
                            Text("No extra packages configured.").font(.caption2).foregroundStyle(.secondary)
                        } else {
                            ForEach(Array(doc.dependencies.prefix(25)), id: \.self) { dep in
                                Text(verbatim: dep).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                                    .environment(\.layoutDirection, .leftToRight).help(dep)
                            }
                            if doc.dependencies.count > 25 {
                                Text(verbatim: "+ \((doc.dependencies.count - 25).formatted()) more")
                                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                            }
                        }
                        HStack {
                            TextField("e.g. polars>=1.0", text: $store.newDependencySpec).textFieldStyle(.roundedBorder)
                            Button("Add") { Task { await store.addDependency(docID: doc.documentId) } }
                                .controlSize(.small)
                                .disabled(store.newDependencySpec.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
                        }
                    }
                case .access:
                    Section("Agent File Grants") {
                        if doc.fileGrants.isEmpty {
                            ScienceUI.wrappedNote("No extra files granted to agents yet. Explicit read-only grants control which files agents can reference; local marimo runs in this workspace directory.")
                        } else {
                            ForEach(doc.fileGrants.prefix(25)) { g in
                                VStack(alignment: .leading) {
                                    Text(verbatim: ScienceUI.singleLine(g.label, g.grantId))
                                        .font(.caption.weight(.medium))
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Text(verbatim: "\(g.readOnly ? "Read-only" : "Read-write") · \(g.path)").font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(g.path)
                                }
                            }
                            if doc.fileGrants.count > 25 {
                                Text(verbatim: "+ \((doc.fileGrants.count - 25).formatted()) more")
                                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                            }
                        }
                        Button("Share Read-Only File…") { Task { await store.attachReadOnlyFile(docID: doc.documentId) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .disabled(store.isBusy)
                    }
                case .provenance:
                    Section("Notebook Details") {
                        LabeledContent("Source", value: originLabel(doc.provenance.origin))
                        LabeledContent("marimo", value: doc.provenance.marimoVersion)
                        LabeledContent("Python", value: doc.provenance.pythonVersion)
                        LabeledContent("Fingerprint") { Text(verbatim: String(doc.sourceSha256.prefix(16)) + "…").font(.caption.monospaced()).help(doc.sourceSha256) }
                        LabeledContent("Runs", value: doc.executionHistory.count.formatted()).monospacedDigit()
                        Button("Check for Molecule Lab") {
                            Task { await store.stageNotebookToMoleculeAirlock(doc: doc) }
                        }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        .disabled(store.isBusy)
                        .help("Check this notebook for secrets or private terms before sharing to Molecule Labs.")
                    }
                case .agent:
                    Section("Agent Access") {
                        let currentPreset = doc.permission.activePreset
                        let needsReapproval = doc.permission.runCellsNeedsReapproval
                        TMFlowLayout(spacing: 6) {
                            ForEach(["inspect", "suggest", "drive"], id: \.self) { p in
                                if p == currentPreset {
                                    Button(p.capitalized) { Task { await store.applyAgentPreset(docID: doc.documentId, preset: p) } }
                                        .buttonStyle(.cloakProminent).controlSize(.small)
                                        .disabled(store.isBusy)
                                } else {
                                    Button(p.capitalized) { Task { await store.applyAgentPreset(docID: doc.documentId, preset: p) } }
                                        .buttonStyle(.cloakPush).controlSize(.small)
                                        .disabled(store.isBusy)
                                }
                            }
                        }
                        LabeledContent("Read Source", value: doc.permission.readSource ? "Yes" : "No")
                        LabeledContent("Suggest / Apply Edits", value: "\(doc.permission.proposeEdits ? "Yes" : "No") / \(doc.permission.commitEdits ? "Yes" : "No")")
                        LabeledContent("Run Cells") {
                            if needsReapproval {
                                Text("Needs re-approval").font(.caption.weight(.medium)).foregroundStyle(.orange)
                            } else {
                                Text(doc.permission.runCells ? "Allowed" : "Blocked")
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        if needsReapproval {
                            ScienceUI.wrappedNote(
                                "Packages, file grants, or runtime changed since Drive was approved. "
                                    + "Re-approve Drive so agents can run cells.",
                                color: .orange
                            )
                            Button("Re-approve Drive") {
                                Task { await store.applyAgentPreset(docID: doc.documentId, preset: "drive") }
                            }
                            .buttonStyle(.cloakProminent).controlSize(.small)
                            .disabled(store.isBusy)
                        }
                        if doc.trustState == "sourceOnly" && doc.permission.runCells {
                            ScienceUI.wrappedNote(
                                "Notebook is Source Only. Click Run or choose a Run Mode in Inspector → Runtime "
                                    + "before agents can run cells.",
                                color: .orange
                            )
                            AppleBlueLink(title: "Open Runtime Tab") { store.inspectorTab = .runtime }
                                .font(.caption)
                        }
                        LabeledContent("Install Packages", value: doc.permission.installPackages ? "Yes" : "No")
                        LabeledContent("Publish to Hub", value: (doc.permission.publish ?? false) ? "Allowed" : "Blocked")
                        Button("Demo Agent Diff") { Task { await store.proposeSampleAgentEdit(doc: doc) } }
                            .buttonStyle(.cloakPush).controlSize(.small)
                            .disabled(store.isBusy)
                            .help("Queue a sample agent cell diff to preview inline review.")
                    }
                case .export:
                    Section("Export") {
                        TMFlowLayout(spacing: 6) {
                            ForEach([
                                ("html", "HTML"),
                                ("pdf", "PDF"),
                                ("ipynb", "Jupyter"),
                                ("script", "Python"),
                                ("markdown", "Markdown"),
                                ("wasmHtml", "WebAssembly"),
                                ("sessionSnapshot", "Snapshot"),
                            ], id: \.0) { fmt, label in
                                Button(label) { Task { await store.exportNotebook(docID: doc.documentId, format: fmt) } }
                                    .buttonStyle(.cloakPush).controlSize(.small)
                                    .disabled(store.isBusy)
                            }
                        }
                        if let exp = store.lastExport {
                            Text(verbatim: "Last export: \(exp.format) · \(ScienceUI.fileSize(UInt64(max(0, exp.byteLen))))")
                                .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                                .help("SHA-256: \(exp.sha256)")
                        }
                    }
                case .hub:
                    hubInspectorSections(doc)
                }
            }.formStyle(.grouped).scrollContentBackground(.hidden)
        }
    }

    @ViewBuilder
    private func hubInspectorSections(_ doc: NotebookDocumentDTO) -> some View {
        @Bindable var store = store
        let hubCfg = activeSnapshot?.hubConfig
        Section("Self-Hosted marimoHub") {
            ScienceUI.wrappedNote("Connect only to a marimoHub server controlled by you or your organization. Cloak never silently redirects local notebooks to hosted SaaS.")
            TextField("https://hub.your-org.example", text: $store.hubURLDraft)
                .textFieldStyle(.roundedBorder)
                .environment(\.layoutDirection, .leftToRight)
            TextField("Project name", text: $store.hubProjectDraft)
                .textFieldStyle(.roundedBorder)
            SecureField("Optional external token (TTL ≤ 1 hr)", text: $hubTokenDraft)
                .textFieldStyle(.roundedBorder)
                .environment(\.layoutDirection, .leftToRight)
            TMFlowLayout(spacing: 6) {
                Button("Save Hub") {
                    let raw = hubTokenDraft
                    Task {
                        if await store.saveHubConfiguration(token: raw) {
                            hubTokenDraft = ""
                        }
                    }
                }
                .buttonStyle(.cloakProminent).controlSize(.small)
                .disabled(store.hubURLDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
                if store.hubKeychainTokenSaved || hubCfg?.tokenHint != nil {
                    Button("Clear Token") { Task { await store.clearHubToken() } }
                        .buttonStyle(.cloakPush).controlSize(.small)
                        .disabled(store.isBusy)
                }
                if let urlStr = hubCfg?.hubUrl, !urlStr.isEmpty, let url = URL(string: urlStr), url.scheme == "https" {
                    ScienceUI.externalLinkButton("Open Hub", url: url) { confirmExternalURL = $0 }
                }
            }
            if store.hubKeychainTokenSaved {
                LabeledContent("Credential", value: "Stored in macOS Keychain (TTL ≤ 1 hr)")
            } else if let hint = hubCfg?.tokenHint {
                LabeledContent("Credential", value: hint)
            }
            LabeledContent("Hub Refresh Tokens", value: "Never Stored")
            LabeledContent("Local / Remote Rev") {
                let revText = "v\(doc.localDocumentRevision.formatted()) / \(ScienceUI.singleLine(doc.remoteHubRevision ?? "", "Local only"))"
                Text(verbatim: revText).font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    .lineLimit(1).truncationMode(.middle).help(revText)
            }
        }

        Section("Review & Publish") {
            let hubBlock = store.hubPublishBlockedReason(for: doc, hubCfg: hubCfg)
            if let hubBlock {
                ScienceUI.wrappedNote(hubBlock.message, color: hubBlock.needsSettings ? .orange : .secondary)
                if hubBlock.needsSettings {
                    AppleBlueLink(title: "Security Settings…") {
                        AppDelegate.current?.showSettings(on: .general)
                    }
                    .font(.caption)
                }
            }
            Button("Review What Leaves Mac") {
                Task { await store.previewHubPublish(docID: doc.documentId) }
            }
            .buttonStyle(.cloakPush).controlSize(.small)
            .disabled(hubBlock != nil || store.isBusy)

            if let prev = store.hubDisclosurePreview {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        Circle().fill(prev.readyForPublish ? Color.green : Color.red).frame(width: 7, height: 7)
                        Text(prev.readyForPublish ? "Disclosure Clear" : "Disclosure Blocked")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(prev.readyForPublish ? Color.green : Color.red)
                    }
                    if !prev.readyForPublish, let scan = prev.leakScan {
                        let shownTerms = scan.privateTermHits.prefix(8).joined(separator: ", ")
                        let extraTerms = scan.privateTermHits.count > 8 ? " +\((scan.privateTermHits.count - 8).formatted()) more" : ""
                        let reasons = [
                            scan.secretCount > 0 ? "\(scan.secretCount) secret(s)" : nil,
                            !scan.privateTermHits.isEmpty ? "private terms: \(shownTerms)\(extraTerms)" : nil,
                            !scan.corpusOverlapHits.isEmpty ? "\(scan.corpusOverlapHits.count) local corpus overlap(s)" : nil,
                        ].compactMap { $0 }.joined(separator: " · ")
                        if !reasons.isEmpty {
                            Text(verbatim: "Blocked: \(reasons)")
                                .font(.caption2).foregroundStyle(.red)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Text(verbatim: "Destination: \(prev.hubUrl) · \(ScienceUI.singleLine(prev.remoteProject, "default"))")
                        .font(.caption2).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight).help("\(prev.hubUrl) · \(prev.remoteProject)")
                    let shownFiles = prev.includedFiles.prefix(6).joined(separator: ", ")
                    let extraFiles = prev.includedFiles.count > 6 ? " +\((prev.includedFiles.count - 6).formatted()) more" : ""
                    Text(verbatim: "Included: \(shownFiles)\(extraFiles)")
                        .font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                    Text(verbatim: "Auto-excluded: .env, .venv, .seal, .cloakvault, *.key")
                        .font(.caption2).foregroundStyle(.secondary)
                    Text(verbatim: "SHA-256 \(prev.payloadSha256)")
                        .font(.caption2.monospaced()).foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                        .help(prev.payloadSha256)
                    ScienceUI.wrappedNote(prev.disclosureNotice)
                    Button("Queue Publish Proposal") {
                        Task { await store.proposeHubPublish(docID: doc.documentId) }
                    }
                    .buttonStyle(.cloakProminent).controlSize(.small)
                    .disabled(!prev.readyForPublish || store.isBusy)
                }
                .padding(8)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 7))
            }

            let pendingProps = doc.publishProposals.filter { $0.status == "prepared" }
            if !pendingProps.isEmpty {
                ForEach(pendingProps.prefix(5)) { prop in
                    VStack(alignment: .leading, spacing: 4) {
                        let dest = "To \(prevHubText(prop.hubUrl, project: prop.remoteProject))"
                        Text(verbatim: dest)
                            .font(.caption.weight(.semibold)).lineLimit(2).truncationMode(.middle)
                            .environment(\.layoutDirection, .leftToRight).help(dest)
                        Text(verbatim: "By \(ScienceUI.singleLine(prop.proposedBy, "Agent")) · \(prop.payloadSha256.prefix(12))…")
                            .font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                            .environment(\.layoutDirection, .leftToRight)
                        TMFlowLayout(spacing: 6) {
                            Button("Approve") {
                                Task { await store.approvePublishProposal(docID: doc.documentId, proposal: prop) }
                            }
                            .buttonStyle(.cloakProminent).controlSize(.mini)
                            .disabled(store.isBusy)
                            Button("Dismiss") {
                                Task { await store.dismissPublishProposal(docID: doc.documentId, proposalID: prop.proposalId) }
                            }
                            .buttonStyle(.cloakPush).controlSize(.mini)
                            .disabled(store.isBusy)
                        }
                    }
                    .padding(6)
                    .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 6))
                }
                if pendingProps.count > 5 {
                    Text(verbatim: "+ \((pendingProps.count - 5).formatted()) more pending proposals")
                        .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                }
            } else if let latestApproved = doc.publishProposals.first(where: { $0.status == "approved" }) {
                ScienceUI.wrappedNote(latestApproved.transportNote)
            }
        }
    }

    private func inspectorSymbol(_ tab: NotebookInspectorTab) -> String {
        switch tab {
        case .runtime: "cpu"
        case .access: "folder"
        case .provenance: "info.circle"
        case .agent: "sparkles"
        case .export: "square.and.arrow.up"
        case .hub: "server.rack"
        }
    }

    private func prevHubText(_ url: String, project: String) -> String {
        "\(ScienceUI.singleLine(url, "Hub")) (\(ScienceUI.singleLine(project, "default")))"
    }

    private func originLabel(_ origin: String) -> String {
        switch origin {
        case "bio": "Bio & Molecule"
        case "library": "Notebooks"
        case "import": "Imported"
        default: origin.capitalized
        }
    }

    private func runtimeModeSummary(_ mode: NotebookRunModeSelection, doc: NotebookDocumentDTO) -> String {
        switch mode {
        case .sourceOnly:
            let preferred = NotebookStore.preferredRunMode(for: doc).1
            let defName = preferred == .localPython ? "This Mac (Local Python)" : "WebAssembly"
            return "Source only — no Python has run yet. Clicking Run defaults to \(defName) with internet off."
        case .runtime(.wasm):
            return "Keeps packages WebAssembly-compatible for browser export. Live preview runs locally on your Mac with internet off."
        case .runtime(.sealedVm):
            return "Marks this notebook for isolated sandbox execution with internet off."
        case .runtime(.localPython):
            return "Runs directly on Apple Silicon (needed for local Metal GPU models like BioEmu2-MLX) with internet off by default."
        }
    }
}
