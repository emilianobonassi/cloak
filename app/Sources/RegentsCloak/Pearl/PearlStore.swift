import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import CloakSupervisor
import CryptoKit
import Foundation
import ImageIO
import Observation
import UniformTypeIdentifiers

@MainActor @Observable
final class PearlStore {
    static let supportedCodingAgents: [(id: String, name: String, summary: String)] = [
        ("claude-code", "Claude Code", "Anthropic CLI routed via Cloak localhost pass"),
        ("codex", "Codex CLI", "OpenAI CLI routed via Cloak Door"),
        ("hermes", "Hermes Agent", "Personal agent routed via Cloak Door"),
        ("grok-build", "Cursor / Grok Build", "Editor agent routed via Cloak Door"),
        ("opencode", "OpenCode", "OpenAI-compatible localhost coding agent"),
        ("aider", "Aider", "Terminal pair programmer over 127.0.0.1"),
        ("continue", "Continue", "IDE assistant routed via Cloak Door"),
        ("cline", "Cline", "Autonomous editor agent with local approval"),
    ]

    var profile = PearlConnectionProfileDTO()
    var residencyDraft: PearlResidency = .global
    var customBaseURLDraft = ""
    var hasAPIKey = false
    var keyDraft = ""
    var replacingKey = false
    var savingKey = false
    var limitsDirty = false
    var approvingToolID: UUID?
    var connectionState: PearlConnectionState = .unconfigured
    var catalogState: PearlCatalogState = .idle
    var streamState: PearlStreamState = .idle
    var receipts: [PearlUsageReceiptDTO] = []
    var dailySpend = PearlDailySpendLedgerDTO()
    var inFlightReservedMicroUSD: UInt64 = 0
    var sessionSpentMicroUSD: UInt64 = 0
    var toolApprovals: [PearlToolApprovalItem] = []
    var lastValidation: PearlSchemaValidationResultDTO?
    var lastEgressPreview: PearlEgressPreviewDTO?
    var previewingEgress = false
    var quarantinedNotice: String?

    var searchQuery = ""
    var capabilityFilter: PearlCapability?
    var promptDraft = ""
    var systemPromptDraft = ""
    var outputMode: PearlOutputMode = .text
    var autoRepairValidatedJSON = true
    var samplingControls = PearlSamplingControls()
    var topKDraft = ""
    var minPDraft = ""
    var visionDataURIDraft = ""
    var visionAttachmentName: String?
    var visionDimensions: String?
    var visionByteCount: Int?
    var visionPreviewImage: NSImage?
    var dailyCapDraft = "25.00"
    var sessionCapDraft = "0.00"
    var perReqCapDraft = "2.00"
    var concurrencyDraft = 4
    var repairNotice: String?
    var jsonCandidateDraft = #"{"summary": "Ready", "confidence": 0.92}"#
    var jsonSchemaDraft =
        #"{"type":"object","required":["summary","confidence"],"properties":{"#
        + #""summary":{"type":"string","minLength":1},"#
        + #""confidence":{"type":"number","minimum":0,"maximum":1}},"additionalProperties":false}"#
    var toolNameDraft = "write_file"
    var toolArgsDraft = #"{"path":"notes.md","content":"Draft output"}"#

    var wiredAgents: Set<String> = []
    var detectedAgents: Set<String> = []
    var wiringBusyID: String?
    var statusNotice: String?
    var errorNotice: String?

    @ObservationIgnored private var generations = PearlGenerationTracker()
    @ObservationIgnored private var activeSendTask: Task<Void, Never>?
    @ObservationIgnored private var hasLoadedInitial = false
    @ObservationIgnored private var visionAttachmentGen: UInt64 = 0
    @ObservationIgnored private var previewGen: UInt64 = 0

    private var dataDir: String { Launch.layout.support.path }
    var effectiveModels: [PearlModelRecordDTO] { catalogState.snapshot?.models ?? [] }
    var selectedModelRecord: PearlModelRecordDTO? {
        guard let mid = profile.selectedModelId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !mid.isEmpty else { return nil }
        return effectiveModels.first { $0.id == mid }
    }
    var settledTodayMicroUSD: UInt64 {
        PearlFormatting.effectiveDailySpentMicroUSD(ledger: dailySpend, receipts: receipts, inFlightReserved: 0)
    }
    var spentTodayMicroUSD: UInt64 {
        PearlFormatting.effectiveDailySpentMicroUSD(
            ledger: dailySpend, receipts: receipts, inFlightReserved: inFlightReservedMicroUSD
        )
    }
    var telemetrySummary: PearlTelemetrySummaryDTO {
        PearlFormatting.summarizeTelemetry(receipts: receipts, customBaseURL: profile.customBaseUrl)
    }

    private static func elapsedMs(since started: ContinuousClock.Instant) -> Int {
        let d = started.duration(to: .now)
        return max(1, Int(d.components.seconds * 1000 + d.components.attoseconds / 1_000_000_000_000_000))
    }

    private func clearNotices() {
        errorNotice = nil
        statusNotice = nil
    }

