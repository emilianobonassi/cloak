import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import Darwin
import Foundation
import Observation
import UniformTypeIdentifiers

private final class NotebookProcessGuard: @unchecked Sendable {
    private let lock = NSLock()
    private var proc: Process?
    private var cancelled = false
    private var activeToken: UInt64 = 0
    private var observer: NSObjectProtocol?
    init() {
        observer = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { [weak self] _ in self?.cancelAndTerminate(synchronous: true) }
    }
    deinit {
        if let obs = observer { NotificationCenter.default.removeObserver(obs) }
        cancelAndTerminate(synchronous: true)
    }
    func beginRun() -> UInt64 {
        lock.withLock {
            activeToken &+= 1
            cancelled = false
            return activeToken
        }
    }
    func isCancelled(token: UInt64) -> Bool {
        lock.withLock { cancelled || token != activeToken }
    }
    func registerOrKill(_ p: Process, token: UInt64) -> Bool {
        let shouldKill: Bool = lock.withLock {
            if cancelled || token != activeToken { return true }
            proc = p
            return false
        }
        if shouldKill {
            Self.terminateTree(p, synchronous: false)
            return false
        }
        return true
    }
    func set(_ p: Process?) { lock.withLock { proc = p } }
    func isSame(_ p: Process) -> Bool { lock.withLock { proc === p } }
    func clearIfSame(_ p: Process) { lock.withLock { if proc === p { proc = nil } } }
    func cancelAndTerminate(synchronous: Bool = false) {
        let p: Process? = lock.withLock {
            cancelled = true
            activeToken &+= 1
            defer { proc = nil }
            return proc
        }
        if let p { Self.terminateTree(p, synchronous: synchronous) }
    }
    func terminate() { cancelAndTerminate(synchronous: false) }

    private static func descendantPIDs(of rootPID: pid_t) -> [pid_t] {
        guard rootPID > 0 else { return [] }
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_ALL, 0]
        var size: Int = 0
        guard Darwin.sysctl(&mib, u_int(mib.count), nil, &size, nil, 0) == 0, size > 0 else { return [] }
        let stride = MemoryLayout<kinfo_proc>.stride
        let count = size / stride + 16
        var procs = [kinfo_proc](repeating: kinfo_proc(), count: count)
        var actualSize = count * stride
        guard Darwin.sysctl(&mib, u_int(mib.count), &procs, &actualSize, nil, 0) == 0 else { return [] }
        let n = min(count, actualSize / stride)
        var childrenByParent: [pid_t: [pid_t]] = [:]
        for i in 0..<n {
            let pid = procs[i].kp_proc.p_pid
            let ppid = procs[i].kp_eproc.e_ppid
            if pid > 0 && ppid > 0 { childrenByParent[ppid, default: []].append(pid) }
        }
        var visited: Set<pid_t> = [rootPID]
        var queue: [pid_t] = [rootPID]
        var descendants: [pid_t] = []
        while !queue.isEmpty {
            let cur = queue.removeFirst()
            for child in childrenByParent[cur] ?? [] where visited.insert(child).inserted {
                descendants.append(child)
                queue.append(child)
            }
        }
        return descendants
    }

    private static func terminateTree(_ p: Process, synchronous: Bool) {
        let rootPID = p.processIdentifier
        let descendants = rootPID > 0 ? descendantPIDs(of: rootPID) : []
        for child in descendants.reversed() { _ = Darwin.kill(child, SIGTERM) }
        if p.isRunning { p.terminate() } else if rootPID > 0 { _ = Darwin.kill(rootPID, SIGTERM) }
        let escalate: @Sendable () -> Void = {
            for _ in 0..<10 {
                let rootAlive = rootPID > 0 && Darwin.kill(rootPID, 0) == 0
                let anyChildAlive = descendants.contains { Darwin.kill($0, 0) == 0 }
                if !rootAlive && !anyChildAlive { return }
                Darwin.usleep(25_000)
            }
            for child in descendants.reversed() {
                if Darwin.kill(child, 0) == 0 { _ = Darwin.kill(child, SIGKILL) }
            }
            if rootPID > 0 && Darwin.kill(rootPID, 0) == 0 { _ = Darwin.kill(rootPID, SIGKILL) }
        }
        if synchronous {
            escalate()
        } else {
            DispatchQueue.global(qos: .utility).async(execute: escalate)
        }
    }
}

enum NotebookRuntimeInstallState: Equatable, Sendable {
    case idle
    case installing(phase: String)
    case failed(message: String)
    case installed(version: String)

    var isInstalling: Bool {
        if case .installing = self { return true }
        return false
    }
}

