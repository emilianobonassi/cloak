import AppKit
import CloakChat
import CloakControl
import CloakFFI
import Foundation
import Observation
import UniformTypeIdentifiers

@MainActor @Observable
final class NotebookStore {
    let settings: AppSettings
    private var activeProcess: Process?
    private var loadGeneration: UInt64 = 0
    private var inFlightCount = 0
    var isBusy: Bool { inFlightCount > 0 }

    var snapshot: NotebookLibrarySnapshotDTO?
    var selectedNotebookID: String? {
        didSet {
            if oldValue != selectedNotebookID {
                wasmReport = nil
                lastExport = nil
                errorText = nil
            }
        }
    }
    var inspectorTab: NotebookInspectorTab = .runtime
    var showInspector = true
    var newNotebookTitle = ""
    var newDependencySpec = ""

    var activeLaunchSpec: MarimoLaunchSpecDTO?
    var activeEditorURL: URL?
    var wasmReport: WasmCompatibilityReportDTO?
    var lastExport: NotebookExportOutcomeDTO?
    var errorText: String?
    var noticeText: String?

    init(settings: AppSettings) { self.settings = settings }
    var dataDir: String { Launch.layout.support.path }

    private func call<R: Decodable & Sendable>(_ op: String, _ params: [String: Any]) async -> R? {
        inFlightCount += 1
        errorText = nil
        defer { inFlightCount = max(0, inFlightCount - 1) }
        do {
            var withDir = params
            withDir["dataDir"] = dataDir
            return try await ScienceFFI.call(op, withDir)
        } catch {
            errorText = error.localizedDescription
            return nil
        }
    }

    func loadSnapshot(selecting preferredID: String? = nil) async {
        loadGeneration &+= 1
        let gen = loadGeneration
        guard let snap: NotebookLibrarySnapshotDTO = await call("notebooks.snapshot", [:]),
              gen == loadGeneration else { return }
        snapshot = snap
        if let preferredID {
            selectedNotebookID = preferredID
        } else if selectedNotebookID == nil || !snap.notebooks.contains(where: { $0.documentId == selectedNotebookID }) {
            selectedNotebookID = snap.notebooks.first?.documentId
        }
    }

    func createNotebook(title: String? = nil) async {
        let chosen = (title ?? newNotebookTitle).trimmingCharacters(in: .whitespacesAndNewlines)
        let args: [String: Any] = ["title": chosen.isEmpty ? "Local Analysis Notebook" : chosen, "origin": "library"]
        if let doc: NotebookDocumentDTO = await call("notebooks.create", args) {
            newNotebookTitle = ""
            noticeText = "Created '\(doc.title)' (SourceOnly — zero implicit execution)."
            await loadSnapshot(selecting: doc.documentId)
        }
    }