    private func cloudBlock(for settings: AppSettings) -> (code: String, message: String)? {
        if settings.offlineSessionEnforced {
            return ("offline_session_enforced", "Strict Offline Session is active — Pearl cloud requests are paused.")
        }
        if !settings.effectiveSecurityProfile.allowsTokenInference {
            return ("pearl_profile_blocked", settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"))
        }
        return nil
    }

    private func invokeDirFFI<R: Decodable & Sendable>(_ op: String) async throws -> R {
        try await CloakFFI.invokeDetached(op, params: CloakFFIDataDirParams(dataDir: dataDir))
    }

    private func applySpend(_ s: PearlSpendSummaryDTO) {
        dailySpend = s.dailySpend
        inFlightReservedMicroUSD = s.inFlightReservedMicroUsd
        sessionSpentMicroUSD = s.sessionEffectiveMicroUsd ?? 0
    }

    func loadInitial(settings: AppSettings) async {
        do {
            let state: PearlPersistedStateDTO = try await invokeDirFFI("pearl.load_state")
            profile = state.profile
            hasLoadedInitial = true
            syncResidencyDraftFromProfile()
            syncCapDraftsFromProfile()
            receipts = state.recentReceipts
            dailySpend = state.dailySpend ?? PearlDailySpendLedgerDTO()
            quarantinedNotice = state.quarantinedCorruptPath.map { "Previous Pearl state was corrupt and quarantined to \($0)." }
            if let cached = state.cachedCatalog { catalogState = .loaded(cached) }
            syncSettingsFromProfile(settings)
        } catch {
            errorNotice = error.localizedDescription
        }
        await refreshSpendSummary()
        await refreshKeyStatus(settings: settings)
        await refreshWiringStatuses()
    }

    func teardownIfBlocked(settings: AppSettings) {
        guard let block = cloudBlock(for: settings) else { return }
        invalidateInFlightWork()
        connectionState = .profileBlocked(block.message)
        if case .streaming(let c, let r, _) = streamState {
            streamState = .clientStopped(content: c, reasoning: r)
        } else if case .preparing = streamState {
            streamState = .failed(code: block.code, message: block.message, preCharge: true)
        }
    }

    func handlePolicyChange(settings: AppSettings) async {
        if !hasLoadedInitial { await loadInitial(settings: settings) }
        teardownIfBlocked(settings: settings)
        await refreshKeyStatus(settings: settings)
        await refreshSpendSummary()
    }

    static func syncViaTor(_ viaTor: Bool) {
        let dir = Launch.layout.support.path
        Task.detached(priority: .utility) {
            if let raw = try? JSONSerialization.data(withJSONObject: ["dataDir": dir, "viaTor": viaTor]),
               let json = String(data: raw, encoding: .utf8) {
                _ = try? CloakFFI.invokeRawJSONData("pearl.set_via_tor", rawParamsJSON: json)
            }
        }
    }

    private struct ParseModelsParams: Encodable, Sendable {
        let dataDir, bodyBase64, endpointOrigin, keyFingerprint: String
        let residency: PearlResidency
        let expectedCustomBaseUrl, currentKeyFingerprint: String?
    }

    static func commitCatalogSnapshot(
        rawModelsData: Data, residency: PearlResidency, endpointOrigin: String,
        customBaseURL: String?, expectedKeyFingerprint: String
    ) {
        guard !expectedKeyFingerprint.isEmpty else { return }
        let dir = Launch.layout.support.path
        let b64 = rawModelsData.base64EncodedString()
        Task.detached(priority: .utility) {
            let liveFP = Self.currentKeyFingerprint()
            guard !liveFP.isEmpty, liveFP == expectedKeyFingerprint else { return }
            let p = ParseModelsParams(
                dataDir: dir, bodyBase64: b64, endpointOrigin: endpointOrigin, keyFingerprint: expectedKeyFingerprint,
                residency: residency, expectedCustomBaseUrl: customBaseURL, currentKeyFingerprint: liveFP
            )
            let _: PearlCatalogSnapshotDTO? = try? await CloakFFI.invokeDetached("pearl.parse_models", params: p)
        }
    }

    func syncExternalTorChange(_ viaTor: Bool) {
        if hasLoadedInitial && profile.viaTor != viaTor { profile.viaTor = viaTor }
    }
    func beginReplaceKey() {
        replacingKey = true
        clearNotices()
    }
    func cancelReplaceKey() {
        replacingKey = false
        keyDraft = ""
    }
    func cancelResidencyDraft() {
        syncResidencyDraftFromProfile()
        errorNotice = nil
    }

    func refreshSpendSummary() async {
        if let s: PearlSpendSummaryDTO = try? await invokeDirFFI("pearl.spend_summary") { applySpend(s) }
    }

    func resetSessionSpend() async {
        clearNotices()
        do {
            applySpend(try await invokeDirFFI("pearl.reset_session_spend"))
            statusNotice = "Reset Pearl session spend to $0.00 (daily total preserved)."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func previewEgress(settings: AppSettings) async {
        guard !previewingEgress else { return }
        previewGen &+= 1
        let myGen = previewGen
        previewingEgress = true
        errorNotice = nil
        defer { previewingEgress = false }
        let pol = settings.doorPrivacyPolicy
        let prompt = promptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            let res: PearlEgressPreviewDTO = try await invokeRawFFI("pearl.preview_egress", payload: [
                "dataDir": dataDir, "modelId": profile.selectedModelId ?? "",
                "systemPrompt": systemPromptDraft, "userPrompt": prompt.isEmpty ? "Preview prompt check" : promptDraft,
                "blockSecrets": pol.blockSecrets, "maskEntities": pol.maskEntities, "privateTerms": pol.privateTerms,
            ])
            if previewGen == myGen { lastEgressPreview = res }
        } catch {
            if previewGen == myGen { errorNotice = error.localizedDescription }
        }
    }

    private func syncResidencyDraftFromProfile() {
        residencyDraft = profile.residency
        customBaseURLDraft = profile.customBaseUrl ?? ""
    }

    private func invalidateInFlightWork() {
        generations.invalidateAll()
        previewGen &+= 1
        lastEgressPreview = nil
        activeSendTask?.cancel()
        activeSendTask = nil
    }

    func refreshKeyStatus(settings: AppSettings) async {
        do {
            hasAPIKey = try await ProviderKeychain.pearl.has()
        } catch {
            hasAPIKey = false
            errorNotice = "Could not read Pearl API key status from Keychain."
        }
        if let block = cloudBlock(for: settings) {
            connectionState = .profileBlocked(block.message)
        } else if !hasAPIKey {
            connectionState = .unconfigured
        } else if connectionState == .unconfigured || {
            if case .profileBlocked = connectionState { return true }
            return false
        }() {
            connectionState = catalogState.snapshot.map {
                .connected(modelCount: $0.models.count, latencyMs: 1, host: $0.endpointOrigin)
            } ?? .keySaved
        }
    }

    func saveAPIKey(settings: AppSettings) async {
        let trimmed = keyDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !savingKey else { return }
        invalidateInFlightWork()
        var saved = false
        await mutateKeychain {
            try await ProviderKeychain.pearl.store(trimmed)
            let _: PearlPersistedStateDTO? = try? await invokeDirFFI("pearl.clear_catalog")
            keyDraft = ""
            replacingKey = false
            hasAPIKey = true
            connectionState = .keySaved
            catalogState = .idle
            statusNotice = "Saved Pearl API key in macOS Keychain."
            saved = true
        }
        if saved { await testConnectionAndRefreshCatalog(settings: settings) }
    }

    func removeAPIKey(settings: AppSettings) async {
        guard !savingKey else { return }
        invalidateInFlightWork()
        await mutateKeychain {
            try await ProviderKeychain.pearl.remove()
            let _: PearlPersistedStateDTO? = try? await invokeDirFFI("pearl.clear_catalog")
            hasAPIKey = false
            replacingKey = false
            keyDraft = ""
            connectionState = .unconfigured
            catalogState = .idle
            streamState = .idle
            statusNotice = "Removed Pearl API key from macOS Keychain."
        }
    }

    private func mutateKeychain(_ work: () async throws -> Void) async {
        savingKey = true
        clearNotices()
        defer { savingKey = false }
        do {
            try await work()
            AppDelegate.current?.door.invalidateModelsCache(route: .pearl)
        } catch {
            errorNotice = "Pearl Keychain operation failed."
        }
    }

    private func updateProfile(settings: AppSettings, _ mutate: (inout PearlConnectionProfileDTO) -> Void) async {
        var next = profile
        mutate(&next)
        await persistProfile(next, settings: settings)
    }

    func handleResidencyDraftChange(_ next: PearlResidency, settings: AppSettings) async {
        residencyDraft = next
        clearNotices()
        if next == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty && PearlFormatting.validateCustomHTTPSURL(trimmed) == nil {
                await applyResidencyDraft(settings: settings)
            }
            return
        }
        await updateProfile(settings: settings) { $0.residency = next }
    }

    func applyResidencyDraft(settings: AppSettings) async {
        clearNotices()
        if residencyDraft == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if let err = PearlFormatting.validateCustomHTTPSURL(trimmed) {
                errorNotice = err
                return
            }
            await updateProfile(settings: settings) {
                $0.residency = .enterpriseCustom
                $0.customBaseUrl = trimmed
            }
            return
        }
        await updateProfile(settings: settings) { $0.residency = residencyDraft }
    }

    func setStorePrompts(_ next: PearlStorePromptsPosture, settings: AppSettings) async {
        if next != profile.storePrompts { await updateProfile(settings: settings) { $0.storePrompts = next } }
    }

    func setViaTor(_ next: Bool, settings: AppSettings) async {
        if next != profile.viaTor { await updateProfile(settings: settings) { $0.viaTor = next } }
    }

