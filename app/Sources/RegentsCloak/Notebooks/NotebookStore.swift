import AppKit
import CloakChat
import CloakControl
import CloakFFI
import Darwin
import Foundation
import Observation
import UniformTypeIdentifiers

private final class NotebookProcessGuard: @unchecked Sendable {
    private let lock = NSLock()
    private var proc: Process?
    private var observer: NSObjectProtocol?
    init() {
        observer = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { [weak self] _ in self?.terminate() }
    }
    deinit {
        if let obs = observer { NotificationCenter.default.removeObserver(obs) }
        terminate()
    }
    func set(_ p: Process?) { lock.withLock { proc = p } }
    func isSame(_ p: Process) -> Bool { lock.withLock { proc === p } }
    func clearIfSame(_ p: Process) { lock.withLock { if proc === p { proc = nil } } }
    func terminate() {
        let p: Process? = lock.withLock { defer { proc = nil }; return proc }
        if let p, p.isRunning { p.terminate() }
    }
}

@MainActor @Observable
final class NotebookStore {
    let settings: AppSettings
    private let procGuard = NotebookProcessGuard()
    private var launchGeneration: UInt64 = 0
    private var loadGeneration: UInt64 = 0
    private var importGeneration: UInt64 = 0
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

    func handlePolicyChange() {
        guard let spec = activeLaunchSpec,
              settings.offlineSessionEnforced || settings.securityProfile != .privateCloud else { return }
        let activeDoc = snapshot?.notebooks.first { $0.documentId == spec.documentId }
        if let activeDoc, activeDoc.networkPolicy != .off {
            stopActiveSession()
            noticeText = "Stopped local marimo session because offline / Local Only / Anon-only policy was enabled."
        }
    }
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
        importGeneration &+= 1
        let gen = importGeneration
        let readResult = await Task.detached(priority: .userInitiated) {
            SafeLocalFileReader.readUTF8(url: url, maxBytes: SafeLocalFileReader.defaultMaxBytes)
        }.value
        guard gen == importGeneration else { return }
        let raw: String
        switch readResult {
        case .success(let text): raw = text
        case .failure(let err):
            errorText = err.message(fileName: url.lastPathComponent, kindLabel: ".ipynb import")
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
        launchGeneration &+= 1
        let myGen = launchGeneration
        let args: [String: Any] = [
            "documentId": docID, "securityProfile": settings.securityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced, "readOnlyApp": readOnlyApp, "port": 0,
        ]
        guard let spec: MarimoLaunchSpecDTO = await call("notebooks.prepare_launch", args),
              myGen == launchGeneration else { return }
        activeLaunchSpec = spec
        guard let bin = locateMarimoBinary() else {
            noticeText = "Prepared authenticated loopback launch spec (127.0.0.1:\(spec.port)); install pinned Notebook Runtime Pack or `marimo` CLI to start live WKWebView."
            return
        }
        let proc = Process()
        proc.executableURL = bin
        proc.arguments = spec.args
        proc.currentDirectoryURL = URL(fileURLWithPath: spec.workspaceDir)
        var env = spec.env
        let binDir = bin.deletingLastPathComponent().path
        let basePath = env["PATH"] ?? "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
        if !basePath.split(separator: ":").contains(Substring(binDir)) { env["PATH"] = "\(binDir):\(basePath)" }
        proc.environment = env
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        let guardRef = procGuard
        proc.terminationHandler = { [weak self] finished in
            let status = finished.terminationStatus
            let wasActive = guardRef.isSame(finished)
            guardRef.clearIfSame(finished)
            guard wasActive else { return }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.activeEditorURL = nil
                self.noticeText = "Local marimo process exited (status \(status)); durable .py source preserved."
            }
        }
        do {
            try proc.run()
            procGuard.set(proc)
            noticeText = "Starting local marimo on 127.0.0.1:\(spec.port)…"
            let ready = await Self.waitForLoopbackPort(UInt16(clamping: spec.port), process: proc)
            guard myGen == launchGeneration, procGuard.isSame(proc) else { return }
            if ready {
                activeEditorURL = URL(string: spec.loopbackUrl)
                noticeText = "Launched loopback marimo on 127.0.0.1:\(spec.port) with ephemeral auth token."
            } else if proc.isRunning {
                stopActiveSession()
                errorText = "Local marimo did not accept loopback connections on 127.0.0.1:\(spec.port) within 4 seconds."
            }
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
        launchGeneration &+= 1
        activeEditorURL = nil
        procGuard.terminate()
    }

