import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import SwiftUI

enum ScienceFFI {
    @MainActor
    static func call<R: Decodable & Sendable>(_ op: String, _ params: [String: Any]) async throws -> R {
        let rawData = try JSONSerialization.data(withJSONObject: params, options: [])
        let rawJSON = String(data: rawData, encoding: .utf8) ?? "{}"
        let outData = try await Task.detached(priority: .userInitiated) {
            try CloakFFI.invokeRawJSONData(op, rawParamsJSON: rawJSON)
        }.value
        return try JSONDecoder().decode(R.self, from: outData)
    }
}

enum ScienceUI {
    static func nonEmpty(_ raw: String, _ fallback: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? fallback : trimmed
    }

    static func plural(_ count: Int, _ singular: String, _ pluralWord: String) -> String {
        "\(count.formatted()) \(count == 1 ? singular : pluralWord)"
    }

    static func fileSize(_ bytes: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(clamping: bytes), countStyle: .file)
    }

    static func wrappedNote(_ text: String, color: Color = .secondary, lineLimit: Int? = nil) -> some View {
        Text(verbatim: text)
            .font(.caption)
            .foregroundStyle(color)
            .lineLimit(lineLimit)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct BioEnvCheckItem: Sendable, Identifiable {
    var id: String { name }
    let name: String
    let ready: Bool
    let detail: String
}

@MainActor @Observable
final class BioStore {
    let settings: AppSettings
    let supervisor: Supervisor
    private var syncGeneration: UInt64 = 0
    private var envCheckGeneration: UInt64 = 0
    private var inFlightCount = 0
    var isBusy: Bool { inFlightCount > 0 }

    var selectedSubTab: BioSubTab = .explore
    var snap: ScienceWorkspaceSnapshotDTO?
    var selectedLabID = "mol-local-draft-lab"
    var labFiles: [LabFileEntryDTO] = []

    var privacyProfile: BioPrivacyProfileOption = .localOnly {
        didSet { if oldValue != privacyProfile { researchPreview = nil } }
    }
    var requireTor = true { didSet { if oldValue != requireTor { researchPreview = nil } } }
    var allowAnonPublicReads = false { didSet { if oldValue != allowAnonPublicReads { researchPreview = nil } } }
    var researchQuestion = "" { didSet { if oldValue != researchQuestion { researchPreview = nil } } }
    var researchQueryKind = "papers" { didSet { if oldValue != researchQueryKind { researchPreview = nil } } }
    var researchPreview: BioResearchPreviewResponseDTO?
    var stagedPayload: StagedSciencePayloadDTO?
    var customPrivateTerms = ""
    var inlineDraftName = "assay-note.md"
    var inlineDraftText = ""
    var stageVisibility = "localConfidential"
    var envChecks: [BioEnvCheckItem] = [
        BioEnvCheckItem(name: "Python 3", ready: false, detail: "Checking…"),
        BioEnvCheckItem(name: "uv", ready: false, detail: "Checking…"),
        BioEnvCheckItem(name: "marimo", ready: false, detail: "Checking…"),
        BioEnvCheckItem(name: "MLX", ready: false, detail: "Checking…"),
        BioEnvCheckItem(name: "BioEmu2", ready: false, detail: "Checking…"),
    ]
    var errorText: String?
    var noticeText: String?

    init(settings: AppSettings, supervisor: Supervisor) {
        self.settings = settings
        self.supervisor = supervisor
    }

    var dataDir: String { Launch.layout.support.path }

    func refreshLocalEnvChecks() {
        envCheckGeneration &+= 1
        let gen = envCheckGeneration
        let supportPath = Launch.layout.support.path
        let homeDir = NSHomeDirectory()
        Task {
            let results = await Task.detached(priority: .utility) {
                Self.probeLocalScienceEnv(supportPath: supportPath, homeDir: homeDir)
            }.value
            guard gen == envCheckGeneration else { return }
            envChecks = results
        }
    }

    private nonisolated static func probeLocalScienceEnv(supportPath: String, homeDir: String) -> [BioEnvCheckItem] {
        let fm = FileManager.default
        let has = { (paths: [String]) in paths.contains { fm.isExecutableFile(atPath: $0) } }
        let packDir = URL(fileURLWithPath: supportPath).appendingPathComponent("runtime-packs/python-notebook")
        let pyOK = has([packDir.appendingPathComponent("bin/python3").path, "/opt/homebrew/bin/python3", "/usr/bin/python3"])
        let uvOK = has([packDir.appendingPathComponent("bin/uv").path, "/opt/homebrew/bin/uv", "/usr/local/bin/uv", homeDir + "/.local/bin/uv"])
        let marimoOK = has([packDir.appendingPathComponent("bin/marimo").path, "/opt/homebrew/bin/marimo", "/usr/local/bin/marimo"])
        let packOK = fm.isExecutableFile(atPath: packDir.appendingPathComponent("bin/marimo").path)
        let siteCandidates = [
            packDir.appendingPathComponent("lib/python3.12/site-packages"),
            URL(fileURLWithPath: "/opt/homebrew/lib/python3.12/site-packages"),
            URL(fileURLWithPath: "/opt/homebrew/lib/python3.13/site-packages"),
        ]
        let hasPkg = { (pkg: String) in
            siteCandidates.contains { fm.fileExists(atPath: $0.appendingPathComponent(pkg).path) }
        }
        return [
            BioEnvCheckItem(name: "Python 3", ready: pyOK, detail: pyOK ? "Executable found" : "Install via Runtime Pack"),
            BioEnvCheckItem(name: "uv", ready: uvOK, detail: uvOK ? "PEP 723 ready" : "Optional fast resolver"),
            BioEnvCheckItem(name: "marimo", ready: marimoOK, detail: packOK ? "Bundled pack ready" : (marimoOK ? "System CLI ready" : "Install pack or CLI")),
            BioEnvCheckItem(name: "MLX", ready: hasPkg("mlx"), detail: hasPkg("mlx") ? "Apple Silicon array ops" : "Auto-resolved via uv"),
            BioEnvCheckItem(name: "BioEmu2", ready: hasPkg("bioemu"), detail: hasPkg("bioemu") ? "Local sampler ready" : "Install via setup snippet"),
        ]
    }

    var localScienceEnvSummary: String {
        envChecks.map { "\($0.name): \($0.ready ? "ready" : "setup")" }.joined(separator: " · ")
    }

    private func gateParams() -> [String: Any] {
        var params: [String: Any] = [
            "dataDir": dataDir,
            "securityProfile": settings.securityProfile.rawValue,
            "privacyProfile": privacyProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced,
            "requireTor": requireTor,
            "allowAnonPublicReads": allowAnonPublicReads,
        ]
        if let tor = supervisor.torSocket { params["torSocksUnixPath"] = tor }
        return params
    }

    private func tracked<T>(_ op: () async throws -> T) async -> T? {
        inFlightCount += 1
        errorText = nil
        defer { inFlightCount = max(0, inFlightCount - 1) }
        do { return try await op() } catch { errorText = error.localizedDescription; return nil }
    }

    func syncAndLoad() async {
        syncGeneration &+= 1
        let gen = syncGeneration
        let cfg = gateParams()
        let labID = selectedLabID
        struct FilesRes: Decodable, Sendable { let files: [LabFileEntryDTO] }
        let res: (ScienceWorkspaceSnapshotDTO, [LabFileEntryDTO])? = await tracked {
            let workspace: ScienceWorkspaceSnapshotDTO = try await ScienceFFI.call("science.update_config", cfg)
            let resolved = workspace.labs.first(where: { $0.labId == labID })?.labId
                ?? workspace.labs.first?.labId ?? labID
            let files: FilesRes = try await ScienceFFI.call("molecule.list_files", ["dataDir": dataDir, "labId": resolved])
            return (workspace, files.files)
        }
        guard gen == syncGeneration, let (workspace, files) = res else { return }
        snap = workspace
        labFiles = files
        if let first = workspace.labs.first?.labId,
           !workspace.labs.contains(where: { $0.labId == selectedLabID }) {
            selectedLabID = first
        }
    }

    func selectLab(_ labID: String) async {
        selectedLabID = labID
        await syncAndLoad()
    }

    func previewLiteratureResearch() async {
        let q = researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return }
        researchPreview = nil
        let kind = researchQueryKind
        var args = gateParams()
        args["question"] = q
        args["queryKind"] = kind
        if let preview: BioResearchPreviewResponseDTO = await tracked({
            try await ScienceFFI.call("bio.preview_research", args)
        }), researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines) == q, researchQueryKind == kind {
            researchPreview = preview
        }
    }

    private func parsedPrivateTerms() -> [String] {
        customPrivateTerms
            .split(whereSeparator: { $0 == "," || $0 == "\n" })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    func pickAndStageLabFile() async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = "Stage & X-Ray Scan"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        await stageLabFile(at: url)
    }

    func stageLabFile(at url: URL) async {
        let ext = url.pathExtension.lowercased()
        let mime = switch ext {
        case "md": "text/markdown"
        case "csv": "text/csv"
        case "pdf": "application/pdf"
        case "png": "image/png"
        case "jpg", "jpeg": "image/jpeg"
        case "pdb", "fasta", "fa", "a3m", "py", "txt": "text/plain"
        default: "application/octet-stream"
        }
        var args: [String: Any] = [
            "dataDir": dataDir, "labId": selectedLabID,
            "fileName": url.lastPathComponent, "mimeType": mime, "sourcePath": url.path,
        ]
        let terms = parsedPrivateTerms()
        if !terms.isEmpty { args["privateTerms"] = terms }
        if let staged: StagedSciencePayloadDTO = await tracked({
            try await ScienceFFI.call("molecule.stage_upload", args)
        }) {
            stagedPayload = staged
            let size = ScienceUI.fileSize(UInt64(max(0, staged.sizeBytes)))
            noticeText = staged.readyForReview
                ? "X-Ray passed: \(staged.fileName) (\(size) · sha256 \(staged.frozenSha256.prefix(12))…) frozen for review."
                : "X-Ray blocked \(staged.fileName): secrets or private terms detected."
        }
    }

    func stageInlineDraft() async {
        let text = inlineDraftText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        let name = ScienceUI.nonEmpty(inlineDraftName, "assay-note.md")
        var args: [String: Any] = [
            "dataDir": dataDir, "labId": selectedLabID,
            "fileName": name, "mimeType": "text/markdown", "inlineContent": text,
        ]
        let terms = parsedPrivateTerms()
        if !terms.isEmpty { args["privateTerms"] = terms }
        if let staged: StagedSciencePayloadDTO = await tracked({
            try await ScienceFFI.call("molecule.stage_upload", args)
        }) {
            stagedPayload = staged
            noticeText = staged.readyForReview
                ? "X-Ray passed for draft \(staged.fileName) — ready to queue for lab approval."
                : "X-Ray blocked draft \(staged.fileName): inspect highlighted findings below."
        }
    }

    func proposeStagedUpload() async {
        guard let staged = stagedPayload else { return }
        let args: [String: Any] = [
            "dataDir": dataDir, "labId": selectedLabID,
            "stageId": staged.stageId, "visibility": stageVisibility,
        ]
        if let op: ScienceOperationDTO = await tracked({
            try await ScienceFFI.call("molecule.propose_upload", args)
        }) {
            noticeText = "Queued '\(op.summary)' (phase: \(op.phase)) — requires explicit human approval."
            await syncAndLoad()
        }
    }

    func cancelOperation(opID: String) async {
        if let op: ScienceOperationDTO = await tracked({
            try await ScienceFFI.call("science.cancel_op", ["dataDir": dataDir, "opId": opID])
        }) {
            noticeText = "Cancelled operation '\(op.summary)' cleanly."
            await syncAndLoad()
        }
    }

    func analyzeInNotebook(title: String, summary: String, citations: [String], onOpenNotebook: @MainActor (String) -> Void) async {
        struct Created: Decodable, Sendable { let documentId: String }
        let args: [String: Any] = ["dataDir": dataDir, "title": title, "contextSummary": summary, "citations": citations]
        if let created: Created = await tracked({ try await ScienceFFI.call("notebooks.create_bio_analysis", args) }) {
            onOpenNotebook(created.documentId)
        }
    }

    func openBioEmu2Notebook(onOpenNotebook: @MainActor (String) -> Void) async {
        struct Created: Decodable, Sendable { let documentId: String }
        if let created: Created = await tracked({
            try await ScienceFFI.call("notebooks.create_bioemu2_analysis", ["dataDir": dataDir])
        }) {
            onOpenNotebook(created.documentId)
        }
    }
}