    func saveProfile(settings: AppSettings) async { await persistProfile(profile, settings: settings) }

    private func persistProfile(_ candidate: PearlConnectionProfileDTO, settings: AppSettings) async {
        clearNotices()
        if candidate.residency == .enterpriseCustom,
           let err = PearlFormatting.validateCustomHTTPSURL(candidate.customBaseUrl ?? "") {
            errorNotice = err
            return
        }
        let endpointChanged = candidate.residency != profile.residency || candidate.customBaseUrl != profile.customBaseUrl
        if endpointChanged { invalidateInFlightWork() }
        struct P: Encodable, Sendable {
            let dataDir: String
            let profile: PearlConnectionProfileDTO
        }
        do {
            let updated: PearlPersistedStateDTO = try await CloakFFI.invokeDetached(
                "pearl.save_profile", params: P(dataDir: dataDir, profile: candidate)
            )
            profile = updated.profile
            syncResidencyDraftFromProfile()
            if !limitsDirty { syncCapDraftsFromProfile() }
            if let ds = updated.dailySpend { dailySpend = ds }
            if updated.cachedCatalog == nil {
                catalogState = .idle
                if endpointChanged { connectionState = hasAPIKey ? .keySaved : .unconfigured }
            }
            syncSettingsFromProfile(settings)
            AppDelegate.current?.door.invalidateModelsCache(route: .pearl)
            AppDelegate.current?.turnDoor()
            statusNotice = "Saved Pearl residency & policy (\(profile.residency.shortBadge))."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func selectModel(_ modelID: String, settings: AppSettings) async {
        settings.setCompatModel(modelID, for: .pearl)
        if let rec = effectiveModels.first(where: { $0.id == modelID }) {
            if !rec.supportsTopK {
                topKDraft = ""
                samplingControls.topK = nil
            }
            if !rec.supportsMinP {
                minPDraft = ""
                samplingControls.minP = nil
            }
            if !rec.supportsReasoning { samplingControls.reasoningEffort = .defaultEffort }
        }
        await updateProfile(settings: settings) { $0.selectedModelId = modelID }
    }

    func saveSpendAndConcurrencyPolicy(settings: AppSettings) async {
        errorNotice = nil
        guard let daily = PearlFormatting.parseUSDToMicroUSD(dailyCapDraft),
              let session = PearlFormatting.parseUSDToMicroUSD(sessionCapDraft),
              let perReq = PearlFormatting.parseUSDToMicroUSD(perReqCapDraft) else {
            errorNotice = "Spend caps must be valid non-negative USD amounts (use 0 to disable)."
            return
        }
        limitsDirty = false
        await updateProfile(settings: settings) {
            $0.dailySpendCapMicroUsd = daily
            $0.sessionSpendCapMicroUsd = session
            $0.perRequestCapMicroUsd = perReq
            $0.maxConcurrency = UInt8(min(16, max(1, concurrencyDraft)))
        }
    }

    func clearReceipts() async {
        clearNotices()
        struct Out: Decodable, Sendable {
            let removedCount: Int
            let dailySpend: PearlDailySpendLedgerDTO?
        }
        do {
            let res: Out = try await invokeDirFFI("pearl.clear_receipts")
            receipts = []
            if let ds = res.dailySpend { dailySpend = ds }
            let cnt = PearlFormatting.formatCount(res.removedCount, singular: "receipt", plural: "receipts")
            statusNotice = "Cleared \(cnt) (today’s spend total preserved)."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func exportReceiptsJSON() {
        clearNotices()
        let panel = NSSavePanel()
        panel.title = "Export Redacted Pearl Audit Receipts"
        panel.nameFieldStringValue = "cloak-pearl-receipts.json"
        panel.allowedContentTypes = [.json]
        panel.canCreateDirectories = true
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let enc = JSONEncoder()
            enc.outputFormatting = [.prettyPrinted, .sortedKeys]
            enc.dateEncodingStrategy = .iso8601
            try enc.encode(receipts).write(to: url, options: .atomic)
            let cnt = PearlFormatting.formatCount(receipts.count, singular: "redacted receipt", plural: "redacted receipts")
            statusNotice = "Exported \(cnt) to \(url.lastPathComponent)."
        } catch {
            errorNotice = "Could not export receipts: \(error.localizedDescription)"
        }
    }

    func pickVisionImage() {
        let panel = NSOpenPanel()
        panel.title = "Attach Image for Pearl Vision"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.png, .jpeg, .webP, .gif, .heic, .tiff]
        if panel.runModal() == .OK, let url = panel.url { attachVisionImage(from: url) }
    }

    func pasteVisionImage() {
        errorNotice = nil
        let pb = NSPasteboard.general
        if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
           let first = urls.first(where: { LocalAttachment.imageExtensions.contains($0.pathExtension.lowercased()) }) {
            attachVisionImage(from: first)
            return
        }
        if let img = NSImage(pasteboard: pb) {
            attachVisionImage(nsImage: img, name: "Clipboard image")
            return
        }
        errorNotice = "Clipboard does not contain an image."
    }

    private nonisolated static func encodeCGImage(_ cg: CGImage) -> (String, String, Int, Data)? {
        guard let out = LocalAttachment.encodeImageForVision(cg) else { return nil }
        return ("data:\(out.mimeType);base64,\(out.data.base64EncodedString())", "\(cg.width)×\(cg.height)", out.data.count, out.data)
    }

    func attachVisionImage(from url: URL) {
        clearNotices()
        visionAttachmentGen &+= 1
        let myGen = visionAttachmentGen
        let name = url.lastPathComponent
        Task {
            let encoded = await Task.detached(priority: .userInitiated) { () -> (String, String, Int, Data)? in
                let accessed = url.startAccessingSecurityScopedResource()
                defer { if accessed { url.stopAccessingSecurityScopedResource() } }
                guard let src = CGImageSourceCreateWithURL(url as CFURL, nil),
                      let cg = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return nil }
                return Self.encodeCGImage(cg)
            }.value
            guard self.visionAttachmentGen == myGen else { return }
            guard let encoded else {
                self.errorNotice = "Could not encode '\(name)' within Pearl's 1.5 MiB inline vision limit."
                return
            }
            self.applyVisionAttachment(uri: encoded.0, name: name, dims: encoded.1, bytes: encoded.2, preview: encoded.3)
        }
    }

    func attachVisionImage(nsImage: NSImage, name: String) {
        clearNotices()
        visionAttachmentGen &+= 1
        var rect = CGRect(origin: .zero, size: nsImage.size)
        guard let cg = nsImage.cgImage(forProposedRect: &rect, context: nil, hints: nil),
              let encoded = Self.encodeCGImage(cg) else {
            errorNotice = "Could not encode pasted image within Pearl's 1.5 MiB inline vision limit."
            return
        }
        applyVisionAttachment(uri: encoded.0, name: name, dims: encoded.1, bytes: encoded.2, preview: encoded.3)
    }

    private func applyVisionAttachment(uri: String, name: String, dims: String, bytes: Int, preview: Data) {
        visionDataURIDraft = uri
        visionAttachmentName = name
        visionDimensions = dims
        visionByteCount = bytes
        visionPreviewImage = NSImage(data: preview)
        statusNotice = "Attached \(name) (\(dims), inline base64)."
    }

    func clearVisionAttachment() {
        visionAttachmentGen &+= 1
        visionDataURIDraft = ""
        visionAttachmentName = nil
        visionDimensions = nil
        visionByteCount = nil
        visionPreviewImage = nil
    }

    func testConnectionAndRefreshCatalog(settings: AppSettings) async {
        clearNotices()
        if let block = cloudBlock(for: settings) {
            connectionState = .profileBlocked(block.message)
            return
        }
        guard hasAPIKey else {
            connectionState = .unconfigured
            return
        }
        if residencyDraft == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if let err = PearlFormatting.validateCustomHTTPSURL(trimmed) {
                errorNotice = err
                return
            }
            if profile.residency != .enterpriseCustom || profile.customBaseUrl != trimmed {
                errorNotice = "Click Apply to activate your Enterprise Custom HTTPS endpoint first."
                return
            }
        }
        if profile.residency == .enterpriseCustom,
           let err = PearlFormatting.validateCustomHTTPSURL(profile.customBaseUrl ?? "") {
            connectionState = .residencyBlocked(err)
            return
        }
        let (myProbe, myCatalog) = generations.beginProbe()
        connectionState = .probing(generation: myProbe)
        catalogState = .loading(generation: myCatalog)
        let started = ContinuousClock.now
        let residency = profile.residency
        let expectedCustom = profile.customBaseUrl
        let origin = URL(string: profile.resolvedEndpointDisplay)?.host() ?? profile.resolvedEndpointDisplay
        let initialKeyFP = Self.currentKeyFingerprint()
        do {
            let raw = try await AppDelegate.compatDoorHTTP(route: .pearl, suffix: "/models", method: "GET", body: nil)
            guard generations.isCurrentProbe(myProbe) else { return }
            let ms = Self.elapsedMs(since: started)
            let currentKeyFP = Self.currentKeyFingerprint()
            guard currentKeyFP == initialKeyFP, profile.residency == residency, profile.customBaseUrl == expectedCustom else { return }
            let snap: PearlCatalogSnapshotDTO = try await CloakFFI.invokeDetached(
                "pearl.parse_models",
                params: ParseModelsParams(
                    dataDir: dataDir, bodyBase64: raw.base64EncodedString(), endpointOrigin: origin,
                    keyFingerprint: initialKeyFP, residency: residency,
                    expectedCustomBaseUrl: expectedCustom, currentKeyFingerprint: currentKeyFP
                )
            )
            guard generations.isCurrentCatalog(myCatalog) else { return }
            observeFreshness(raw: raw, models: snap.models)
            catalogState = .loaded(snap)
            connectionState = .connected(modelCount: snap.models.count, latencyMs: ms, host: snap.endpointOrigin)
            if let selected = profile.selectedModelId, !snap.models.contains(where: { $0.id == selected }) {
                statusNotice = "Previously selected model '\(selected)' is no longer in Pearl's live catalog."
            }
        } catch let f as CloakFFIError where f.code == "pearl_stale_catalog" {
            return
        } catch let f as CloakDoor.Failure {
            guard generations.isCurrentProbe(myProbe) else { return }
            applyConnectionFailure(code: f.code, status: f.status, message: f.message, markCatalogStale: true)
        } catch {
            guard generations.isCurrentProbe(myProbe) else { return }
            connectionState = .networkError(error.localizedDescription)
            catalogState = catalogState.snapshot.map { .stale($0, reason: error.localizedDescription) }
                ?? .failed(error.localizedDescription)
        }
    }