@MainActor @Observable
final class NotebookStore {
    let settings: AppSettings
    private let procGuard = NotebookProcessGuard()
    private let installProcGuard = NotebookProcessGuard()
    private var launchGeneration: UInt64 = 0
    private var loadGeneration: UInt64 = 0
    private var importGeneration: UInt64 = 0
    private var installGeneration: UInt64 = 0
    private var hubPreviewGeneration: UInt64 = 0
    private var wasmCheckGeneration: UInt64 = 0
    private var inFlightCount = 0
    var isBusy: Bool { inFlightCount > 0 }

    var snapshot: NotebookLibrarySnapshotDTO?
    var selectedNotebookID: String? {
        didSet {
            if oldValue != selectedNotebookID {
                wasmCheckGeneration &+= 1
                hubPreviewGeneration &+= 1
                wasmReport = nil
                lastExport = nil
                hubDisclosurePreview = nil
                errorText = nil
                runtimeSetupSpec = nil
            }
        }
    }
    var inspectorTab: NotebookInspectorTab = .runtime
    var showInspector = false
    var newNotebookTitle = ""
    var newDependencySpec = ""
    var hubURLDraft = "" {
        didSet {
            if oldValue != hubURLDraft {
                hubPreviewGeneration &+= 1
                hubDisclosurePreview = nil
            }
        }
    }
    var hubProjectDraft = "" {
        didSet {
            if oldValue != hubProjectDraft {
                hubPreviewGeneration &+= 1
                hubDisclosurePreview = nil
            }
        }
    }
    var hubKeychainTokenSaved = false
    var hubDisclosurePreview: HubDisclosurePreviewDTO?

    var activeLaunchSpec: MarimoLaunchSpecDTO?
    var activeEditorURL: URL?
    var runtimeSetupSpec: MarimoLaunchSpecDTO?
    var runtimeInstallState: NotebookRuntimeInstallState = .idle
    var wasmReport: WasmCompatibilityReportDTO?
    var lastExport: NotebookExportOutcomeDTO?
    var errorText: String? {
        didSet { if errorText != nil { noticeText = nil } }
    }
    var noticeText: String? {
        didSet { if noticeText != nil { errorText = nil } }
    }

    private func setError(_ message: String) { errorText = message }
    func setNotice(_ message: String) { noticeText = message }

    private func invalidateHubPreview() {
        hubPreviewGeneration &+= 1
        hubDisclosurePreview = nil
    }

    init(settings: AppSettings) { self.settings = settings }

    var pinnedMarimoVersion: String {
        NotebookLaunchDefaults.sanitizedVersion(snapshot?.pinnedMarimoVersion)
    }

    var marimoInstallCommand: String {
        locateUVBinary() != nil
            ? "uv tool install marimo==\(pinnedMarimoVersion)"
            : "python3 -m pip install marimo==\(pinnedMarimoVersion)"
    }

    var marimoSourceURL: URL {
        URL(string: "https://pypi.org/project/marimo/\(pinnedMarimoVersion)/")
            ?? URL(string: "https://pypi.org/project/marimo/")!
    }

    var runtimeInstallBlockedReason: String? {
        if settings.offlineSessionEnforced || settings.effectiveSecurityProfile != .privateCloud {
            return "Offline, Local-only, and Anon-only modes block direct package downloads. Allow Private Cloud in Settings to install automatically, or copy the command below."
        }
        if locateUVBinary() == nil && locatePythonBinary() == nil {
            return "Python 3 or uv is required to install the Notebook Runtime automatically. Copy the command below after installing uv or Python."
        }
        return nil
    }

    static func preferredRunMode(for doc: NotebookDocumentDTO) -> (NotebookTrustOption, NotebookRuntimeOption) {
        let pair = NotebookLaunchDefaults.defaultMode(
            origin: doc.provenance.origin,
            trustState: doc.trustState,
            runtimeKind: doc.runtimeKind,
            dependencies: doc.dependencies
        )
        return (
            NotebookTrustOption(rawValue: pair.trust) ?? .wasm,
            NotebookRuntimeOption(rawValue: pair.runtime) ?? .wasm
        )
    }

    func handlePolicyChange() {
        invalidateHubPreview()
        if settings.offlineSessionEnforced || settings.effectiveSecurityProfile != .privateCloud {
            cancelRuntimeInstall()
        }
        guard let spec = activeLaunchSpec,
              settings.offlineSessionEnforced || settings.effectiveSecurityProfile != .privateCloud else { return }
        let activeDoc = snapshot?.notebooks.first { $0.documentId == spec.documentId }
        if activeDoc == nil || activeDoc?.networkPolicy != .off {
            stopActiveSession()
            setNotice("Stopped notebook session because offline or local-only mode was turned on.")
        }
    }
    var dataDir: String { Launch.layout.support.path }

    private func call<R: Decodable & Sendable>(_ op: String, _ params: [String: Any], preserveError: Bool = false) async -> R? {
        inFlightCount += 1
        if !preserveError { errorText = nil }
        defer { inFlightCount = max(0, inFlightCount - 1) }
        do {
            var withDir = params
            withDir["dataDir"] = dataDir
            return try await ScienceFFI.call(op, withDir)
        } catch {
            setError(error.localizedDescription)
            return nil
        }
    }

