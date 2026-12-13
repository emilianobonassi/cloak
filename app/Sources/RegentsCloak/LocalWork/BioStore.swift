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

@MainActor @Observable
final class BioStore {
    let settings: AppSettings
    let supervisor: Supervisor
    private var syncGeneration: UInt64 = 0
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
    var errorText: String?
    var noticeText: String?

    init(settings: AppSettings, supervisor: Supervisor) {
        self.settings = settings
        self.supervisor = supervisor
    }

    var dataDir: String { Launch.layout.support.path }

    var localScienceEnvSummary: String {
        let fm = FileManager.default
        let has = { (paths: [String]) in paths.contains { fm.isExecutableFile(atPath: $0) } }
        let pack = Launch.layout.support.appendingPathComponent("runtime-packs/python-notebook/bin/marimo").path
        let uv = has(["/opt/homebrew/bin/uv", "/usr/local/bin/uv", NSHomeDirectory() + "/.local/bin/uv"])
        let marimo = has([pack, "/opt/homebrew/bin/marimo", "/usr/local/bin/marimo"])
        let py = has(["/opt/homebrew/bin/python3", "/usr/bin/python3"])
        return "Local env · uv: \(uv ? "ready" : "not found") · marimo: \(marimo ? "ready" : "install pack/CLI") · python3: \(py ? "ready" : "missing")"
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

    func pickAndStageLabFile() async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = "Stage & Scan"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let args: [String: Any] = [
            "dataDir": dataDir, "labId": selectedLabID,
            "fileName": url.lastPathComponent, "mimeType": "application/octet-stream", "sourcePath": url.path,
        ]
        if let staged: StagedSciencePayloadDTO = await tracked({
            try await ScienceFFI.call("molecule.stage_upload", args)
        }) {
            let size = ScienceUI.fileSize(UInt64(max(0, staged.sizeBytes)))
            noticeText = staged.readyForReview
                ? "Staged \(staged.fileName) (\(size) · sha256 \(staged.frozenSha256.prefix(16))…) — ready for human review."
                : "Blocked \(staged.fileName): PrivacyShield detected secrets."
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