    private func observeFreshness(raw: Data, models: [PearlModelRecordDTO]) {
        var rawCreated: [String: Date] = [:]
        if let root = try? JSONSerialization.jsonObject(with: raw),
           let arr = ((root as? [String: Any])?["data"] as? [[String: Any]]) ?? (root as? [[String: Any]]) {
            for obj in arr {
                if let id = obj["id"] as? String,
                   let ts = CloudModelFreshness.parseTimestamp(obj["created"] ?? obj["created_at"]) {
                    rawCreated[id] = ts
                }
            }
        }
        CloudModelFreshnessStore.shared.observe(
            provider: "pearl", items: models.map { CloudModelFreshness.Item(id: $0.id, createdAt: rawCreated[$0.id]) }
        )
    }

    nonisolated static func currentKeyFingerprint() -> String {
        (try? ProviderKeychain.pearl.key()).map { key in
            Data(SHA256.hash(data: Data(key.trimmingCharacters(in: .whitespacesAndNewlines).utf8)))
                .prefix(6).map { String(format: "%02x", $0) }.joined()
        } ?? ""
    }

    private func failPreCharge(_ code: String, _ message: String) {
        streamState = .failed(code: code, message: message, preCharge: true)
    }

    func sendPrompt(settings: AppSettings) async {
        errorNotice = nil
        repairNotice = nil
        let prompt = promptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty else { return }
        if let block = cloudBlock(for: settings) { return failPreCharge(block.code, block.message) }
        guard hasAPIKey else { return failPreCharge("pearl_not_configured", "Save a Pearl API key first.") }
        guard let modelRecord = selectedModelRecord else {
            return failPreCharge("pearl_model_not_found", "Select an available model from Pearl's live GET /models catalog first.")
        }
        let trimmedVision = visionDataURIDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if let err = PearlFormatting.validateInlineVisionDataURI(trimmedVision) { return failPreCharge("pearl_bad_request", err) }
        guard let controls = parseSamplingControlsOrFail() else { return }
        if let err = PearlFormatting.validateRequestCapabilities(
            model: modelRecord, hasVisionImage: !trimmedVision.isEmpty, controls: controls
        ) {
            return failPreCharge("pearl_unsupported_control", err)
        }
        let activeMode = outputMode
        let schema = jsonSchemaDraft
        if activeMode == .validatedJson, Self.parseSchemaObject(schema) == nil {
            return failPreCharge("pearl_schema_invalid", "JSON Schema must be a valid JSON object before sending.")
        }
        let sys = systemPromptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let modeHint: String? = switch activeMode {
        case .validatedJson: "Respond ONLY with a single valid JSON object matching this schema:\n\(schema)"
        case .jsonObject: "Respond ONLY with a single valid JSON object."
        case .text: nil
        }
        let effectiveSys = [sys.isEmpty ? nil : sys, modeHint].compactMap { $0 }.joined(separator: "\n\n")
        let policy = settings.doorPrivacyPolicy
        let neural: NeuralSpanDetector? = policy.neuralPII ? NeuralPIIManager.shared.detector : nil
        let protected: (data: Data, map: RedactionMap, maskedCount: Int)
        do {
            protected = try PrivacyShield.protectChatMessages(
                modelID: modelRecord.id, systemPrompt: effectiveSys, userPrompt: prompt,
                visionDataURI: trimmedVision.isEmpty ? nil : trimmedVision, stream: true,
                extraParams: Self.buildExtraParams(controls: controls, outputMode: activeMode),
                policy: policy, neuralDetector: neural
            )
        } catch {
            return failPreCharge(error.code, error.message)
        }
        let estPrompt = max(1, (prompt.utf8.count + effectiveSys.utf8.count + 3) / 4)
        let estMicro = estimateMicroUSD(modelID: modelRecord.id, prompt: estPrompt, completion: 1_024) ?? 50_000

        activeSendTask?.cancel()
        let myGen = generations.beginSend()
        streamState = .preparing
        lastValidation = nil

        guard let handle = await reserveForTurn(estimatedMicroUSD: estMicro, gen: myGen, isRepair: false) else { return }
        guard generations.isCurrentSend(myGen), cloudBlock(for: settings) == nil else {
            await finishTurnSettlement(handle: handle, receipt: nil, sentToUpstream: false)
            return
        }
        let ctx = SendTurnContext(
            modelID: modelRecord.id,
            host: URL(string: profile.resolvedEndpointDisplay)?.host() ?? profile.resolvedEndpointDisplay,
            effectiveSys: effectiveSys, userPrompt: prompt, schemaText: schema,
            residency: profile.residency, posture: profile.storePrompts,
            viaTor: profile.viaTor, autoRepair: autoRepairValidatedJSON,
            maskedCount: protected.maskedCount, controls: controls, outputMode: activeMode,
            privacyPolicy: policy, neuralDetector: neural, gen: myGen
        )
        activeSendTask = Task { [weak self] in
            defer { if let self, self.generations.isCurrentSend(myGen) { self.activeSendTask = nil } }
            guard let self else {
                _ = await handle.settle(receipt: nil, sentToUpstream: false)
                return
            }
            await self.executeReservedTurn(
                reqData: protected.data, redactionMap: protected.map, ctx: ctx, handle: handle, isRepair: false
            )
        }
    }