    private static func waitForLoopbackPort(_ port: UInt16, process: Process) async -> Bool {
        guard port > 0 else { return false }
        for _ in 0..<40 {
            if Task.isCancelled || !process.isRunning { return false }
            let open = await Task.detached(priority: .userInitiated) { isLoopbackPortOpen(port) }.value
            if open { return true }
            try? await Task.sleep(for: .milliseconds(100))
        }
        return false
    }

    private nonisolated static func isLoopbackPortOpen(_ port: UInt16) -> Bool {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { Darwin.close(fd) }
        var tv = timeval(tv_sec: 0, tv_usec: 150_000)
        _ = withUnsafePointer(to: &tv) { ptr in
            setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, ptr, socklen_t(MemoryLayout<timeval>.size))
        }
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        return withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        } == 0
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

    func proposeSampleAgentEdit(doc: NotebookDocumentDTO) async {
        let targetCell = doc.cells.first(where: { $0.cellType == "python" }) ?? doc.cells.last
        let cellID = targetCell?.cellId ?? "cell-2"
        let base = targetCell?.code ?? "import marimo as mo"
        let proposed = base + "\n# Agent suggestion: log ensemble RMSD quantile summary locally\n_rmsd_summary = {\"median_A\": 1.42, \"p95_A\": 2.18, \"network\": \"off\"}\nmo.md(f\"**Local RMSD Summary:** median `{_rmsd_summary['median_A']} Å` · p95 `{_rmsd_summary['p95_A']} Å`\")"
        let args: [String: Any] = [
            "documentId": doc.documentId,
            "cellId": cellID,
            "code": proposed,
            "rationale": "Add reproducible local RMSD summary readout (zero outbound network).",
            "proposedBy": "Claude Code (via Cloak MCP)",
        ]
        if let _: ProposedCellEditDTO = await call("notebooks.propose_edit", args) {
            noticeText = "Queued inline agent cell diff on '\(cellID)' — review before committing."
            await loadSnapshot(selecting: doc.documentId)
        }
    }

    func commitProposal(docID: String, proposalID: String) async {
        if let doc: NotebookDocumentDTO = await call("notebooks.commit_edit", ["documentId": docID, "proposalId": proposalID]) {
            noticeText = "Committed proposal to durable .py (rev \(doc.localDocumentRevision) · sha256 \(doc.sourceSha256.prefix(12))…)."
            await loadSnapshot(selecting: docID)
        }
    }

    func dismissProposal(docID: String, proposalID: String) async {
        if let _: NotebookDocumentDTO = await call("notebooks.dismiss_edit", ["documentId": docID, "proposalId": proposalID]) {
            noticeText = "Dismissed pending agent proposal; durable .py unchanged."
            await loadSnapshot(selecting: docID)
        }
    }

    func stageNotebookToMoleculeAirlock(doc: NotebookDocumentDTO, labID: String = "mol-local-draft-lab") async {
        guard let sourcePath = doc.sourcePath, !sourcePath.isEmpty else {
            errorText = "Notebook durable .py path is unavailable in preview mode."
            return
        }
        let fileName = URL(fileURLWithPath: sourcePath).lastPathComponent
        let args: [String: Any] = [
            "labId": labID,
            "fileName": fileName.isEmpty ? "\(doc.documentId).py" : fileName,
            "mimeType": "text/plain",
            "sourcePath": sourcePath,
        ]
        if let staged: StagedSciencePayloadDTO = await call("molecule.stage_upload", args) {
            let scan = staged.disclosure?.leakScan
            let secrets = scan?.secretCount ?? 0
            let pii = scan?.piiCount ?? 0
            let terms = scan?.privateTermHits.count ?? 0
            let corpus = scan?.corpusOverlapHits.count ?? 0
            noticeText = staged.readyForReview
                ? "Molecule IP X-Ray Clear: \(staged.fileName) frozen (sha256 \(staged.frozenSha256.prefix(12))…) — review in Work → Bio → Labs."
                : "Molecule IP X-Ray Blocked \(staged.fileName): \(secrets) secret(s), \(pii) PII, \(terms) private-term, \(corpus) corpus-overlap hit(s)."
        }
    }

    private func locateMarimoBinary() -> URL? {
        let home = NSHomeDirectory()
        return [
            Launch.layout.support.appendingPathComponent("runtime-packs/python-notebook/bin/marimo").path,
            home + "/.local/bin/marimo",
            home + "/.local/share/uv/tools/marimo/bin/marimo",
            "/opt/homebrew/bin/marimo",
            "/usr/local/bin/marimo",
        ].first(where: { FileManager.default.isExecutableFile(atPath: $0) }).map { URL(fileURLWithPath: $0) }
    }
}