    func importIpynbFromPanel() async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [UTType(filenameExtension: "ipynb") ?? .json]
        panel.prompt = "Import Notebook (Source Only)"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard let raw = try? String(contentsOf: url, encoding: .utf8) else {
            errorText = "Could not read selected .ipynb file as UTF-8."
            return
        }
        let args: [String: Any] = ["title": url.deletingPathExtension().lastPathComponent, "ipynbJson": raw]
        if let doc: NotebookDocumentDTO = await call("notebooks.import_ipynb", args) {
            noticeText = "Imported '\(doc.title)' as SourceOnly (\(ScienceUI.plural(doc.conversionWarnings.count, "warning", "warnings")))."
            await loadSnapshot(selecting: doc.documentId)
        }
    }

    func updateTrustAndRuntime(
        docID: String,
        trust: NotebookTrustOption,
        runtime: NotebookRuntimeOption,
        network: NotebookNetworkPolicyDTO = .off
    ) async {
        if trust == .sourceOnly && activeLaunchSpec?.documentId == docID { stopActiveSession() }
        let netVal: Any = switch network {
        case .off: "off"
        case .userApproved: "userApproved"
        case .approvedDomains(let d): ["approvedDomains": d]
        }
        let args: [String: Any] = [
            "documentId": docID, "trustState": trust.rawValue, "runtimeKind": runtime.rawValue,
            "securityProfile": settings.securityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced, "networkPolicy": netVal,
        ]
        if let _: NotebookDocumentDTO = await call("notebooks.set_trust_and_runtime", args) {
            await loadSnapshot(selecting: docID)
        }
    }

    func applyAgentPreset(docID: String, preset: String) async {
        let isSuggest = preset == "suggest", isDrive = preset == "drive"
        let perm: [String: Any] = [
            "readSource": true, "proposeEdits": isSuggest || isDrive, "commitEdits": isDrive,
            "runCells": isDrive, "installPackages": false, "readGrantedFiles": isDrive,
        ]
        if let _: NotebookDocumentDTO = await call("notebooks.set_agent_permission", ["documentId": docID, "permission": perm]) {
            noticeText = "Agent policy set to '\(preset)' (package installs stay separately gated)."
            await loadSnapshot(selecting: docID)
        }
    }

    func addDependency(docID: String) async {
        let pkg = newDependencySpec.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !pkg.isEmpty else { return }
        wasmReport = nil
        if let _: NotebookDocumentDTO = await call("notebooks.add_dependency", ["documentId": docID, "packageSpec": pkg]) {
            newDependencySpec = ""
            noticeText = "Added PEP 723 dependency '\(pkg)' (prior agent run authorization invalidated)."
            await loadSnapshot(selecting: docID)
        }
    }

    func attachReadOnlyFile(docID: String) async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = "Grant Read-Only Access"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let args: [String: Any] = ["documentId": docID, "sourcePath": url.path, "label": url.lastPathComponent, "readOnly": true]
        if let _: NotebookFileGrantDTO = await call("notebooks.attach_file", args) {
            noticeText = "Granted read-only access to '\(url.lastPathComponent)'."
            await loadSnapshot(selecting: docID)
        }
    }

    func launchEmbeddedEditor(docID: String, readOnlyApp: Bool = false) async {
        stopActiveSession()
        let args: [String: Any] = [
            "documentId": docID, "securityProfile": settings.securityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced, "readOnlyApp": readOnlyApp, "port": 27180,
        ]
        guard let spec: MarimoLaunchSpecDTO = await call("notebooks.prepare_launch", args) else { return }
        activeLaunchSpec = spec
        guard let bin = locateMarimoBinary() else {
            noticeText = "Prepared authenticated loopback launch spec (127.0.0.1:\(spec.port)); install pinned Notebook Runtime Pack or `marimo` CLI to start live WKWebView."
            return
        }
        let proc = Process()
        proc.executableURL = bin
        proc.arguments = spec.args
        proc.currentDirectoryURL = URL(fileURLWithPath: spec.workspaceDir)
        proc.environment = spec.env
        proc.terminationHandler = { [weak self] finished in
            let status = finished.terminationStatus
            Task { @MainActor [weak self] in
                guard let self, self.activeProcess === finished else { return }
                self.activeProcess = nil
                self.activeEditorURL = nil
                self.noticeText = "Local marimo process exited (status \(status)); durable .py source preserved."
            }
        }
        do {
            try proc.run()
            activeProcess = proc
            activeEditorURL = URL(string: spec.loopbackUrl)
            noticeText = "Launched loopback marimo on 127.0.0.1:\(spec.port) with ephemeral auth token."
        } catch {
            errorText = error.localizedDescription
        }
    }

    func interruptActiveRun(docID: String) async {
        stopActiveSession()
        if let _: NotebookDocumentDTO = await call("notebooks.interrupt", ["documentId": docID]) {
            noticeText = "Interrupted notebook session cleanly; durable .py source preserved."
            await loadSnapshot(selecting: docID)
        }
    }

    func stopActiveSession() {
        let proc = activeProcess
        activeProcess = nil
        activeEditorURL = nil
        if let proc, proc.isRunning { proc.terminate() }
    }

    func checkWasm(docID: String) async {
        if let report: WasmCompatibilityReportDTO = await call("notebooks.check_wasm", ["documentId": docID]),
           selectedNotebookID == docID {
            wasmReport = report
        }
    }

    func exportNotebook(docID: String, format: String) async {
        if let out: NotebookExportOutcomeDTO = await call("notebooks.export", ["documentId": docID, "format": format]) {
            lastExport = out
            noticeText = "Exported \(format) (\(ScienceUI.fileSize(UInt64(max(0, out.byteLen)))) · sha256 \(out.sha256.prefix(12))…) to \(out.outputPath)."
        }
    }

    private func locateMarimoBinary() -> URL? {
        [
            Launch.layout.support.appendingPathComponent("runtime-packs/python-notebook/bin/marimo").path,
            "/opt/homebrew/bin/marimo",
            "/usr/local/bin/marimo",
        ].first(where: { FileManager.default.isExecutableFile(atPath: $0) }).map { URL(fileURLWithPath: $0) }
    }
}