    private func reserveForTurn(estimatedMicroUSD: UInt64, gen: UInt64, isRepair: Bool) async -> PearlReservationHandle? {
        do {
            let (handle, res) = try await PearlReservationHandle.reserve(dataDir: dataDir, estimatedMicroUSD: estimatedMicroUSD)
            inFlightReservedMicroUSD = res.inFlightReservedMicroUsd
            return handle
        } catch {
            let ffi = error as? CloakFFIError
            let code = ffi?.code ?? "pearl_spend_cap_exceeded"
            let msg = ffi?.message ?? error.localizedDescription
            guard generations.isCurrentSend(gen) else { return nil }
            if isRepair {
                repairNotice = "Auto-repair skipped (\(code == "pearl_concurrency_limit" ? "concurrency limit" : "spend cap")): \(msg)"
            } else {
                failPreCharge(code, msg)
            }
            return nil
        }
    }

    @discardableResult
    private func executeReservedTurn(
        reqData: Data, redactionMap: RedactionMap, ctx: SendTurnContext,
        handle: PearlReservationHandle, isRepair: Bool
    ) async -> Bool {
        let started = ContinuousClock.now
        let outcome = await runStreamingTurn(reqData: reqData, redactionMap: redactionMap, gen: ctx.gen, handle: handle)
        let ms = UInt64(Self.elapsedMs(since: started))
        let isCurrent = generations.isCurrentSend(ctx.gen)
        switch outcome {
        case .completed(let r):
            let sum = isRepair
                ? "1-step JSON repair via Pearl \(ctx.residency.shortBadge)"
                : "Completed via Pearl \(ctx.residency.shortBadge) (\(ctx.outputMode.title))"
            let receipt = makeTurnReceipt(r, ctx: ctx, status: "completed", latencyMs: ms, summary: sum)
            await finishTurnSettlement(handle: handle, receipt: receipt, sentToUpstream: true)
            guard isCurrent && generations.isCurrentSend(ctx.gen) else { return true }
            if ctx.outputMode == .validatedJson {
                let cand = PearlFormatting.extractJSONCandidate(from: r.content)
                jsonCandidateDraft = cand
                let val = await runLocalSchemaValidation(candidate: cand, schemaJSON: ctx.schemaText)
                guard generations.isCurrentSend(ctx.gen) else { return true }
                lastValidation = val
                if isRepair {
                    repairNotice = val.valid
                        ? "Validated by Cloak · 1-step repair succeeded."
                        : "Validated by Cloak · still invalid after 1 bounded repair turn."
                } else if !val.valid && ctx.autoRepair,
                          await attemptBoundedJSONRepair(ctx: ctx, priorOutput: r.content, errors: val.errors) {
                    return true
                }
            }
            streamState = .completed(
                content: r.content, reasoning: r.reasoning,
                promptTokens: r.promptTokens, completionTokens: r.completionTokens, cachedTokens: r.cachedTokens
            )
            return true
        case .partial(let r, let reason):
            let sum = isRepair
                ? "Partial 1-step JSON repair via Pearl \(ctx.residency.shortBadge)"
                : "Partial stream via Pearl \(ctx.residency.shortBadge): \(reason)"
            let receipt = makeTurnReceipt(r, ctx: ctx, status: "partial_stream", partial: true, latencyMs: ms, summary: sum)
            await finishTurnSettlement(handle: handle, receipt: receipt, sentToUpstream: true)
            guard isCurrent && generations.isCurrentSend(ctx.gen) else { return true }
            streamState = .partialStream(
                content: r.content, reasoning: r.reasoning, reason: isRepair ? "Repair partial: \(reason)" : reason
            )
            if isRepair { repairNotice = "1-step repair ended as partial stream (not replayed)." }
            return true
        case .stopped(let r, let dispatched):
            let sum = isRepair
                ? "Stopped 1-step JSON repair via Pearl \(ctx.residency.shortBadge)"
                : "Client stream stopped via Pearl \(ctx.residency.shortBadge)"
            let used = dispatched || !r.content.isEmpty || !r.reasoning.isEmpty || r.requestID != nil
            let rec = used ? makeTurnReceipt(r, ctx: ctx, status: "client_stopped", stopped: true, latencyMs: ms, summary: sum) : nil
            await finishTurnSettlement(handle: handle, receipt: rec, sentToUpstream: used)
            if isCurrent && generations.isCurrentSend(ctx.gen) {
                streamState = .clientStopped(content: r.content, reasoning: r.reasoning)
                if isRepair { repairNotice = "1-step repair cancelled by user." }
            }
            return true
        case .failed(let code, let status, let msg, let preCharge):
            await finishTurnSettlement(handle: handle, receipt: nil, sentToUpstream: !preCharge)
            guard isCurrent && generations.isCurrentSend(ctx.gen) else { return true }
            applyConnectionFailure(code: code, status: status, message: msg, markCatalogStale: false)
            if isRepair {
                repairNotice = "1-step repair failed: \(msg)"
                return false
            }
            streamState = .failed(code: code, message: msg, preCharge: preCharge)
            return true
        }
    }

    private struct SendTurnContext: Sendable {
        let modelID, host, effectiveSys, userPrompt, schemaText: String
        let residency: PearlResidency
        let posture: PearlStorePromptsPosture
        let viaTor, autoRepair: Bool
        let maskedCount: Int
        let controls: PearlSamplingControls
        let outputMode: PearlOutputMode
        let privacyPolicy: PrivacyShieldPolicy
        let neuralDetector: NeuralSpanDetector?
        let gen: UInt64
    }

    private struct StreamTurnResult: Sendable {
        let content, reasoning: String
        let requestID: String?
        let promptTokens, completionTokens, cachedTokens, reasoningTokens: Int?
        static let empty = StreamTurnResult(
            content: "", reasoning: "", requestID: nil,
            promptTokens: nil, completionTokens: nil, cachedTokens: nil, reasoningTokens: nil
        )
    }

    private enum StreamTurnOutcome: Sendable {
        case completed(StreamTurnResult)
        case partial(StreamTurnResult, reason: String)
        case stopped(StreamTurnResult, dispatched: Bool)
        case failed(code: String, status: Int, message: String, preCharge: Bool)
    }

