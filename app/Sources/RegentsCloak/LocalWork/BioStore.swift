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

    /// Collapses embedded newlines/tabs and repeated spaces for single-line headings and table rows.
    static func singleLine(_ raw: String, _ fallback: String) -> String {
        let collapsed = raw
            .components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
        return collapsed.isEmpty ? fallback : collapsed
    }

    /// Joins non-empty segments cleanly without orphaned separators.
    static func joinedNonEmpty(_ parts: [String], separator: String = " · ") -> String {
        parts
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .joined(separator: separator)
    }

    static func plural(_ count: Int, _ singular: String, _ pluralWord: String) -> String {
        "\(count.formatted()) \(count == 1 ? singular : pluralWord)"
    }

    /// Compact count formatter for headers/cards (`1.3M`, `12.8K`) while keeping `0..9,999` exact.
    static func compactCount(_ count: Int) -> String {
        let absVal = abs(count)
        let sign = count < 0 ? "-" : ""
        if absVal >= 1_000_000 {
            return "\(sign)\((Double(absVal) / 1_000_000.0).formatted(.number.precision(.fractionLength(0...1))))M"
        }
        if absVal >= 10_000 {
            return "\(sign)\((Double(absVal) / 1_000.0).formatted(.number.precision(.fractionLength(0...1))))K"
        }
        return count.formatted()
    }

    static func compactPlural(_ count: Int, _ singular: String, _ pluralWord: String) -> String {
        "\(compactCount(count)) \(count == 1 ? singular : pluralWord)"
    }

    /// Formats finite Ångström measurements and guards against NaN/Infinity.
    static func finiteAngstrom(_ value: Double, digits: Int = 2) -> String {
        guard value.isFinite else { return "—" }
        return "\(value.formatted(.number.precision(.fractionLength(digits)))) Å"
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

    static func evidenceStatus(_ raw: String, readOnlySuffix: Bool = false) -> (title: String, tone: Tone) {
        switch raw {
        case "liveVerified":
            ("Live-verified", .ready)
        case "sourceObserved":
            (readOnlySuffix ? "Source-observed (Read-Only)" : "Source-observed", .attention)
        default:
            ("Documented", .off)
        }
    }

    static func opPhaseStatus(_ raw: String) -> (title: String, tone: Tone) {
        switch raw {
        case "prepared", "awaitingApproval": ("Needs Approval", .attention)
        case "approved": ("Approved", .working)
        case "completed": ("Completed", .ready)
        case "reconciling": ("Reconciling", .attention)
        case "cancelled": ("Cancelled", .off)
        case "failed": ("Failed", .blocked)
        default: (raw.capitalized, .off)
        }
    }

    static func roleLabel(_ raw: String) -> String {
        switch raw {
        case "owner": "Owner"
        case "contributor": "Contributor"
        case "viewer": "Viewer"
        case "agentContributor": "Agent Contributor"
        default: raw
        }
    }

    static func bibtexEntry(id: String, title: String, author: String, citations: [String]) -> String {
        let key = id.unicodeScalars.map { CharacterSet.alphanumerics.contains($0) ? Character($0) : "_" }
        let safeKey = String(key).trimmingCharacters(in: CharacterSet(charactersIn: "_"))
        let citeKey = safeKey.isEmpty ? "cloak_bio_note" : safeKey
        let cleanTitle = title.replacingOccurrences(of: "{", with: "(").replacingOccurrences(of: "}", with: ")")
        let cleanAuthor = author.replacingOccurrences(of: "{", with: "(").replacingOccurrences(of: "}", with: ")")
        let note = citations.joined(separator: "; ").replacingOccurrences(of: "{", with: "(").replacingOccurrences(of: "}", with: ")")
        return """
        @misc{\(citeKey),
          title = {\(cleanTitle)},
          author = {\(cleanAuthor)},
          note = {\(note)}
        }
        """
    }

    @MainActor
    static func externalLinkButton(
        _ title: String,
        url: URL,
        controlSize: ControlSize = .small,
        onExternalURL: @escaping (URL) -> Void
    ) -> some View {
        AppleBlueLink(title: title, external: true) {
            onExternalURL(url)
        }
        .font(controlSize == .mini ? .caption : .callout)
        .help("Open \(url.host ?? url.absoluteString) in your default browser")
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
    private var stageGeneration: UInt64 = 0
    private var inFlightCount = 0
    var isBusy: Bool { inFlightCount > 0 }

    var selectedSubTab: BioSubTab = .explore
    var snap: ScienceWorkspaceSnapshotDTO?
    var selectedLabID = "mol-local-draft-lab"
    var labFiles: [LabFileEntryDTO] = []
    var labRoles: [LabRoleAssignmentDTO] = []
    var labProvenance: [LabProvenanceRecordDTO] = []

    /// Derived strictly from Cloak's single global Security Profile (Local / Tor / Allow All) — never a per-app selector.
    var globalNetworkSummary: String {
        if settings.offlineSessionEnforced { return "Offline session" }
        switch settings.effectiveSecurityProfile {
        case .localOnly: return "Local only"
        case .anonCloud: return "Tor"
        case .privateCloud: return "Allow all"
        }
    }

    var researchQuestion = "" { didSet { if oldValue != researchQuestion { researchPreview = nil } } }
    var researchQueryKind = "papers" { didSet { if oldValue != researchQueryKind { researchPreview = nil } } }
    var researchPreview: BioResearchPreviewResponseDTO?
    var noteSynthesisDraft = ""
    var noteCitationsDraft = ""
    var openLabsDraftTitle = ""
    var openLabsDraftBody = ""
    var openLabsDraftCitations = ""
    var stagedOpenLabsDraft: OpenLabsPostDraftDTO?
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
        let marimoOK = has([
            packDir.appendingPathComponent("bin/marimo").path,
            homeDir + "/.local/bin/marimo",
            homeDir + "/.local/share/uv/tools/marimo/bin/marimo",
            "/opt/homebrew/bin/marimo",
            "/usr/local/bin/marimo",
        ])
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
        let profile = settings.effectiveSecurityProfile
        let offline = settings.offlineSessionEnforced
        let derivedPrivacy = (offline || profile == .localOnly) ? "localOnly" : "researchNetwork"
        let requireTor = (profile != .privateCloud) || offline || settings.tokenTor
        let allowAnonPublicReads = !offline && profile != .localOnly
        var params: [String: Any] = [
            "dataDir": dataDir,
            "securityProfile": settings.securityProfile.rawValue,
            "privacyProfile": derivedPrivacy,
            "offlineSessionEnforced": offline,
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
        struct LabBundleRes: Decodable, Sendable {
            let files: [LabFileEntryDTO]
            let roles: [LabRoleAssignmentDTO]?
            let provenance: [LabProvenanceRecordDTO]?
        }
        let res: (ScienceWorkspaceSnapshotDTO, LabBundleRes)? = await tracked {
            let workspace: ScienceWorkspaceSnapshotDTO = try await ScienceFFI.call("science.update_config", cfg)
            let resolved = workspace.labs.first(where: { $0.labId == labID })?.labId
                ?? workspace.labs.first?.labId ?? labID
            let bundle: LabBundleRes = try await ScienceFFI.call("molecule.list_files", ["dataDir": dataDir, "labId": resolved])
            return (workspace, bundle)
        }
        guard gen == syncGeneration, let (workspace, bundle) = res else { return }
        snap = workspace
        labFiles = bundle.files
        labRoles = bundle.roles ?? []
        labProvenance = bundle.provenance ?? []
        if let first = workspace.labs.first?.labId,
           !workspace.labs.contains(where: { $0.labId == selectedLabID }) {
            selectedLabID = first
        }
    }

    func selectLab(_ labID: String) async {
        if selectedLabID != labID {
            stageGeneration &+= 1
            stagedPayload = nil
        }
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
        panel.prompt = "Choose File"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        await stageLabFile(at: url)
    }

    private func performStageUpload(args baseArgs: [String: Any], targetLab: String, draftLabel: Bool) async {
        stageGeneration &+= 1
        let gen = stageGeneration
        var args = baseArgs
        let terms = parsedPrivateTerms()
        if !terms.isEmpty { args["privateTerms"] = terms }
        if let staged: StagedSciencePayloadDTO = await tracked({
            try await ScienceFFI.call("molecule.stage_upload", args)
        }), gen == stageGeneration, selectedLabID == targetLab {
            stagedPayload = staged
            let size = ScienceUI.fileSize(UInt64(max(0, staged.sizeBytes)))
            if staged.readyForReview {
                noticeText = draftLabel
                    ? "Draft ‘\(staged.fileName)’ passed privacy check and is ready for review."
                    : "‘\(staged.fileName)’ (\(size)) passed privacy check and is ready for review."
            } else {
                noticeText = "Held back ‘\(staged.fileName)’: found secrets, local file overlap, or private terms."
            }
        }
    }

    func stageLabFile(at url: URL) async {
        let targetLab = selectedLabID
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
        await performStageUpload(
            args: [
                "dataDir": dataDir, "labId": targetLab,
                "fileName": url.lastPathComponent, "mimeType": mime, "sourcePath": url.path,
            ],
            targetLab: targetLab,
            draftLabel: false
        )
    }

    func stageInlineDraft() async {
        let text = inlineDraftText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        let targetLab = selectedLabID
        let name = ScienceUI.nonEmpty(inlineDraftName, "assay-note.md")
        await performStageUpload(
            args: [
                "dataDir": dataDir, "labId": targetLab,
                "fileName": name, "mimeType": "text/markdown", "inlineContent": text,
            ],
            targetLab: targetLab,
            draftLabel: true
        )
    }

    func saveLocalResearchNote() async {
        let q = researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return }
        let cites = noteCitationsDraft
            .split(whereSeparator: { $0 == "\n" || $0 == "," })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let args: [String: Any] = [
            "dataDir": dataDir,
            "question": q,
            "queryKind": researchQueryKind,
            "synthesisMarkdown": noteSynthesisDraft.trimmingCharacters(in: .whitespacesAndNewlines),
            "citations": cites,
        ]
        if let saved: BiosResearchResultDTO = await tracked({
            try await ScienceFFI.call("bio.save_research_note", args)
        }) {
            noteSynthesisDraft = ""
            noteCitationsDraft = ""
            noticeText = "Saved '\(saved.question.prefix(64))' to your local research notebook."
            await syncAndLoad()
        }
    }

    func deleteLocalResearchNote(id: String) async {
        struct DelRes: Decodable, Sendable { let deleted: Bool }
        if let res: DelRes = await tracked({
            try await ScienceFFI.call("bio.delete_research_note", ["dataDir": dataDir, "researchId": id])
        }), res.deleted {
            noticeText = "Removed local research note."
            await syncAndLoad()
        }
    }

    func stageOpenLabsDraft() async {
        let title = openLabsDraftTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = openLabsDraftBody.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, !body.isEmpty else { return }
        let cites = openLabsDraftCitations
            .split(whereSeparator: { $0 == "\n" || $0 == "," })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        var args: [String: Any] = [
            "dataDir": dataDir, "title": title, "body": body, "citations": cites,
        ]
        let terms = parsedPrivateTerms()
        if !terms.isEmpty { args["privateTerms"] = terms }
        if let draft: OpenLabsPostDraftDTO = await tracked({
            try await ScienceFFI.call("bio.stage_openlabs_post", args)
        }) {
            stagedOpenLabsDraft = draft
            noticeText = draft.readyForReview
                ? "OpenLabs draft passed privacy check."
                : "OpenLabs draft held back — review the highlighted items below."
            await syncAndLoad()
        }
    }

    func proposeOpenLabsDraft(_ draft: OpenLabsPostDraftDTO) async {
        if let op: ScienceOperationDTO = await tracked({
            try await ScienceFFI.call("bio.propose_openlabs_post", ["dataDir": dataDir, "draftId": draft.draftId])
        }) {
            noticeText = "Queued '\(op.summary)' for human review before browser handoff."
            await syncAndLoad()
        }
    }

    func createLocalLab(name: String, summary: String) async {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        if let created: MoleculeLabDTO = await tracked({
            try await ScienceFFI.call("molecule.create_local_lab", [
                "dataDir": dataDir, "name": clean, "summary": summary.trimmingCharacters(in: .whitespacesAndNewlines),
            ])
        }) {
            selectedLabID = created.labId
            noticeText = "Created local confidential data room '\(created.name)'."
            await syncAndLoad()
        }
    }

    func toggleLaunchWatchlist(launchID: String) async {
        struct WatchRes: Decodable, Sendable { let launches: [BioLaunchListingDTO] }
        if let _: WatchRes = await tracked({
            try await ScienceFFI.call("bio.toggle_launch_watchlist", ["dataDir": dataDir, "launchId": launchID])
        }) {
            await syncAndLoad()
        }
    }

    private func authenticateOwner(reason: String) async -> Bool {
        do {
            try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
            return true
        } catch {
            if error != .cancelled {
                errorText = error.localizedDescription
            }
            return false
        }
    }

    func configureIdentity(kind: String, secret: String) async -> Bool {
        let trimmed = secret.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        guard await authenticateOwner(reason: "Save isolated Bio/Molecule credential (\(kind))") else {
            return false
        }
        if let updated: ScienceIdentityStatusDTO = await tracked({
            try await ScienceFFI.call("science.configure_identity", ["dataDir": dataDir, "kind": kind, "secret": trimmed])
        }) {
            noticeText = "Saved isolated credential for \(updated.label) (owner-only 0600, never exposed to agents)."
            await syncAndLoad()
            return true
        }
        return false
    }

    func clearIdentity(kind: String) async {
        guard await authenticateOwner(reason: "Clear isolated Bio/Molecule credential (\(kind))") else {
            return
        }
        if let updated: ScienceIdentityStatusDTO = await tracked({
            try await ScienceFFI.call("science.clear_identity", ["dataDir": dataDir, "kind": kind])
        }) {
            noticeText = "Cleared local credential for \(updated.label)."
            await syncAndLoad()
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
            noticeText = "Prepared ‘\(op.summary)’ — open Setup, Keys & Activity to approve."
            await syncAndLoad()
        }
    }

    func proposeRoleChange(memberID: String, role: String) async {
        let trimmed = memberID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let args: [String: Any] = [
            "dataDir": dataDir, "labId": selectedLabID,
            "memberId": trimmed, "role": role,
        ]
        if let op: ScienceOperationDTO = await tracked({
            try await ScienceFFI.call("molecule.propose_role_change", args)
        }) {
            noticeText = "Prepared role request ‘\(op.summary)’ — open Setup, Keys & Activity to approve."
            await syncAndLoad()
        }
    }

    func approveOperation(_ op: ScienceOperationDTO) async {
        guard await authenticateOwner(reason: "Approve \(op.summary) (sha256:\(op.payloadSha256.prefix(12)))") else {
            return
        }
        let args: [String: Any] = [
            "dataDir": dataDir, "opId": op.opId,
            "expectedPayloadSha256": op.payloadSha256, "humanConfirmed": true,
        ]
        if let updated: ScienceOperationDTO = await tracked({
            try await ScienceFFI.call("science.approve_op", args)
        }) {
            noticeText = "Approved ‘\(updated.summary)’."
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

    func openScienceTemplate(templateID: String, onOpenNotebook: @MainActor (String) -> Void) async {
        struct NBRes: Decodable, Sendable { let documentId: String }
        if let doc: NBRes = await tracked({
            try await ScienceFFI.call("notebooks.create_from_template", ["dataDir": dataDir, "templateId": templateID])
        }) {
            onOpenNotebook(doc.documentId)
        }
    }

    func openBioEmu2Notebook(pdbURL: URL? = nil, summary: String? = nil, onOpenNotebook: @MainActor (String) -> Void) async {
        struct Created: Decodable, Sendable { let documentId: String }
        var args: [String: Any] = ["dataDir": dataDir]
        if let pdbURL {
            args["title"] = "BioEmu2-MLX: \(pdbURL.lastPathComponent)"
            args["pdbPath"] = pdbURL.path
            args["pdbLabel"] = summary ?? pdbURL.lastPathComponent
        }
        if let created: Created = await tracked({
            try await ScienceFFI.call("notebooks.create_bioemu2_analysis", args)
        }) {
            if let pdbURL {
                noticeText = "Opened BioEmu2-MLX notebook with read-only grant to \(pdbURL.lastPathComponent)."
            }
            onOpenNotebook(created.documentId)
        }
    }
}