    func loadSnapshot(selecting preferredID: String? = nil) async {
        loadGeneration &+= 1
        let gen = loadGeneration
        guard let snap: NotebookLibrarySnapshotDTO = await call("notebooks.snapshot", [:], preserveError: true),
              gen == loadGeneration else { return }
        snapshot = snap
        hubKeychainTokenSaved = ProviderKeychain.marimoHub.hasSync()
        if let hub = snap.hubConfig, hub.configured {
            if hubURLDraft.isEmpty { hubURLDraft = hub.hubUrl }
            if hubProjectDraft.isEmpty { hubProjectDraft = hub.defaultProject }
        }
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
            setNotice("Created '\(doc.title)'.")
            await loadSnapshot(selecting: doc.documentId)
        }
    }

    var hasLocalMarimoBinary: Bool { locateMarimoBinary() != nil }

    func createFromTemplate(_ templateID: String, title: String? = nil) async {
        var args: [String: Any] = ["templateId": templateID]
        if let title, !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            args["title"] = title
        }
        if let doc: NotebookDocumentDTO = await call("notebooks.create_from_template", args) {
            setNotice("Opened ‘\(doc.title)’.")
            await loadSnapshot(selecting: doc.documentId)
            if hasLocalMarimoBinary && selectedNotebookID == doc.documentId {
                await runNotebook(doc)
            }
        }
    }

    func importNotebookFromPanel() async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [
            UTType(filenameExtension: "ipynb") ?? .json,
            UTType.pythonScript,
        ]
        panel.prompt = "Import Notebook"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        importGeneration &+= 1
        let gen = importGeneration
        let isPython = url.pathExtension.lowercased() == "py"
        let readResult = await Task.detached(priority: .userInitiated) {
            SafeLocalFileReader.readUTF8(url: url, maxBytes: SafeLocalFileReader.defaultMaxBytes)
        }.value
        guard gen == importGeneration else { return }
        let raw: String
        switch readResult {
        case .success(let text): raw = text
        case .failure(let err):
            errorText = err.message(fileName: url.lastPathComponent, kindLabel: isPython ? ".py import" : ".ipynb import")
            return
        }
        let op = isPython ? "notebooks.import_py" : "notebooks.import_ipynb"
        let key = isPython ? "pythonSource" : "ipynbJson"
        let args: [String: Any] = ["title": url.deletingPathExtension().lastPathComponent, key: raw]
        if let doc: NotebookDocumentDTO = await call(op, args) {
            noticeText = doc.conversionWarnings.isEmpty
                ? "Imported '\(doc.title)'."
                : "Imported '\(doc.title)' (\(ScienceUI.plural(doc.conversionWarnings.count, "warning", "warnings")))."
            await loadSnapshot(selecting: doc.documentId)
        }
    }

    @discardableResult
    func updateTrustAndRuntime(
        docID: String,
        trust: NotebookTrustOption,
        runtime: NotebookRuntimeOption,
        network: NotebookNetworkPolicyDTO = .off
    ) async -> Bool {
        if activeLaunchSpec?.documentId == docID {
            let cur = snapshot?.notebooks.first(where: { $0.documentId == docID })
            let changed = cur == nil
                || cur?.trustState != trust.rawValue
                || cur?.runtimeKind != runtime.rawValue
                || cur?.networkPolicy != network
            if trust == .sourceOnly || changed {
                await stopActiveSessionAndSync()
            }
        }
        let netVal: Any = switch network {
        case .off: "off"
        case .userApproved: "userApproved"
        case .approvedDomains(let d): ["approvedDomains": d]
        }
        let args: [String: Any] = [
            "documentId": docID, "trustState": trust.rawValue, "runtimeKind": runtime.rawValue,
            "securityProfile": settings.effectiveSecurityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced, "networkPolicy": netVal,
        ]
        if let _: NotebookDocumentDTO = await call("notebooks.set_trust_and_runtime", args) {
            await loadSnapshot(selecting: docID)
            return true
        }
        return false
    }

    /// Single-click privacy-first Run CTA: selects the safest compatible runtime automatically and starts the notebook.
    func runNotebook(_ doc: NotebookDocumentDTO) async {
        if doc.trustState == "sourceOnly" {
            let (trust, runtime) = Self.preferredRunMode(for: doc)
            let updated = await updateTrustAndRuntime(docID: doc.documentId, trust: trust, runtime: runtime, network: doc.networkPolicy)
            guard updated else { return }
        }
        await launchEmbeddedEditor(docID: doc.documentId)
    }

    func applyAgentPreset(docID: String, preset: String) async {
        let isSuggest = preset == "suggest", isDrive = preset == "drive"
        let perm: [String: Any] = [
            "readSource": true, "proposeEdits": isSuggest || isDrive, "commitEdits": isDrive,
            "runCells": isDrive, "installPackages": false, "readGrantedFiles": isDrive, "publish": false,
        ]
        if let _: NotebookDocumentDTO = await call("notebooks.set_agent_permission", ["documentId": docID, "permission": perm]) {
            noticeText = "Agent access set to \(preset.capitalized)."
            await loadSnapshot(selecting: docID)
        }
    }

    private func authenticateOwner(reason: String) async -> Bool {
        inFlightCount += 1
        defer { inFlightCount = max(0, inFlightCount - 1) }
        do {
            try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
            return true
        } catch {
            if error != .cancelled {
                setError(error.localizedDescription)
            }
            return false
        }
    }

    func saveHubConfiguration(token: String?) async -> Bool {
        let url = hubURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !url.isEmpty else { return false }
        let cleanTok = token?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard await authenticateOwner(reason: "Save self-hosted marimoHub connection (\(url))") else {
            return false
        }
        let args: [String: Any] = [
            "hubUrl": url,
            "defaultProject": ScienceUI.nonEmpty(hubProjectDraft, "default"),
            "tokenTtlSecs": 3600,
        ]
        if let cfg: MarimoHubConfigDTO = await call("notebooks.hub_configure", args) {
            if let cleanTok, !cleanTok.isEmpty {
                do {
                    try await ProviderKeychain.marimoHub.store(cleanTok)
                    hubKeychainTokenSaved = true
                } catch {
                    errorText = "Saved Hub URL, but failed to store token in macOS Keychain (\(error))."
                    return false
                }
            }
            hubURLDraft = cfg.hubUrl
            hubProjectDraft = cfg.defaultProject
            noticeText = cleanTok?.isEmpty == false
                ? "Saved self-hosted marimoHub config for \(cfg.hubUrl) (token encrypted in macOS Keychain)."
                : "Saved self-hosted marimoHub config for \(cfg.hubUrl)."
            await loadSnapshot(selecting: selectedNotebookID)
            return true
        }
        return false
    }

    func clearHubToken() async {
        guard await authenticateOwner(reason: "Clear saved marimoHub credential") else { return }
        do {
            try await ProviderKeychain.marimoHub.remove()
            hubKeychainTokenSaved = false
        } catch {
            errorText = "Failed to remove marimoHub token from macOS Keychain (\(error))."
            return
        }
        if let _: MarimoHubConfigDTO = await call("notebooks.hub_clear_token", [:]) {
            noticeText = "Cleared saved marimoHub token."
            await loadSnapshot(selecting: selectedNotebookID)
        }
    }

    private func buildHubDisclosureContext(docID: String) async -> (terms: [String], corpus: [[String]]) {
        let project = settings.activeProjectProfile
        let mergedRaw = ProjectProfileResolver.mergedPrivateTermsRaw(
            active: project, globalTermsRaw: settings.doorPrivateTerms
        )
        let privateTerms = PrivacyShieldPolicy.parsePrivateTerms(mergedRaw)
        let folders = ProjectProfileResolver.effectiveApprovedFolders(
            active: project, globalFolders: settings.localApprovedFolders
        )
        let useMemory = settings.localUseMemory
        let syncHermes = settings.localSyncHermesMemory
        let (projectName, projectNotes) = (project?.name, project?.localNotes)
        let doc = snapshot?.notebooks.first { $0.documentId == docID }
        let sourcePath = doc?.sourcePath
        let fallbackProbe = [
            doc?.title ?? "",
            hubProjectDraft,
            (doc?.cells.map(\.code).joined(separator: "\n") ?? ""),
        ].joined(separator: "\n")
        let corpus: [[String]] = await Task.detached(priority: .userInitiated) {
            let diskSource: String = {
                guard let path = sourcePath, !path.isEmpty,
                      case .success(let text) = SafeLocalFileReader.readUTF8(url: URL(fileURLWithPath: path), maxBytes: 16_384)
                else { return "" }
                return text
            }()
            let probeText = String((diskSource.isEmpty ? fallbackProbe : diskSource).prefix(8_000))
            let mem = useMemory ? LocalMemoryStore().load(syncHermes: syncHermes) : .init()
            return LocalFolderRAGIndex.shared.buildPrivateCorpus(
                probeText: probeText,
                userMarkdown: mem.user,
                memoryMarkdown: mem.memory,
                projectName: projectName,
                projectNotes: projectNotes,
                folders: folders
            )
        }.value
        return (privateTerms, corpus)
    }

    func previewHubPublish(docID: String) async {
        hubPreviewGeneration &+= 1
        let gen = hubPreviewGeneration
        let ctx = await buildHubDisclosureContext(docID: docID)
        guard gen == hubPreviewGeneration, selectedNotebookID == docID else { return }
        var args: [String: Any] = [
            "documentId": docID,
            "securityProfile": settings.effectiveSecurityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced,
            "privateTerms": ctx.terms,
            "privateCorpus": ctx.corpus,
        ]
        let u = hubURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if !u.isEmpty { args["hubUrl"] = u }
        let p = hubProjectDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if !p.isEmpty { args["remoteProject"] = p }
        if let prev: HubDisclosurePreviewDTO = await call("notebooks.hub_preview_publish", args),
           gen == hubPreviewGeneration,
           selectedNotebookID == docID {
            hubDisclosurePreview = prev
        }
    }

    func proposeHubPublish(docID: String) async {
        guard let reviewedPreview = hubDisclosurePreview, reviewedPreview.readyForPublish else {
            setError("Run Review What Leaves Mac first so Cloak can bind your proposal to the exact reviewed payload.")
            return
        }
        let ctx = await buildHubDisclosureContext(docID: docID)
        let args: [String: Any] = [
            "documentId": docID,
            "securityProfile": settings.effectiveSecurityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced,
            "privateTerms": ctx.terms,
            "privateCorpus": ctx.corpus,
            "hubUrl": reviewedPreview.hubUrl,
            "remoteProject": reviewedPreview.remoteProject,
            "expectedPayloadSha256": reviewedPreview.payloadSha256,
        ]
        if let prop: NotebookPublishProposalDTO = await call("notebooks.hub_propose_publish", args) {
            invalidateHubPreview()
            setNotice("Queued marimoHub publish proposal (sha256 \(prop.payloadSha256.prefix(12))…) for approval.")
            await loadSnapshot(selecting: docID)
        }
    }

    func approvePublishProposal(docID: String, proposal: NotebookPublishProposalDTO) async {
        guard await authenticateOwner(
            reason: "Approve publishing notebook to \(proposal.hubUrl) (sha256:\(proposal.payloadSha256.prefix(12)))"
        ) else { return }
        let ctx = await buildHubDisclosureContext(docID: docID)
        let args: [String: Any] = [
            "documentId": docID,
            "proposalId": proposal.proposalId,
            "expectedPayloadSha256": proposal.payloadSha256,
            "securityProfile": settings.effectiveSecurityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced,
            "privateTerms": ctx.terms,
            "privateCorpus": ctx.corpus,
        ]
        if let updated: NotebookPublishProposalDTO = await call("notebooks.hub_approve_publish", args) {
            noticeText = updated.transportNote
            await loadSnapshot(selecting: docID)
        }
    }

    func dismissPublishProposal(docID: String, proposalID: String) async {
        if let _: NotebookDocumentDTO = await call("notebooks.hub_dismiss_publish", ["documentId": docID, "proposalId": proposalID]) {
            noticeText = "Dismissed marimoHub publish proposal."
            await loadSnapshot(selecting: docID)
        }
    }

    func addDependency(docID: String) async {
        let pkg = newDependencySpec.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !pkg.isEmpty else { return }
        wasmCheckGeneration &+= 1
        wasmReport = nil
        invalidateHubPreview()
        if let _: NotebookDocumentDTO = await call("notebooks.add_dependency", ["documentId": docID, "packageSpec": pkg]) {
            newDependencySpec = ""
            setNotice("Added package '\(pkg)'.")
            await loadSnapshot(selecting: docID)
        }
    }

    func attachReadOnlyFile(docID: String) async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = "Grant Read-Only Access"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        invalidateHubPreview()
        let args: [String: Any] = ["documentId": docID, "sourcePath": url.path, "label": url.lastPathComponent, "readOnly": true]
        if let _: NotebookFileGrantDTO = await call("notebooks.attach_file", args) {
            setNotice("Granted read-only access to '\(url.lastPathComponent)'.")
            await loadSnapshot(selecting: docID)
        }
    }

    func launchEmbeddedEditor(docID: String, readOnlyApp: Bool = false) async {
        await stopActiveSessionAndSync()
        runtimeSetupSpec = nil
        noticeText = nil
        launchGeneration &+= 1
        let myGen = launchGeneration
        let runToken = procGuard.beginRun()
        let docTitle = snapshot?.notebooks.first(where: { $0.documentId == docID })?.title ?? "Notebook"
        let args: [String: Any] = [
            "documentId": docID, "securityProfile": settings.effectiveSecurityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced, "readOnlyApp": readOnlyApp, "port": 0,
        ]
        guard let spec: MarimoLaunchSpecDTO = await call("notebooks.prepare_launch", args),
              myGen == launchGeneration,
              !procGuard.isCancelled(token: runToken) else { return }
        guard let bin = locateMarimoBinary() else {
            if selectedNotebookID == docID {
                runtimeSetupSpec = spec
            }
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
                let stoppedDocID = self.activeLaunchSpec?.documentId
                self.activeEditorURL = nil
                self.activeLaunchSpec = nil
                if let stoppedDocID {
                    let _: NotebookDocumentDTO? = await self.call("notebooks.interrupt", ["documentId": stoppedDocID], preserveError: true)
                    await self.loadSnapshot(selecting: self.selectedNotebookID)
                }
                if status != 0 {
                    let cleanName = ScienceUI.singleLine(docTitle, "Notebook")
                    self.setNotice("‘\(cleanName)’ stopped (exit code \(status)). Your file is saved.")
                }
            }
        }
        do {
            try proc.run()
            guard procGuard.registerOrKill(proc, token: runToken) else { return }
            activeLaunchSpec = spec
            setNotice("Starting notebook at 127.0.0.1:\(spec.port)…")
            let ready = await Self.waitForLoopbackPort(UInt16(clamping: spec.port), process: proc)
            guard myGen == launchGeneration, procGuard.isSame(proc) else { return }
            if ready && proc.isRunning {
                activeEditorURL = URL(string: spec.loopbackUrl)
                runtimeSetupSpec = nil
                noticeText = nil
                let _: NotebookExecutionRecordDTO? = await call("notebooks.record_session_start", [
                    "documentId": docID,
                    "securityProfile": settings.effectiveSecurityProfile.rawValue,
                    "offlineSessionEnforced": settings.offlineSessionEnforced,
                ], preserveError: true)
                await loadSnapshot(selecting: selectedNotebookID)
            } else if proc.isRunning {
                await stopActiveSessionAndSync()
                setError("Notebook took too long to start locally on 127.0.0.1:\(spec.port). Try clicking Run again.")
            } else {
                activeLaunchSpec = nil
                activeEditorURL = nil
            }
        } catch {
            activeLaunchSpec = nil
            activeEditorURL = nil
            setError(error.localizedDescription)
        }
    }

    func openLoopbackInBrowser(spec: MarimoLaunchSpecDTO) {
        guard let url = NotebookLaunchDefaults.validatedLoopbackURL(
            loopbackURL: spec.loopbackUrl,
            port: spec.port,
            isRunning: activeEditorURL != nil
        ) else { return }
        NSWorkspace.shared.open(url)
    }

    func installNotebookRuntime(autoLaunchDocID: String? = nil) async {
        if let blocked = runtimeInstallBlockedReason {
            runtimeInstallState = .failed(message: blocked)
            return
        }
        cancelRuntimeInstall()
        installGeneration &+= 1
        let gen = installGeneration
        let runToken = installProcGuard.beginRun()
        let version = pinnedMarimoVersion
        let packDir = Launch.layout.support.appendingPathComponent("runtime-packs/python-notebook")
        let uvBin = locateUVBinary()
        let pyBin = locatePythonBinary()
        let installGuard = installProcGuard

        runtimeInstallState = .installing(phase: "Creating isolated Notebook Runtime…")
        let outcome: Result<Void, RuntimeInstallError> = await Task.detached(priority: .userInitiated) {
            Self.runPackInstall(packDir: packDir, version: version, uvBin: uvBin, pyBin: pyBin, procGuard: installGuard, token: runToken)
        }.value

        guard gen == installGeneration, !installProcGuard.isCancelled(token: runToken) else { return }
        switch outcome {
        case .success:
            runtimeInstallState = .installed(version: version)
            runtimeSetupSpec = nil
            if let docID = autoLaunchDocID, selectedNotebookID == docID {
                await launchEmbeddedEditor(docID: docID)
            }
        case .failure(let err):
            runtimeInstallState = .failed(message: err.message)
        }
    }

    func cancelRuntimeInstall() {
        installGeneration &+= 1
        installProcGuard.cancelAndTerminate()
        if runtimeInstallState.isInstalling {
            runtimeInstallState = .idle
        }
    }

    private struct RuntimeInstallError: Error, Sendable { let message: String }

    private nonisolated static func runPackInstall(
        packDir: URL,
        version: String,
        uvBin: URL?,
        pyBin: URL?,
        procGuard: NotebookProcessGuard,
        token: UInt64
    ) -> Result<Void, RuntimeInstallError> {
        if procGuard.isCancelled(token: token) {
            return .failure(RuntimeInstallError(message: "Runtime install cancelled."))
        }
        let fm = FileManager.default
        let tmpDir = packDir.appendingPathComponent("tmp")
        let installedMarimo = packDir.appendingPathComponent("bin/marimo").path
        var installSucceeded = false
        defer {
            try? fm.removeItem(at: tmpDir)
            if !installSucceeded && !fm.isExecutableFile(atPath: installedMarimo) {
                try? fm.removeItem(at: packDir)
            }
        }
        do {
            try Places.makeOwnerOnly(packDir.deletingLastPathComponent())
            try Places.makeOwnerOnly(packDir)
            try Places.makeOwnerOnly(tmpDir)
        } catch {
            return .failure(RuntimeInstallError(message: "Could not prepare owner-only runtime folder: \(error.localizedDescription)"))
        }

        let venvBin: URL
        let venvArgs: [String]
        let installBin: URL
        let installArgs: [String]
        if let uv = uvBin {
            venvBin = uv
            venvArgs = ["venv", "--allow-existing", packDir.path]
            installBin = uv
            installArgs = ["pip", "install", "--python", packDir.appendingPathComponent("bin/python").path, "marimo==\(version)"]
        } else if let py = pyBin {
            venvBin = py
            venvArgs = ["-m", "venv", packDir.path]
            installBin = packDir.appendingPathComponent("bin/pip")
            installArgs = ["install", "--disable-pip-version-check", "marimo==\(version)"]
        } else {
            return .failure(RuntimeInstallError(message: "No local uv or python3 executable found."))
        }

        let cleanEnv: [String: String] = [
            "HOME": packDir.path,
            "TMPDIR": tmpDir.path,
            "UV_CACHE_DIR": tmpDir.appendingPathComponent("uv-cache").path,
            "PIP_CACHE_DIR": tmpDir.appendingPathComponent("pip-cache").path,
            "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:\(NSHomeDirectory())/.local/bin",
            "LANG": "en_US.UTF-8",
        ]

        if procGuard.isCancelled(token: token) {
            return .failure(RuntimeInstallError(message: "Runtime install cancelled."))
        }
        if let err = runStep(executable: venvBin, args: venvArgs, env: cleanEnv, procGuard: procGuard, token: token) {
            return .failure(err)
        }
        if procGuard.isCancelled(token: token) {
            return .failure(RuntimeInstallError(message: "Runtime install cancelled before download."))
        }
        if let err = runStep(executable: installBin, args: installArgs, env: cleanEnv, procGuard: procGuard, token: token) {
            return .failure(err)
        }
        if procGuard.isCancelled(token: token) {
            return .failure(RuntimeInstallError(message: "Runtime install cancelled."))
        }
        guard fm.isExecutableFile(atPath: installedMarimo) else {
            return .failure(RuntimeInstallError(message: "Install finished, but marimo binary was not found in the runtime pack."))
        }
        installSucceeded = true
        return .success(())
    }

    private nonisolated static func runStep(
        executable: URL,
        args: [String],
        env: [String: String],
        procGuard: NotebookProcessGuard,
        token: UInt64
    ) -> RuntimeInstallError? {
        if procGuard.isCancelled(token: token) {
            return RuntimeInstallError(message: "Runtime install cancelled.")
        }
        let proc = Process()
        proc.executableURL = executable
        proc.arguments = args
        proc.environment = env
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = FileHandle.nullDevice
        let errPipe = Pipe()
        proc.standardError = errPipe
        do {
            try proc.run()
        } catch {
            return RuntimeInstallError(message: "Could not start \(executable.lastPathComponent): \(error.localizedDescription)")
        }
        guard procGuard.registerOrKill(proc, token: token) else {
            try? errPipe.fileHandleForReading.close()
            return RuntimeInstallError(message: "Runtime install cancelled.")
        }
        // Drain stderr with a strict 64 KiB rolling cap so large output cannot bloat RAM or block the child.
        let maxStderrBytes = 64 * 1024
        var errTail = Data()
        let reader = errPipe.fileHandleForReading
        while let chunk = try? reader.read(upToCount: 4096), !chunk.isEmpty {
            if errTail.count + chunk.count <= maxStderrBytes {
                errTail.append(chunk)
            } else if chunk.count >= maxStderrBytes {
                errTail = Data(chunk.suffix(maxStderrBytes))
            } else {
                let drop = errTail.count + chunk.count - maxStderrBytes
                errTail.removeFirst(drop)
                errTail.append(chunk)
            }
        }
        proc.waitUntilExit()
        procGuard.clearIfSame(proc)
        if procGuard.isCancelled(token: token) {
            return RuntimeInstallError(message: "Runtime install cancelled.")
        }
        guard proc.terminationStatus == 0 else {
            let tail = String(data: errTail.suffix(400), encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let detail = tail.isEmpty ? "exit code \(proc.terminationStatus)" : tail
            return RuntimeInstallError(message: "Runtime install failed: \(detail)")
        }
        return nil
    }

    func interruptActiveRun(docID: String) async {
        stopActiveSession(markInterrupted: false)
        if let _: NotebookDocumentDTO = await call("notebooks.interrupt", ["documentId": docID]) {
            setNotice("Stopped notebook. Your file is saved.")
            await loadSnapshot(selecting: docID)
        }
    }

    func stopActiveSession(markInterrupted: Bool = true) {
        let stoppedDocID = activeLaunchSpec?.documentId
        launchGeneration &+= 1
        activeEditorURL = nil
        activeLaunchSpec = nil
        procGuard.terminate()
        if markInterrupted, let stoppedDocID {
            Task { @MainActor [weak self] in
                guard let self else { return }
                let _: NotebookDocumentDTO? = await self.call(
                    "notebooks.interrupt",
                    ["documentId": stoppedDocID],
                    preserveError: true
                )
                await self.loadSnapshot(selecting: self.selectedNotebookID)
            }
        }
    }

    private func stopActiveSessionAndSync(markInterrupted: Bool = true) async {
        let stoppedDocID = activeLaunchSpec?.documentId
        stopActiveSession(markInterrupted: false)
        if markInterrupted, let stoppedDocID {
            let _: NotebookDocumentDTO? = await call(
                "notebooks.interrupt",
                ["documentId": stoppedDocID],
                preserveError: true
            )
            await loadSnapshot(selecting: selectedNotebookID)
        }
    }

    func handleWebViewRecovery(docID: String, reason: String) {
        setError(reason)
        if activeLaunchSpec?.documentId == docID {
            stopActiveSession()
        }
    }

    private static func waitForLoopbackPort(_ port: UInt16, process: Process) async -> Bool {
        guard port > 0 else { return false }
        for _ in 0..<100 {
            if Task.isCancelled || !process.isRunning { return false }
            let open = await Task.detached(priority: .userInitiated) { isLoopbackPortOpen(port) }.value
            if open && process.isRunning { return true }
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
        wasmCheckGeneration &+= 1
        let gen = wasmCheckGeneration
        if let report: WasmCompatibilityReportDTO = await call("notebooks.check_wasm", ["documentId": docID]),
           gen == wasmCheckGeneration,
           selectedNotebookID == docID {
            wasmReport = report
        }
    }

    func exportNotebook(docID: String, format: String) async {
        if let out: NotebookExportOutcomeDTO = await call("notebooks.export", ["documentId": docID, "format": format]) {
            if selectedNotebookID == docID {
                lastExport = out
            }
            setNotice("Exported \(format) (\(ScienceUI.fileSize(UInt64(max(0, out.byteLen))))) to \(out.outputPath).")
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
            noticeText = "Queued agent edit on '\(cellID)' for your review."
            await loadSnapshot(selecting: doc.documentId)
        }
    }

    func commitProposal(docID: String, proposalID: String) async {
        wasmCheckGeneration &+= 1
        invalidateHubPreview()
        if let doc: NotebookDocumentDTO = await call("notebooks.commit_edit", ["documentId": docID, "proposalId": proposalID]) {
            setNotice("Applied edit (rev \(doc.localDocumentRevision)).")
            await loadSnapshot(selecting: docID)
        }
    }

    func dismissProposal(docID: String, proposalID: String) async {
        if let _: NotebookDocumentDTO = await call("notebooks.dismiss_edit", ["documentId": docID, "proposalId": proposalID]) {
            setNotice("Dismissed suggested edit.")
            await loadSnapshot(selecting: docID)
        }
    }

    func stageNotebookToMoleculeAirlock(doc: NotebookDocumentDTO, labID: String = "mol-local-draft-lab") async {
        guard let sourcePath = doc.sourcePath, !sourcePath.isEmpty else {
            setError("Notebook durable .py path is unavailable in preview mode.")
            return
        }
        let ctx = await buildHubDisclosureContext(docID: doc.documentId)
        let fileName = URL(fileURLWithPath: sourcePath).lastPathComponent
        var args: [String: Any] = [
            "labId": labID,
            "fileName": fileName.isEmpty ? "\(doc.documentId).py" : fileName,
            "mimeType": "text/plain",
            "sourcePath": sourcePath,
        ]
        if !ctx.terms.isEmpty { args["privateTerms"] = ctx.terms }
        if !ctx.corpus.isEmpty { args["privateCorpus"] = ctx.corpus }
        if let staged: StagedSciencePayloadDTO = await call("molecule.stage_upload", args) {
            let scan = staged.disclosure?.leakScan
            let secrets = scan?.secretCount ?? 0
            let pii = scan?.piiCount ?? 0
            let terms = scan?.privateTermHits.count ?? 0
            let corpus = scan?.corpusOverlapHits.count ?? 0
            setNotice(staged.readyForReview
                ? "Ready for Molecule Lab: \(staged.fileName) passed privacy check. Open Work → Bio → Labs to review."
                : "Held back \(staged.fileName): found \(secrets) secret(s), \(pii) personal info, \(terms) private-term, and \(corpus) local-file match(es).")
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

    /// Bootstrap binaries MUST live outside `runtime-packs/python-notebook` so retries never overwrite their own interpreter.
    private func locateUVBinary() -> URL? {
        let home = NSHomeDirectory()
        return [
            home + "/.local/bin/uv",
            "/opt/homebrew/bin/uv",
            "/usr/local/bin/uv",
        ].first(where: { FileManager.default.isExecutableFile(atPath: $0) }).map { URL(fileURLWithPath: $0) }
    }

    private func locatePythonBinary() -> URL? {
        [
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/usr/bin/python3",
        ].first(where: { FileManager.default.isExecutableFile(atPath: $0) }).map { URL(fileURLWithPath: $0) }
    }
}