    @MainActor
    private final class StreamAccumulator {
        var parser = PearlSSEParser()
        var contentUnscrubber, reasoningUnscrubber: StreamingUnscrubber
        var content = ""
        var reasoning = ""
        var emittedAnyToken = false
        var requestID, streamErrorMessage: String?
        var promptTokens, completionTokens, cachedTokens, reasoningTokens: Int?

        init(redactionMap: RedactionMap) {
            contentUnscrubber = StreamingUnscrubber(map: redactionMap)
            reasoningUnscrubber = StreamingUnscrubber(map: redactionMap)
        }

        func consume(line: String, store: PearlStore, gen: UInt64) {
            guard store.generations.isCurrentSend(gen) else { return }
            for ev in parser.pushLine(line) {
                switch ev {
                case .delta(let dc, let dr, let rid):
                    requestID = rid ?? requestID
                    emittedAnyToken = emittedAnyToken || !dc.isEmpty || !dr.isEmpty
                    content += contentUnscrubber.push(dc)
                    reasoning += reasoningUnscrubber.push(dr)
                    store.streamState = .streaming(content: content, reasoning: reasoning, emittedTokens: emittedAnyToken)
                case .usage(let pt, let ct, let cached, let rtok, let rid):
                    requestID = rid ?? requestID
                    promptTokens = pt ?? promptTokens
                    completionTokens = ct ?? completionTokens
                    cachedTokens = cached ?? cachedTokens
                    reasoningTokens = rtok ?? reasoningTokens
                case .done: break
                case .upstreamError(let msg): streamErrorMessage = msg
                }
            }
        }

        func flushAndSnapshot() -> StreamTurnResult {
            content += contentUnscrubber.finish()
            reasoning += reasoningUnscrubber.finish()
            return StreamTurnResult(
                content: content, reasoning: reasoning, requestID: requestID,
                promptTokens: promptTokens, completionTokens: completionTokens,
                cachedTokens: cachedTokens, reasoningTokens: reasoningTokens
            )
        }
    }

    private func retryOrFail(
        snap: StreamTurnResult, emitted: Bool, status: Int, code: String,
        retryAfter: Int?, message: String, preCharge: Bool, attempt: Int, mayHaveCharged: Bool
    ) async -> StreamTurnOutcome? {
        if emitted { return .partial(snap, reason: message) }
        if let ms = PearlRetryPolicy.retryDelayMs(
            status: status, code: code, retryAfterSecs: retryAfter, attempt: attempt, emittedAnyToken: false
        ) {
            if (try? await Task.sleep(for: .milliseconds(ms))) != nil { return nil }
            return .stopped(snap, dispatched: mayHaveCharged)
        }
        return .failed(code: code, status: status, message: message, preCharge: preCharge && !mayHaveCharged)
    }

    private func runStreamingTurn(
        reqData: Data, redactionMap: RedactionMap, gen: UInt64, handle: PearlReservationHandle
    ) async -> StreamTurnOutcome {
        var mayHaveCharged = false
        for attempt in 0...2 {
            if Task.isCancelled || !generations.isCurrentSend(gen) { return .stopped(.empty, dispatched: mayHaveCharged) }
            let acc = StreamAccumulator(redactionMap: redactionMap)
            let retryInfo: (Int, String, Int?, String, Bool)
            do {
                try await AppDelegate.compatDoorStream(
                    route: .pearl, suffix: "/chat/completions", body: reqData, onBeforeNetworkSend: { handle.markSent() }
                ) { @MainActor line in acc.consume(line: line, store: self, gen: gen) }
                let snap = acc.flushAndSnapshot()
                if Task.isCancelled || !generations.isCurrentSend(gen) { return .stopped(snap, dispatched: handle.wasSent) }
                if let errMsg = acc.streamErrorMessage {
                    mayHaveCharged = true
                    return acc.emittedAnyToken
                        ? .partial(snap, reason: errMsg)
                        : .failed(code: "pearl_upstream_error", status: 502, message: errMsg, preCharge: false)
                }
                if acc.parser.completedCleanly { return .completed(snap) }
                mayHaveCharged = true
                retryInfo = (503, "pearl_network_error", nil, "Pearl closed the stream before [DONE].", false)
            } catch is CancellationError {
                return .stopped(acc.flushAndSnapshot(), dispatched: mayHaveCharged || handle.wasSent)
            } catch let urlErr as URLError where urlErr.code == .cancelled {
                return .stopped(acc.flushAndSnapshot(), dispatched: mayHaveCharged || handle.wasSent)
            } catch let sf as CompatStreamFailure {
                let pre = Door.isDefinitePreChargeCode(sf.failure.code, status: sf.failure.status)
                if !pre { mayHaveCharged = true }
                retryInfo = (sf.failure.status, sf.failure.code, sf.retryAfterSecs, sf.failure.message, pre)
            } catch {
                mayHaveCharged = true
                retryInfo = (503, "pearl_network_error", nil, error.localizedDescription, false)
            }
            if let end = await retryOrFail(
                snap: acc.flushAndSnapshot(), emitted: acc.emittedAnyToken, status: retryInfo.0, code: retryInfo.1,
                retryAfter: retryInfo.2, message: retryInfo.3, preCharge: retryInfo.4, attempt: attempt,
                mayHaveCharged: mayHaveCharged
            ) { return end }
        }
        return .failed(code: "pearl_network_error", status: 503, message: "Pearl request failed after bounded retries.", preCharge: false)
    }

    private func makeTurnReceipt(
        _ r: StreamTurnResult, ctx: SendTurnContext, status: String,
        partial: Bool = false, stopped: Bool = false, latencyMs: UInt64? = nil, summary: String
    ) -> PearlUsageReceiptDTO {
        PearlUsageReceiptDTO(
            residency: ctx.residency, endpointHost: ctx.host, modelId: ctx.modelID, upstreamRequestId: r.requestID,
            promptTokens: r.promptTokens.map { UInt64(max(0, $0)) },
            completionTokens: r.completionTokens.map { UInt64(max(0, $0)) },
            cachedPromptTokens: r.cachedTokens.map { UInt64(max(0, $0)) },
            reasoningTokens: r.reasoningTokens.map { UInt64(max(0, $0)) },
            estimatedMicroUsd: estimateMicroUSD(modelID: ctx.modelID, prompt: r.promptTokens, completion: r.completionTokens),
            status: status, partialStream: partial, clientStopped: stopped,
            storePromptsPosture: ctx.posture, viaTor: ctx.viaTor, latencyMs: latencyMs,
            privacyMaskedCount: UInt32(min(ctx.maskedCount, Int(UInt32.max))), redactedSummary: summary
        )
    }

    @discardableResult
    private func finishTurnSettlement(
        handle: PearlReservationHandle, receipt: PearlUsageReceiptDTO?, sentToUpstream: Bool
    ) async -> PearlTurnSettlementDTO? {
        guard let res = await handle.settle(receipt: receipt, sentToUpstream: sentToUpstream) else { return nil }
        dailySpend = res.dailySpend
        inFlightReservedMicroUSD = res.inFlightReservedMicroUsd
        if !res.alreadySettled, sentToUpstream, var r = receipt {
            if r.estimatedMicroUsd == nil && res.chargedMicroUsd > 0 { r.estimatedMicroUsd = res.chargedMicroUsd }
            receipts.insert(r, at: 0)
            if receipts.count > 1_000 { receipts.removeLast(receipts.count - 1_000) }
        }
        await refreshSpendSummary()
        return res
    }

    private func attemptBoundedJSONRepair(
        ctx: SendTurnContext, priorOutput: String, errors: [PearlSchemaValidationErrorDTO]
    ) async -> Bool {
        if cloudBlock(for: AppSettings.standard) != nil {
            repairNotice = "Auto-repair skipped (Offline Session or Security Profile blocks Pearl)."
            return false
        }
        let estTokens = max(1, (priorOutput.utf8.count + ctx.schemaText.utf8.count + 200) / 4)
        let estMicro = estimateMicroUSD(modelID: ctx.modelID, prompt: estTokens, completion: 1_024) ?? 50_000
        let errSummary = errors.prefix(6).map { "\($0.path): \($0.message)" }.joined(separator: "; ")
        let repairMsgs: [[String: Any]] = [
            ["role": "assistant", "content": priorOutput],
            ["role": "user", "content": "Previous JSON failed schema validation: \(errSummary). Return ONLY valid JSON."],
        ]
        let protectedRepair: (data: Data, map: RedactionMap, maskedCount: Int)
        do {
            protectedRepair = try PrivacyShield.protectChatMessages(
                modelID: ctx.modelID, systemPrompt: ctx.effectiveSys, userPrompt: ctx.userPrompt,
                stream: true, extraMessages: repairMsgs,
                extraParams: Self.buildExtraParams(controls: ctx.controls, outputMode: ctx.outputMode),
                policy: ctx.privacyPolicy, neuralDetector: ctx.neuralDetector
            )
        } catch {
            repairNotice = "Auto-repair blocked by Privacy Shield: \(error.message)"
            return false
        }
        guard let repairHandle = await reserveForTurn(estimatedMicroUSD: estMicro, gen: ctx.gen, isRepair: true) else { return false }
        guard generations.isCurrentSend(ctx.gen), cloudBlock(for: AppSettings.standard) == nil else {
            await finishTurnSettlement(handle: repairHandle, receipt: nil, sentToUpstream: false)
            return true
        }
        repairNotice = "Schema mismatch detected — running 1 bounded repair turn…"
        return await executeReservedTurn(
            reqData: protectedRepair.data, redactionMap: protectedRepair.map, ctx: ctx, handle: repairHandle, isRepair: true
        )
    }

    private static func buildExtraParams(controls: PearlSamplingControls, outputMode: PearlOutputMode) -> [String: Any] {
        var extra = controls.extraRequestParameters()
        if outputMode.sendsJSONResponseFormat { extra["response_format"] = ["type": "json_object"] }
        return extra
    }

    private static func parseSchemaObject(_ raw: String) -> Any? {
        guard let data = raw.data(using: .utf8), let parsed = try? JSONSerialization.jsonObject(with: data),
              (parsed is [String: Any] || parsed is Bool) else { return nil }
        return parsed
    }

    private func parseSamplingControlsOrFail() -> PearlSamplingControls? {
        var controls = samplingControls
        let tk = topKDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if tk.isEmpty {
            controls.topK = nil
        } else if let val = Int(tk), (1...10_000).contains(val) {
            controls.topK = val
        } else {
            failPreCharge("pearl_bad_request", "top_k must be an integer between 1 and 10,000.")
            return nil
        }
        let mp = minPDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if mp.isEmpty {
            controls.minP = nil
        } else if let val = Double(mp), val.isFinite, val >= 0.0, val <= 1.0 {
            controls.minP = val
        } else {
            failPreCharge("pearl_bad_request", "min_p must be a number between 0.0 and 1.0.")
            return nil
        }
        samplingControls = controls
        return controls
    }

    private func runLocalSchemaValidation(candidate: String, schemaJSON: String) async -> PearlSchemaValidationResultDTO {
        guard let schemaObj = Self.parseSchemaObject(schemaJSON) else {
            return PearlSchemaValidationResultDTO(
                valid: false, errors: [PearlSchemaValidationErrorDTO(path: "$", message: "Schema must be valid JSON.")]
            )
        }
        do {
            return try await invokeRawFFI("pearl.validate_json", payload: ["candidate": candidate, "schema": schemaObj])
        } catch {
            return PearlSchemaValidationResultDTO(
                valid: false, errors: [PearlSchemaValidationErrorDTO(path: "$", message: error.localizedDescription)]
            )
        }
    }

    private func syncCapDraftsFromProfile() {
        dailyCapDraft = PearlFormatting.formatMicroUSDPlain(profile.dailySpendCapMicroUsd)
        sessionCapDraft = PearlFormatting.formatMicroUSDPlain(profile.effectiveSessionCapMicroUsd)
        perReqCapDraft = PearlFormatting.formatMicroUSDPlain(profile.perRequestCapMicroUsd)
        concurrencyDraft = Int(max(1, min(16, profile.maxConcurrency)))
    }

    func stopActiveRequest() {
        generations.invalidateSend()
        activeSendTask?.cancel()
        activeSendTask = nil
        if case .streaming(let c, let r, _) = streamState {
            streamState = .clientStopped(content: c, reasoning: r)
        } else if case .preparing = streamState {
            streamState = .clientStopped(content: "", reasoning: "")
        }
    }

    private func invokeRawFFI<R: Decodable & Sendable>(_ op: String, payload: [String: Any]) async throws -> R {
        let rawData = try JSONSerialization.data(withJSONObject: payload)
        guard let rawJSON = String(data: rawData, encoding: .utf8) else {
            throw CloakFFIError(code: "encode", message: "Could not encode FFI payload.")
        }
        let out = try await Task.detached(priority: .userInitiated) {
            try CloakFFI.invokeRawJSONData(op, rawParamsJSON: rawJSON)
        }.value
        return try JSONDecoder().decode(R.self, from: out)
    }

    func validateLocalJSON() async {
        errorNotice = nil
        lastValidation = await runLocalSchemaValidation(candidate: jsonCandidateDraft, schemaJSON: jsonSchemaDraft)
    }

    func evaluateToolCall() async {
        errorNotice = nil
        do {
            let gate: PearlToolCallGateResultDTO = try await invokeRawFFI(
                "pearl.gate_tool_call", payload: ["name": toolNameDraft, "arguments": toolArgsDraft]
            )
            let status: PearlToolApprovalItem.Status = switch gate.decision.decision {
            case "autoAllowedReadOnly": .approved
            case "blocked": .blocked(gate.decision.reason ?? "Blocked by Cloak tool policy.")
            default: .pendingApproval
            }
            toolApprovals.insert(PearlToolApprovalItem(
                toolName: gate.toolName, canonicalArgsJSON: gate.canonicalArgsJson, riskTier: gate.riskTier,
                reason: gate.decision.reason ?? "Classified as \(gate.riskTier.label).", status: status
            ), at: 0)
            if toolApprovals.count > 100 { toolApprovals.removeLast(toolApprovals.count - 100) }
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func approveToolCall(_ id: UUID) async {
        guard approvingToolID == nil, let idx = toolApprovals.firstIndex(where: { $0.id == id }),
              toolApprovals[idx].status == .pendingApproval else { return }
        let item = toolApprovals[idx]
        approvingToolID = id
        defer { approvingToolID = nil }
        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "Approve Pearl tool call '\(item.toolName)' (\(item.riskTier.label))", bypassGrace: true
            )
            if let cur = toolApprovals.firstIndex(where: { $0.id == id }), toolApprovals[cur].status == .pendingApproval {
                toolApprovals[cur].status = .approved
                statusNotice = "Approved '\(item.toolName)' after Touch ID / owner authentication."
            }
        } catch OwnerAuth.Failure.cancelled {
            statusNotice = "Approval cancelled."
        } catch {
            errorNotice = "Device authentication unavailable; mutating tool call remains pending."
        }
    }

    func denyToolCall(_ id: UUID) {
        if let idx = toolApprovals.firstIndex(where: { $0.id == id }) { toolApprovals[idx].status = .denied }
    }

    func refreshWiringStatuses() async {
        guard let door = AppDelegate.current?.door else { return }
        let baseURL = door.baseURL
        let openAIURL = door.address
        let ids = Self.supportedCodingAgents.map(\.id)
        let result = await Task.detached(priority: .utility) { () -> (Set<String>, Set<String>) in
            let wired = Set(ids.filter { AgentAutoWirer.isWired(toolID: $0, baseURL: baseURL, openAIBaseURL: openAIURL) })
            let installed = Set(LocalToolDetector.detectInstalled().map(\.id)).intersection(ids)
            return (wired, installed)
        }.value
        wiredAgents = result.0
        detectedAgents = result.1
    }

    func toggleCodingAgent(id: String, name: String) async {
        guard wiringBusyID == nil else { return }
        wiringBusyID = id
        clearNotices()
        defer { wiringBusyID = nil }
        do {
            if wiredAgents.contains(id) {
                _ = try AgentAutoWirer.unwire(toolID: id)
                wiredAgents.remove(id)
                statusNotice = "Disconnected \(name) from Cloak localhost gateway."
                return
            }
            guard let door = AppDelegate.current?.door else { return }
            await door.open()
            let pass: String
            if let existing = AgentAutoWirer.wiredAPIKey(toolID: id),
               door.apps.contains(where: { $0.matches(apiKey: existing) }) {
                pass = existing
            } else {
                guard let created = await door.add("\(name) (Pearl)") else {
                    errorNotice = "Could not mint a Cloak localhost pass for \(name)."
                    return
                }
                pass = created
            }
            if let linked = door.apps.first(where: { $0.matches(apiKey: pass) }) {
                _ = door.updateAppPolicy(linked.id) {
                    $0.route = .pearl
                    $0.localOnly = false
                }
            }
            let tool = DetectedCodingTool(id: id, name: name, path: "/usr/bin/env")
            _ = try AgentAutoWirer.wire(tool: tool, baseURL: door.baseURL, openAIBaseURL: door.address, apiKey: pass)
            wiredAgents.insert(id)
            statusNotice = "Wired \(name) to \(door.address) with an isolated cloak-… pass (Pearl API key stays in Keychain)."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    private func estimateMicroUSD(modelID: String, prompt: Int?, completion: Int?) -> UInt64? {
        guard let m = effectiveModels.first(where: { $0.id == modelID }),
              let inR = m.inputUsdPerMtok, let outR = m.outputUsdPerMtok else { return nil }
        let (sum, ov) = Door.safeMicroUSD(tokens: prompt ?? 0, ratePerMillion: inR)
            .addingReportingOverflow(Door.safeMicroUSD(tokens: completion ?? 0, ratePerMillion: outR))
        let total = ov ? UInt64.max : sum
        return total > 0 ? total : nil
    }

    private func syncSettingsFromProfile(_ settings: AppSettings) {
        settings.pearlResidency = profile.residency.rawValue
        settings.pearlCustomBaseURL = profile.customBaseUrl ?? ""
        settings.pearlStorePrompts = profile.storePrompts.rawValue
        settings.pearlTor = profile.viaTor
        if let mid = profile.selectedModelId, !mid.isEmpty { settings.setCompatModel(mid, for: .pearl) }
    }

    private func applyConnectionFailure(code: String, status: Int, message: String, markCatalogStale: Bool) {
        switch (status, code) {
        case (401, _), (_, "pearl_unauthorized"): connectionState = .authFailed(message)
        case (402, _), (_, "pearl_credit_exhausted"): connectionState = .creditExhausted(message)
        case (403, "pearl_profile_blocked"), (403, "security_profile_blocked"),
             (403, "offline_session"), (403, "offline_session_enforced"):
            if markCatalogStale { connectionState = .profileBlocked(message) }
        case (403, "pearl_residency_mismatch"), (_, "pearl_redirect_refused"): connectionState = .residencyBlocked(message)
        default: if markCatalogStale { connectionState = .networkError(message) }
        }
        if markCatalogStale {
            catalogState = catalogState.snapshot.map { .stale($0, reason: message) } ?? .failed(message)
        }
    }
}

final class PearlReservationHandle: @unchecked Sendable {
    let dataDir: String
    let reservationID: UInt64
    private let lock = NSLock()
    private var sentToUpstream = false
    private var settled = false

    private init(dataDir: String, reservationID: UInt64) {
        self.dataDir = dataDir
        self.reservationID = reservationID
    }

    static func reserve(dataDir: String, estimatedMicroUSD: UInt64) async throws -> (PearlReservationHandle, PearlTurnReservationDTO) {
        struct P: Encodable, Sendable {
            let dataDir: String
            let estimatedMicroUsd: UInt64
        }
        let res: PearlTurnReservationDTO = try await CloakFFI.invokeDetached(
            "pearl.reserve_turn", params: P(dataDir: dataDir, estimatedMicroUsd: estimatedMicroUSD)
        )
        return (PearlReservationHandle(dataDir: dataDir, reservationID: res.reservationId), res)
    }

    var wasSent: Bool { lock.withLock { sentToUpstream } }
    func markSent() { lock.withLock { sentToUpstream = true } }

    func settle(receipt: PearlUsageReceiptDTO?, sentToUpstream: Bool) async -> PearlTurnSettlementDTO? {
        let shouldSettle: Bool = lock.withLock {
            guard !settled else { return false }
            settled = true
            self.sentToUpstream = sentToUpstream
            return true
        }
        return shouldSettle
            ? await Self.invokeSettle(dataDir: dataDir, reservationID: reservationID, receipt: receipt, sentToUpstream: sentToUpstream)
            : nil
    }

    deinit {
        let pending: (Bool, Bool) = lock.withLock {
            guard !settled else { return (false, false) }
            settled = true
            return (true, sentToUpstream)
        }
        if pending.0 {
            let dir = dataDir
            let resID = reservationID
            let wasSent = pending.1
            Task.detached(priority: .utility) {
                _ = await Self.invokeSettle(dataDir: dir, reservationID: resID, receipt: nil, sentToUpstream: wasSent)
            }
        }
    }

    private static func invokeSettle(
        dataDir: String, reservationID: UInt64, receipt: PearlUsageReceiptDTO?, sentToUpstream: Bool
    ) async -> PearlTurnSettlementDTO? {
        struct P: Encodable, Sendable {
            let dataDir: String
            let reservationId: UInt64
            let sentToUpstream: Bool
            let receipt: PearlUsageReceiptDTO?
        }
        return try? await CloakFFI.invokeDetached(
            "pearl.settle_turn",
            params: P(dataDir: dataDir, reservationId: reservationID, sentToUpstream: sentToUpstream, receipt: receipt)
        )
    }
}
