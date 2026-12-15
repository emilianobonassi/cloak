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
    var toolApprovals: [PearlToolApprovalItem] = []
    var lastValidation: PearlSchemaValidationResultDTO?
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
    var perReqCapDraft = "2.00"
    var concurrencyDraft = 4
    var repairNotice: String?
    var jsonCandidateDraft = #"{"summary": "Ready", "confidence": 0.92}"#
    var jsonSchemaDraft = #"{"type":"object","required":["summary","confidence"],"properties":{"summary":{"type":"string","minLength":1},"confidence":{"type":"number","minimum":0,"maximum":1}},"additionalProperties":false}"#
    var toolNameDraft = "write_file"
    var toolArgsDraft = #"{"path":"notes.md","content":"Draft output"}"#

    var wiredAgents: Set<String> = []
    var wiringBusyID: String?
    var statusNotice: String?
    var errorNotice: String?

    @ObservationIgnored private var generations = PearlGenerationTracker()
    @ObservationIgnored private var activeSendTask: Task<Void, Never>?
    @ObservationIgnored private var hasLoadedInitial = false
    @ObservationIgnored private var visionAttachmentGen: UInt64 = 0

    private var dataDir: String { Launch.layout.support.path }
    var effectiveModels: [PearlModelRecordDTO] { catalogState.snapshot?.models ?? [] }
    var selectedModelRecord: PearlModelRecordDTO? {
        guard let mid = profile.selectedModelId?.trimmingCharacters(in: .whitespacesAndNewlines), !mid.isEmpty else { return nil }
        return effectiveModels.first { $0.id == mid }
    }

    var settledTodayMicroUSD: UInt64 {
        PearlFormatting.effectiveDailySpentMicroUSD(ledger: dailySpend, receipts: receipts, inFlightReserved: 0)
    }

    var spentTodayMicroUSD: UInt64 {
        PearlFormatting.effectiveDailySpentMicroUSD(
            ledger: dailySpend,
            receipts: receipts,
            inFlightReserved: inFlightReservedMicroUSD
        )
    }

    func loadInitial(settings: AppSettings) async {
        do {
            let state: PearlPersistedStateDTO = try await CloakFFI.invokeDetached(
                "pearl.load_state",
                params: CloakFFIDataDirParams(dataDir: dataDir)
            )
            profile = state.profile
            hasLoadedInitial = true
            syncResidencyDraftFromProfile()
            syncCapDraftsFromProfile()
            receipts = state.recentReceipts
            dailySpend = state.dailySpend ?? PearlDailySpendLedgerDTO()
            quarantinedNotice = state.quarantinedCorruptPath.map {
                "Previous Pearl state file was corrupt and quarantined to \($0)."
            }
            if let cached = state.cachedCatalog { catalogState = .loaded(cached) }
            syncSettingsFromProfile(settings)
        } catch {
            errorNotice = error.localizedDescription
        }
        await refreshSpendSummary()
        await refreshKeyStatus(settings: settings)
        await refreshWiringStatuses()
    }

    func handlePolicyChange(settings: AppSettings) async {
        if !hasLoadedInitial {
            await loadInitial(settings: settings)
        }
        if settings.offlineSessionEnforced || !settings.effectiveSecurityProfile.allowsTokenInference {
            invalidateInFlightWork()
            if case .streaming(let c, let r, _) = streamState {
                streamState = .clientStopped(content: c, reasoning: r)
            } else if case .preparing = streamState {
                let msg = settings.offlineSessionEnforced
                    ? "Strict Offline Session is active — Pearl cloud requests are paused."
                    : settings.effectiveSecurityProfile.refusalMessage(for: "Pearl")
                streamState = .failed(code: settings.offlineSessionEnforced ? "offline_session_enforced" : "pearl_profile_blocked", message: msg, preCharge: true)
            }
        }
        await refreshKeyStatus(settings: settings)
        await refreshSpendSummary()
    }

    static func syncViaTor(_ viaTor: Bool) {
        let dir = Launch.layout.support.path
        Task.detached(priority: .utility) {
            struct Params: Encodable, Sendable {
                let dataDir: String
                let viaTor: Bool
            }
            let _: PearlPersistedStateDTO? = try? await CloakFFI.invokeDetached(
                "pearl.set_via_tor",
                params: Params(dataDir: dir, viaTor: viaTor)
            )
        }
    }

    private struct ParseModelsParams: Encodable, Sendable {
        let dataDir, bodyBase64, endpointOrigin, keyFingerprint: String
        let residency: PearlResidency
        let expectedCustomBaseUrl, currentKeyFingerprint: String?
    }

    static func commitCatalogSnapshot(
        rawModelsData: Data,
        residency: PearlResidency,
        endpointOrigin: String,
        customBaseURL: String?,
        expectedKeyFingerprint: String
    ) {
        guard !expectedKeyFingerprint.isEmpty else { return }
        let dir = Launch.layout.support.path
        let b64 = rawModelsData.base64EncodedString()
        Task.detached(priority: .utility) {
            let liveFP = Self.currentKeyFingerprint()
            guard !liveFP.isEmpty, liveFP == expectedKeyFingerprint else { return }
            let params = ParseModelsParams(
                dataDir: dir,
                bodyBase64: b64,
                endpointOrigin: endpointOrigin,
                keyFingerprint: expectedKeyFingerprint,
                residency: residency,
                expectedCustomBaseUrl: customBaseURL,
                currentKeyFingerprint: liveFP
            )
            let _: PearlCatalogSnapshotDTO? = try? await CloakFFI.invokeDetached(
                "pearl.parse_models",
                params: params
            )
        }
    }

    func syncExternalTorChange(_ viaTor: Bool) {
        if hasLoadedInitial && profile.viaTor != viaTor {
            profile.viaTor = viaTor
        }
    }

    func beginReplaceKey() {
        replacingKey = true
        errorNotice = nil
        statusNotice = nil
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
        if let summary: PearlSpendSummaryDTO = try? await CloakFFI.invokeDetached(
            "pearl.spend_summary",
            params: CloakFFIDataDirParams(dataDir: dataDir)
        ) {
            dailySpend = summary.dailySpend
            inFlightReservedMicroUSD = summary.inFlightReservedMicroUsd
        }
    }

    private func syncResidencyDraftFromProfile() {
        residencyDraft = profile.residency
        customBaseURLDraft = profile.customBaseUrl ?? ""
    }

    private func invalidateInFlightWork() {
        generations.invalidateAll()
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
        if settings.offlineSessionEnforced {
            connectionState = .profileBlocked("Strict Offline Session is active — Pearl cloud requests are paused.")
        } else if !settings.effectiveSecurityProfile.allowsTokenInference {
            connectionState = .profileBlocked(settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"))
        } else if !hasAPIKey {
            connectionState = .unconfigured
        } else if let snap = catalogState.snapshot, case .unconfigured = connectionState {
            connectionState = .connected(modelCount: snap.models.count, latencyMs: 1, host: snap.endpointOrigin)
        } else if case .unconfigured = connectionState {
            connectionState = .keySaved
        } else if case .profileBlocked = connectionState {
            if let snap = catalogState.snapshot {
                connectionState = .connected(modelCount: snap.models.count, latencyMs: 1, host: snap.endpointOrigin)
            } else {
                connectionState = .keySaved
            }
        }
    }

    func saveAPIKey(settings: AppSettings) async {
        let trimmed = keyDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !savingKey else { return }
        invalidateInFlightWork()
        var saved = false
        await mutateKeychain {
            try await ProviderKeychain.pearl.store(trimmed)
            let _: PearlPersistedStateDTO? = try? await CloakFFI.invokeDetached(
                "pearl.clear_catalog",
                params: CloakFFIDataDirParams(dataDir: dataDir)
            )
            keyDraft = ""
            replacingKey = false
            hasAPIKey = true
            connectionState = .keySaved
            catalogState = .idle
            statusNotice = "Saved Pearl API key in macOS Keychain."
            saved = true
        }
        if saved {
            await testConnectionAndRefreshCatalog(settings: settings)
        }
    }

    func removeAPIKey(settings: AppSettings) async {
        guard !savingKey else { return }
        invalidateInFlightWork()
        await mutateKeychain {
            try await ProviderKeychain.pearl.remove()
            let _: PearlPersistedStateDTO? = try? await CloakFFI.invokeDetached(
                "pearl.clear_catalog",
                params: CloakFFIDataDirParams(dataDir: dataDir)
            )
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
        errorNotice = nil
        statusNotice = nil
        defer { savingKey = false }
        do {
            try await work()
            AppDelegate.current?.door.invalidateModelsCache(route: .pearl)
        } catch {
            errorNotice = "Pearl Keychain operation failed."
        }
    }

    func handleResidencyDraftChange(_ next: PearlResidency, settings: AppSettings) async {
        residencyDraft = next
        errorNotice = nil
        statusNotice = nil
        if next == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty {
                return
            }
            if PearlFormatting.validateCustomHTTPSURL(trimmed) != nil {
                return
            }
            await applyResidencyDraft(settings: settings)
            return
        }
        var nextProfile = profile
        nextProfile.residency = next
        await persistProfile(nextProfile, settings: settings)
    }

    func applyResidencyDraft(settings: AppSettings) async {
        errorNotice = nil
        statusNotice = nil
        var nextProfile = profile
        nextProfile.residency = residencyDraft
        if residencyDraft == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if let err = PearlFormatting.validateCustomHTTPSURL(trimmed) {
                errorNotice = err
                return
            }
            nextProfile.customBaseUrl = trimmed
        }
        await persistProfile(nextProfile, settings: settings)
    }

    func setStorePrompts(_ next: PearlStorePromptsPosture, settings: AppSettings) async {
        guard next != profile.storePrompts else { return }
        var nextProfile = profile
        nextProfile.storePrompts = next
        await persistProfile(nextProfile, settings: settings)
    }

    func setViaTor(_ next: Bool, settings: AppSettings) async {
        guard next != profile.viaTor else { return }
        var nextProfile = profile
        nextProfile.viaTor = next
        await persistProfile(nextProfile, settings: settings)
    }

    func saveProfile(settings: AppSettings) async {
        await persistProfile(profile, settings: settings)
    }

    private func persistProfile(_ candidate: PearlConnectionProfileDTO, settings: AppSettings) async {
        errorNotice = nil
        statusNotice = nil
        if candidate.residency == .enterpriseCustom,
           let err = PearlFormatting.validateCustomHTTPSURL(candidate.customBaseUrl ?? "") {
            errorNotice = err
            return
        }
        let endpointChanged = candidate.residency != profile.residency
            || candidate.customBaseUrl != profile.customBaseUrl
        if endpointChanged {
            invalidateInFlightWork()
        }
        struct Params: Encodable, Sendable { let dataDir: String; let profile: PearlConnectionProfileDTO }
        do {
            let updated: PearlPersistedStateDTO = try await CloakFFI.invokeDetached(
                "pearl.save_profile",
                params: Params(dataDir: dataDir, profile: candidate)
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
        var nextProfile = profile
        nextProfile.selectedModelId = modelID
        settings.setCompatModel(modelID, for: .pearl)
        if let rec = effectiveModels.first(where: { $0.id == modelID }) {
            if !rec.supportsTopK { topKDraft = ""; samplingControls.topK = nil }
            if !rec.supportsMinP { minPDraft = ""; samplingControls.minP = nil }
            if !rec.supportsReasoning { samplingControls.reasoningEffort = .defaultEffort }
        }
        await persistProfile(nextProfile, settings: settings)
    }

    func saveSpendAndConcurrencyPolicy(settings: AppSettings) async {
        errorNotice = nil
        guard let daily = PearlFormatting.parseUSDToMicroUSD(dailyCapDraft) else {
            errorNotice = "Daily spend cap must be a valid non-negative USD amount (use 0 to disable)."
            return
        }
        guard let perReq = PearlFormatting.parseUSDToMicroUSD(perReqCapDraft) else {
            errorNotice = "Per-request spend cap must be a valid non-negative USD amount (use 0 to disable)."
            return
        }
        var nextProfile = profile
        nextProfile.dailySpendCapMicroUsd = daily
        nextProfile.perRequestCapMicroUsd = perReq
        nextProfile.maxConcurrency = UInt8(min(16, max(1, concurrencyDraft)))
        limitsDirty = false
        await persistProfile(nextProfile, settings: settings)
    }

    func clearReceipts() async {
        errorNotice = nil
        statusNotice = nil
        struct Out: Decodable, Sendable {
            let cleared: Bool
            let removedCount: Int
            let dailySpend: PearlDailySpendLedgerDTO?
        }
        do {
            let res: Out = try await CloakFFI.invokeDetached("pearl.clear_receipts", params: CloakFFIDataDirParams(dataDir: dataDir))
            receipts = []
            if let ds = res.dailySpend { dailySpend = ds }
            statusNotice = "Cleared \(PearlFormatting.formatCount(res.removedCount, singular: "receipt", plural: "receipts")) (today’s spend total preserved)."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func exportReceiptsJSON() {
        errorNotice = nil
        statusNotice = nil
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
            let data = try enc.encode(receipts)
            try data.write(to: url, options: .atomic)
            statusNotice = "Exported \(PearlFormatting.formatCount(receipts.count, singular: "redacted receipt", plural: "redacted receipts")) to \(url.lastPathComponent)."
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
        guard panel.runModal() == .OK, let url = panel.url else { return }
        attachVisionImage(from: url)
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

    func attachVisionImage(from url: URL) {
        errorNotice = nil
        statusNotice = nil
        visionAttachmentGen &+= 1
        let myGen = visionAttachmentGen
        let name = url.lastPathComponent
        Task {
            let encoded: (dataURI: String, dims: String, bytes: Int, preview: Data)? = await Task.detached(priority: .userInitiated) {
                let accessed = url.startAccessingSecurityScopedResource()
                defer { if accessed { url.stopAccessingSecurityScopedResource() } }
                guard let src = CGImageSourceCreateWithURL(url as CFURL, nil),
                      let cg = CGImageSourceCreateImageAtIndex(src, 0, nil),
                      let out = LocalAttachment.encodeImageForVision(cg) else { return nil }
                let uri = "data:\(out.mimeType);base64,\(out.data.base64EncodedString())"
                return (uri, "\(cg.width)×\(cg.height)", out.data.count, out.data)
            }.value
            guard self.visionAttachmentGen == myGen else { return }
            guard let encoded else {
                self.errorNotice = "Could not encode '\(name)' within Pearl's 1.5 MiB inline vision limit."
                return
            }
            self.applyVisionAttachment(uri: encoded.dataURI, name: name, dims: encoded.dims, bytes: encoded.bytes, preview: encoded.preview)
        }
    }

    func attachVisionImage(nsImage: NSImage, name: String) {
        errorNotice = nil
        statusNotice = nil
        visionAttachmentGen &+= 1
        var rect = CGRect(origin: .zero, size: nsImage.size)
        guard let cg = nsImage.cgImage(forProposedRect: &rect, context: nil, hints: nil),
              let out = LocalAttachment.encodeImageForVision(cg) else {
            errorNotice = "Could not encode pasted image within Pearl's 1.5 MiB inline vision limit."
            return
        }
        let uri = "data:\(out.mimeType);base64,\(out.data.base64EncodedString())"
        applyVisionAttachment(uri: uri, name: name, dims: "\(cg.width)×\(cg.height)", bytes: out.data.count, preview: out.data)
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
        errorNotice = nil
        statusNotice = nil
        guard !settings.offlineSessionEnforced else {
            connectionState = .profileBlocked("Strict Offline Session is active — Pearl cloud requests are paused.")
            return
        }
        guard settings.effectiveSecurityProfile.allowsTokenInference else {
            connectionState = .profileBlocked(settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"))
            return
        }
        guard hasAPIKey else { connectionState = .unconfigured; return }
        if residencyDraft == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if let err = PearlFormatting.validateCustomHTTPSURL(trimmed) {
                errorNotice = err
                return
            }
            if profile.residency != .enterpriseCustom || profile.customBaseUrl != trimmed {
                errorNotice = "Click Apply to activate your Enterprise Custom HTTPS endpoint before refreshing models."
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
        let expectedCustomURL = profile.customBaseUrl
        let endpointOrigin = URL(string: profile.resolvedEndpointDisplay)?.host() ?? profile.resolvedEndpointDisplay
        let initialKeyFP = Self.currentKeyFingerprint()
        do {
            let raw = try await AppDelegate.compatDoorHTTP(route: .pearl, suffix: "/models", method: "GET", body: nil)
            guard generations.isCurrentProbe(myProbe) else { return }
            let elapsed = started.duration(to: .now)
            let ms = max(1, Int(elapsed.components.seconds * 1000 + elapsed.components.attoseconds / 1_000_000_000_000_000))
            let currentKeyFP = Self.currentKeyFingerprint()
            guard currentKeyFP == initialKeyFP, profile.residency == residency, profile.customBaseUrl == expectedCustomURL else { return }
            let snap: PearlCatalogSnapshotDTO = try await CloakFFI.invokeDetached(
                "pearl.parse_models",
                params: ParseModelsParams(
                    dataDir: dataDir, bodyBase64: raw.base64EncodedString(), endpointOrigin: endpointOrigin,
                    keyFingerprint: initialKeyFP, residency: residency,
                    expectedCustomBaseUrl: expectedCustomURL, currentKeyFingerprint: currentKeyFP
                )
            )
            guard generations.isCurrentCatalog(myCatalog) else { return }
            let rawCreated: [String: Date] = {
                guard let root = try? JSONSerialization.jsonObject(with: raw),
                      let arr = ((root as? [String: Any])?["data"] as? [[String: Any]]) ?? (root as? [[String: Any]]) else { return [:] }
                var out: [String: Date] = [:]
                for obj in arr {
                    if let id = obj["id"] as? String, let ts = CloudModelFreshness.parseTimestamp(obj["created"] ?? obj["created_at"]) {
                        out[id] = ts
                    }
                }
                return out
            }()
            CloudModelFreshnessStore.shared.observe(
                provider: "pearl",
                items: snap.models.map { CloudModelFreshness.Item(id: $0.id, createdAt: rawCreated[$0.id]) }
            )
            catalogState = .loaded(snap)
            connectionState = .connected(modelCount: snap.models.count, latencyMs: ms, host: snap.endpointOrigin)
            if let selected = profile.selectedModelId, !snap.models.contains(where: { $0.id == selected }) {
                statusNotice = "Previously selected model '\(selected)' is no longer in Pearl's live catalog. Choose an available model explicitly."
            }
        } catch let f as CloakFFIError where f.code == "pearl_stale_catalog" {
            return
        } catch let f as CloakDoor.Failure {
            guard generations.isCurrentProbe(myProbe) else { return }
            applyFailureToState(code: f.code, status: f.status, message: f.message)
        } catch {
            guard generations.isCurrentProbe(myProbe) else { return }
            connectionState = .networkError(error.localizedDescription)
            catalogState = catalogState.snapshot.map { .stale($0, reason: error.localizedDescription) } ?? .failed(error.localizedDescription)
        }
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
        guard !settings.offlineSessionEnforced else {
            return failPreCharge("offline_session_enforced", "Strict Offline Session is active — Pearl cloud requests are paused.")
        }
        guard settings.effectiveSecurityProfile.allowsTokenInference else {
            return failPreCharge("pearl_profile_blocked", settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"))
        }
        guard hasAPIKey else { return failPreCharge("pearl_not_configured", "Save a Pearl API key first.") }
        guard let modelRecord = selectedModelRecord else {
            return failPreCharge(
                "pearl_model_not_found",
                "Select an available model from Pearl's live GET /models catalog before sending (zero fallback)."
            )
        }
        let modelID = modelRecord.id
        let trimmedVision = visionDataURIDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if let visionErr = PearlFormatting.validateInlineVisionDataURI(trimmedVision) {
            return failPreCharge("pearl_bad_request", visionErr)
        }
        guard let controls = parseSamplingControlsOrFail() else { return }
        if let capErr = PearlFormatting.validateRequestCapabilities(
            model: modelRecord, hasVisionImage: !trimmedVision.isEmpty, controls: controls
        ) {
            return failPreCharge("pearl_unsupported_control", capErr)
        }
        let activeOutputMode = outputMode
        let schemaSnapshot = jsonSchemaDraft
        if activeOutputMode == .validatedJson, Self.parseSchemaObject(schemaSnapshot) == nil {
            return failPreCharge(
                "pearl_schema_invalid",
                "JSON Schema must be a valid JSON object before sending in Validated JSON (Cloak) mode."
            )
        }
        let extraParams = Self.buildExtraParams(controls: controls, outputMode: activeOutputMode)
        let sys = systemPromptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let modeInstruction: String? = switch activeOutputMode {
        case .validatedJson: "Respond ONLY with a single valid JSON object matching this schema:\n\(schemaSnapshot)"
        case .jsonObject: "Respond ONLY with a single valid JSON object."
        case .text: nil
        }
        let effectiveSys = [sys.isEmpty ? nil : sys, modeInstruction].compactMap { $0 }.joined(separator: "\n\n")
        let privacyPolicy = settings.doorPrivacyPolicy
        let neuralDetector: NeuralSpanDetector? = privacyPolicy.neuralPII ? NeuralPIIManager.shared.detector : nil
        let protected: (data: Data, map: RedactionMap, maskedCount: Int)
        do {
            protected = try PrivacyShield.protectChatMessages(
                modelID: modelID,
                systemPrompt: effectiveSys,
                userPrompt: prompt,
                visionDataURI: trimmedVision.isEmpty ? nil : trimmedVision,
                stream: true,
                extraParams: extraParams,
                policy: privacyPolicy,
                neuralDetector: neuralDetector
            )
        } catch {
            streamState = .failed(code: error.code, message: error.message, preCharge: true)
            return
        }
        let estPromptTokens = max(1, (prompt.utf8.count + effectiveSys.utf8.count + 3) / 4)
        let estTurnMicroUSD = estimateMicroUSD(modelID: modelID, prompt: estPromptTokens, completion: 1_024) ?? 50_000

        activeSendTask?.cancel()
        let myGen = generations.beginSend()
        streamState = .preparing
        lastValidation = nil

        let reservationHandle: PearlReservationHandle
        do {
            let (handle, res) = try await PearlReservationHandle.reserve(dataDir: dataDir, estimatedMicroUSD: estTurnMicroUSD)
            inFlightReservedMicroUSD = res.inFlightReservedMicroUsd
            reservationHandle = handle
        } catch let ffiErr as CloakFFIError {
            if generations.isCurrentSend(myGen) {
                streamState = .failed(code: ffiErr.code, message: ffiErr.message, preCharge: true)
            }
            return
        } catch {
            if generations.isCurrentSend(myGen) {
                streamState = .failed(code: "pearl_spend_cap_exceeded", message: error.localizedDescription, preCharge: true)
            }
            return
        }
        guard generations.isCurrentSend(myGen),
              !settings.offlineSessionEnforced,
              settings.effectiveSecurityProfile.allowsTokenInference else {
            await finishTurnSettlement(handle: reservationHandle, receipt: nil, sentToUpstream: false)
            return
        }

        let turnCtx = SendTurnContext(
            modelID: modelID, residency: profile.residency,
            host: URL(string: profile.resolvedEndpointDisplay)?.host() ?? profile.resolvedEndpointDisplay,
            posture: profile.storePrompts, effectiveSys: effectiveSys, userPrompt: prompt,
            schemaText: schemaSnapshot, controls: controls, outputMode: activeOutputMode,
            privacyPolicy: privacyPolicy, neuralDetector: neuralDetector,
            autoRepair: autoRepairValidatedJSON, gen: myGen
        )
        let reqData = protected.data
        let redactionMap = protected.map

        activeSendTask = Task { [weak self] in
            let handle = reservationHandle
            defer {
                if let self, self.generations.isCurrentSend(myGen) { self.activeSendTask = nil }
            }
            guard let self else {
                _ = await handle.settle(receipt: nil, sentToUpstream: false)
                return
            }

            let firstOutcome = await self.runStreamingTurn(reqData: reqData, redactionMap: redactionMap, gen: myGen, handle: handle)
            let isCurrent = self.generations.isCurrentSend(myGen)
            switch firstOutcome {
            case .completed(let r):
                let receipt = self.makeTurnReceipt(r, ctx: turnCtx, status: "completed", summary: "Completed via Pearl \(turnCtx.residency.shortBadge) (\(turnCtx.outputMode.title))")
                await self.finishTurnSettlement(handle: handle, receipt: receipt, sentToUpstream: true)
                guard isCurrent && self.generations.isCurrentSend(myGen) else { return }
                if turnCtx.outputMode == .validatedJson {
                    let candidate = PearlFormatting.extractJSONCandidate(from: r.content)
                    self.jsonCandidateDraft = candidate
                    let validation = await self.runLocalSchemaValidation(candidate: candidate, schemaJSON: turnCtx.schemaText)
                    guard self.generations.isCurrentSend(myGen) else { return }
                    self.lastValidation = validation
                    if !validation.valid && turnCtx.autoRepair,
                       await self.attemptBoundedJSONRepair(ctx: turnCtx, priorOutput: r.content, errors: validation.errors) {
                        return
                    }
                }
                self.streamState = .completed(content: r.content, reasoning: r.reasoning, promptTokens: r.promptTokens, completionTokens: r.completionTokens, cachedTokens: r.cachedTokens)
            case .partial(let r, let reason):
                let receipt = self.makeTurnReceipt(r, ctx: turnCtx, status: "partial_stream", partial: true, summary: "Partial stream via Pearl \(turnCtx.residency.shortBadge): \(reason)")
                await self.finishTurnSettlement(handle: handle, receipt: receipt, sentToUpstream: true)
                guard isCurrent && self.generations.isCurrentSend(myGen) else { return }
                self.streamState = .partialStream(content: r.content, reasoning: r.reasoning, reason: reason)
            case .stopped(let r, let dispatched):
                let summary = "Client stream stopped via Pearl \(turnCtx.residency.shortBadge)"
                await self.settleStoppedTurn(
                    r, dispatched: dispatched, ctx: turnCtx,
                    handle: handle, summary: summary, isCurrent: isCurrent
                )
            case .failed(let code, let status, let message, let preCharge):
                await self.finishTurnSettlement(handle: handle, receipt: nil, sentToUpstream: !preCharge)
                guard isCurrent && self.generations.isCurrentSend(myGen) else { return }
                self.streamState = .failed(code: code, message: message, preCharge: preCharge)
                self.applyStreamFailureToConnectionState(code: code, status: status, message: message)
            }
        }
    }

    private struct SendTurnContext: Sendable {
        let modelID: String
        let residency: PearlResidency
        let host: String
        let posture: PearlStorePromptsPosture
        let effectiveSys: String
        let userPrompt: String
        let schemaText: String
        let controls: PearlSamplingControls
        let outputMode: PearlOutputMode
        let privacyPolicy: PrivacyShieldPolicy
        let neuralDetector: NeuralSpanDetector?
        let autoRepair: Bool
        let gen: UInt64
    }

    private struct StreamTurnResult: Sendable {
        let content, reasoning: String
        let requestID: String?
        let promptTokens, completionTokens, cachedTokens, reasoningTokens: Int?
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
        var content = "", reasoning = ""
        var emittedAnyToken = false
        var requestID: String?
        var promptTokens, completionTokens, cachedTokens, reasoningTokens: Int?
        var streamErrorMessage: String?

        init(redactionMap: RedactionMap) {
            self.contentUnscrubber = StreamingUnscrubber(map: redactionMap)
            self.reasoningUnscrubber = StreamingUnscrubber(map: redactionMap)
        }

        func consume(line: String, store: PearlStore, gen: UInt64) {
            guard store.generations.isCurrentSend(gen) else { return }
            for ev in parser.pushLine(line) {
                switch ev {
                case .delta(let dc, let dr, let rid):
                    if let rid { requestID = rid }
                    if !dc.isEmpty || !dr.isEmpty { emittedAnyToken = true }
                    content += contentUnscrubber.push(dc)
                    reasoning += reasoningUnscrubber.push(dr)
                    store.streamState = .streaming(content: content, reasoning: reasoning, emittedTokens: emittedAnyToken)
                case .usage(let pt, let ct, let cached, let rtok, let rid):
                    if let rid { requestID = rid }
                    if let pt { promptTokens = pt }; if let ct { completionTokens = ct }
                    if let cached { cachedTokens = cached }; if let rtok { reasoningTokens = rtok }
                case .done: break
                case .upstreamError(let msg): streamErrorMessage = msg
                }
            }
        }

        func flushAndSnapshot() -> StreamTurnResult {
            content += contentUnscrubber.finish(); reasoning += reasoningUnscrubber.finish()
            return StreamTurnResult(content: content, reasoning: reasoning, requestID: requestID, promptTokens: promptTokens, completionTokens: completionTokens, cachedTokens: cachedTokens, reasoningTokens: reasoningTokens)
        }
    }

    private func runStreamingTurn(reqData: Data, redactionMap: RedactionMap, gen: UInt64, handle: PearlReservationHandle) async -> StreamTurnOutcome {
        var mayHaveCharged = false
        for attempt in 0...2 {
            if Task.isCancelled || !generations.isCurrentSend(gen) {
                return .stopped(StreamTurnResult(content: "", reasoning: "", requestID: nil, promptTokens: nil, completionTokens: nil, cachedTokens: nil, reasoningTokens: nil), dispatched: mayHaveCharged)
            }
            let acc = StreamAccumulator(redactionMap: redactionMap)
            do {
                try await AppDelegate.compatDoorStream(route: .pearl, suffix: "/chat/completions", body: reqData, onBeforeNetworkSend: {
                    handle.markSent()
                }) { @MainActor line in
                    acc.consume(line: line, store: self, gen: gen)
                }
                let snap = acc.flushAndSnapshot()
                if Task.isCancelled || !generations.isCurrentSend(gen) { return .stopped(snap, dispatched: handle.wasSent) }
                if let errMsg = acc.streamErrorMessage {
                    mayHaveCharged = true
                    return acc.emittedAnyToken ? .partial(snap, reason: errMsg) : .failed(code: "pearl_upstream_error", status: 502, message: errMsg, preCharge: false)
                }
                if acc.parser.completedCleanly { return .completed(snap) }
                mayHaveCharged = true
                if acc.emittedAnyToken {
                    return .partial(snap, reason: "Stream ended unexpectedly before [DONE] (partial output preserved; not replayed).")
                }
                if let ms = PearlRetryPolicy.retryDelayMs(
                    status: 503, code: "pearl_network_error",
                    retryAfterSecs: nil, attempt: attempt, emittedAnyToken: false
                ) {
                    if (try? await Task.sleep(for: .milliseconds(ms))) != nil { continue }
                    return .stopped(snap, dispatched: mayHaveCharged)
                }
                return .failed(code: "pearl_network_error", status: 503, message: "Pearl closed the stream before emitting any tokens.", preCharge: false)
            } catch is CancellationError {
                return .stopped(acc.flushAndSnapshot(), dispatched: mayHaveCharged || handle.wasSent)
            } catch let urlErr as URLError where urlErr.code == .cancelled {
                return .stopped(acc.flushAndSnapshot(), dispatched: mayHaveCharged || handle.wasSent)
            } catch let sf as CompatStreamFailure {
                let snap = acc.flushAndSnapshot()
                let isPreCharge = Door.isDefinitePreChargeCode(sf.failure.code, status: sf.failure.status)
                if !isPreCharge { mayHaveCharged = true }
                if acc.emittedAnyToken { return .partial(snap, reason: sf.failure.message) }
                if let ms = PearlRetryPolicy.retryDelayMs(
                    status: sf.failure.status, code: sf.failure.code,
                    retryAfterSecs: sf.retryAfterSecs, attempt: attempt, emittedAnyToken: false
                ) {
                    if (try? await Task.sleep(for: .milliseconds(ms))) != nil { continue }
                    return .stopped(snap, dispatched: mayHaveCharged)
                }
                return .failed(code: sf.failure.code, status: sf.failure.status, message: sf.failure.message, preCharge: isPreCharge && !mayHaveCharged)
            } catch {
                let snap = acc.flushAndSnapshot()
                mayHaveCharged = true
                if acc.emittedAnyToken { return .partial(snap, reason: error.localizedDescription) }
                if let ms = PearlRetryPolicy.retryDelayMs(
                    status: 503, code: "pearl_network_error",
                    retryAfterSecs: nil, attempt: attempt, emittedAnyToken: false
                ) {
                    if (try? await Task.sleep(for: .milliseconds(ms))) != nil { continue }
                    return .stopped(snap, dispatched: mayHaveCharged)
                }
                return .failed(code: "pearl_network_error", status: 503, message: error.localizedDescription, preCharge: false)
            }
        }
        return .failed(code: "pearl_network_error", status: 503, message: "Pearl request failed after bounded retries.", preCharge: false)
    }

    private func makeTurnReceipt(
        _ r: StreamTurnResult, ctx: SendTurnContext, status: String,
        partial: Bool = false, stopped: Bool = false, summary: String
    ) -> PearlUsageReceiptDTO {
        PearlUsageReceiptDTO(
            residency: ctx.residency, endpointHost: ctx.host, modelId: ctx.modelID, upstreamRequestId: r.requestID,
            promptTokens: r.promptTokens.map { UInt64(max(0, $0)) },
            completionTokens: r.completionTokens.map { UInt64(max(0, $0)) },
            cachedPromptTokens: r.cachedTokens.map { UInt64(max(0, $0)) },
            reasoningTokens: r.reasoningTokens.map { UInt64(max(0, $0)) },
            estimatedMicroUsd: estimateMicroUSD(modelID: ctx.modelID, prompt: r.promptTokens, completion: r.completionTokens),
            status: status, partialStream: partial, clientStopped: stopped,
            storePromptsPosture: ctx.posture, redactedSummary: summary
        )
    }

    @discardableResult
    private func settleStoppedTurn(
        _ r: StreamTurnResult, dispatched: Bool, ctx: SendTurnContext,
        handle: PearlReservationHandle, summary: String, isCurrent: Bool
    ) async -> Bool {
        let usedUpstream = dispatched || !r.content.isEmpty || !r.reasoning.isEmpty || r.requestID != nil
        let receipt = usedUpstream ? makeTurnReceipt(r, ctx: ctx, status: "client_stopped", stopped: true, summary: summary) : nil
        await finishTurnSettlement(handle: handle, receipt: receipt, sentToUpstream: usedUpstream)
        guard isCurrent && generations.isCurrentSend(ctx.gen) else { return false }
        streamState = .clientStopped(content: r.content, reasoning: r.reasoning)
        return true
    }

    @discardableResult
    private func finishTurnSettlement(
        handle: PearlReservationHandle,
        receipt: PearlUsageReceiptDTO?,
        sentToUpstream: Bool
    ) async -> PearlTurnSettlementDTO? {
        guard let res = await handle.settle(receipt: receipt, sentToUpstream: sentToUpstream) else {
            return nil
        }
        dailySpend = res.dailySpend
        inFlightReservedMicroUSD = res.inFlightReservedMicroUsd
        if !res.alreadySettled, sentToUpstream, var r = receipt {
            if r.estimatedMicroUsd == nil && res.chargedMicroUsd > 0 {
                r.estimatedMicroUsd = res.chargedMicroUsd
            }
            receipts.insert(r, at: 0)
            if receipts.count > 1_000 { receipts.removeLast(receipts.count - 1_000) }
        }
        return res
    }

    private func attemptBoundedJSONRepair(ctx: SendTurnContext, priorOutput: String, errors: [PearlSchemaValidationErrorDTO]) async -> Bool {
        guard !AppSettings.standard.offlineSessionEnforced,
              AppSettings.standard.effectiveSecurityProfile.allowsTokenInference else {
            repairNotice = "Auto-repair skipped (Offline Session or Security Profile blocks Pearl)."
            return false
        }
        let estRepairTokens = max(1, (priorOutput.utf8.count + ctx.schemaText.utf8.count + 200) / 4)
        let estRepairMicroUSD = estimateMicroUSD(modelID: ctx.modelID, prompt: estRepairTokens, completion: 1_024) ?? 50_000
        let errSummary = errors.prefix(6).map { "\($0.path): \($0.message)" }.joined(separator: "; ")
        let repairMessages: [[String: Any]] = [
            ["role": "assistant", "content": priorOutput],
            ["role": "user", "content": "Your previous JSON failed local JSON Schema validation: \(errSummary). Return ONLY a valid JSON object matching the schema."],
        ]
        let protectedRepair: (data: Data, map: RedactionMap, maskedCount: Int)
        do {
            protectedRepair = try PrivacyShield.protectChatMessages(
                modelID: ctx.modelID, systemPrompt: ctx.effectiveSys, userPrompt: ctx.userPrompt,
                stream: true, extraMessages: repairMessages,
                extraParams: Self.buildExtraParams(controls: ctx.controls, outputMode: ctx.outputMode),
                policy: ctx.privacyPolicy, neuralDetector: ctx.neuralDetector
            )
        } catch {
            repairNotice = "Auto-repair blocked by Privacy Shield: \(error.message)"
            return false
        }
        let repairHandle: PearlReservationHandle
        do {
            let (handle, res) = try await PearlReservationHandle.reserve(dataDir: dataDir, estimatedMicroUSD: estRepairMicroUSD)
            inFlightReservedMicroUSD = res.inFlightReservedMicroUsd
            repairHandle = handle
        } catch let ffiErr as CloakFFIError {
            let reason = ffiErr.code == "pearl_concurrency_limit" ? "concurrency limit" : "spend cap"
            repairNotice = "Auto-repair skipped (\(reason)): \(ffiErr.message)"
            return false
        } catch {
            repairNotice = "Auto-repair skipped (spend cap): \(error.localizedDescription)"
            return false
        }
        guard generations.isCurrentSend(ctx.gen),
              !AppSettings.standard.offlineSessionEnforced,
              AppSettings.standard.effectiveSecurityProfile.allowsTokenInference else {
            await finishTurnSettlement(handle: repairHandle, receipt: nil, sentToUpstream: false)
            return true
        }
        repairNotice = "Schema mismatch detected — running 1 bounded repair turn…"
        let repairOutcome = await runStreamingTurn(reqData: protectedRepair.data, redactionMap: protectedRepair.map, gen: ctx.gen, handle: repairHandle)
        let isCurrent = generations.isCurrentSend(ctx.gen)
        switch repairOutcome {
        case .completed(let r):
            let receipt = makeTurnReceipt(r, ctx: ctx, status: "completed", summary: "1-step JSON repair via Pearl \(ctx.residency.shortBadge)")
            await finishTurnSettlement(handle: repairHandle, receipt: receipt, sentToUpstream: true)
            guard isCurrent && generations.isCurrentSend(ctx.gen) else { return true }
            let cand = PearlFormatting.extractJSONCandidate(from: r.content)
            jsonCandidateDraft = cand
            let reval = await runLocalSchemaValidation(candidate: cand, schemaJSON: ctx.schemaText)
            guard generations.isCurrentSend(ctx.gen) else { return true }
            lastValidation = reval
            repairNotice = reval.valid
                ? "Validated by Cloak · 1-step repair succeeded."
                : "Validated by Cloak · still invalid after 1 bounded repair turn."
            streamState = .completed(content: r.content, reasoning: r.reasoning, promptTokens: r.promptTokens, completionTokens: r.completionTokens, cachedTokens: r.cachedTokens)
            return true
        case .partial(let r, let reason):
            let receipt = makeTurnReceipt(r, ctx: ctx, status: "partial_stream", partial: true, summary: "Partial 1-step JSON repair via Pearl \(ctx.residency.shortBadge)")
            await finishTurnSettlement(handle: repairHandle, receipt: receipt, sentToUpstream: true)
            guard isCurrent && generations.isCurrentSend(ctx.gen) else { return true }
            streamState = .partialStream(content: r.content, reasoning: r.reasoning, reason: "Repair turn partial stream: \(reason)")
            repairNotice = "1-step repair ended as partial stream (not replayed)."
            return true
        case .stopped(let r, let dispatched):
            let summary = "Stopped 1-step JSON repair via Pearl \(ctx.residency.shortBadge)"
            if await settleStoppedTurn(r, dispatched: dispatched, ctx: ctx, handle: repairHandle, summary: summary, isCurrent: isCurrent) {
                repairNotice = "1-step repair cancelled by user."
            }
            return true
        case .failed(let code, let status, let msg, let preCharge):
            await finishTurnSettlement(handle: repairHandle, receipt: nil, sentToUpstream: !preCharge)
            guard isCurrent && generations.isCurrentSend(ctx.gen) else { return true }
            applyStreamFailureToConnectionState(code: code, status: status, message: msg)
            repairNotice = "1-step repair failed: \(msg)"
            return false
        }
    }

    private static func buildExtraParams(controls: PearlSamplingControls, outputMode: PearlOutputMode) -> [String: Any] {
        var extraParams = controls.extraRequestParameters()
        if outputMode.sendsJSONResponseFormat {
            extraParams["response_format"] = ["type": "json_object"]
        }
        return extraParams
    }

    private static func parseSchemaObject(_ raw: String) -> Any? {
        guard let schemaData = raw.data(using: .utf8),
              let parsed = try? JSONSerialization.jsonObject(with: schemaData),
              (parsed is [String: Any] || parsed is Bool) else { return nil }
        return parsed
    }

    private func parseSamplingControlsOrFail() -> PearlSamplingControls? {
        var controls = samplingControls
        let tk = topKDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if tk.isEmpty {
            controls.topK = nil
        } else if let val = Int(tk), val >= 1, val <= 10_000 {
            controls.topK = val
        } else {
            streamState = .failed(code: "pearl_bad_request", message: "top_k must be an integer between 1 and 10,000.", preCharge: true)
            return nil
        }
        let mp = minPDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if mp.isEmpty {
            controls.minP = nil
        } else if let val = Double(mp), val.isFinite, val >= 0.0, val <= 1.0 {
            controls.minP = val
        } else {
            streamState = .failed(code: "pearl_bad_request", message: "min_p must be a number between 0.0 and 1.0.", preCharge: true)
            return nil
        }
        samplingControls = controls
        return controls
    }

    private func runLocalSchemaValidation(candidate: String, schemaJSON: String) async -> PearlSchemaValidationResultDTO {
        guard let schemaObj = Self.parseSchemaObject(schemaJSON) else {
            return PearlSchemaValidationResultDTO(
                valid: false,
                errors: [PearlSchemaValidationErrorDTO(path: "$", message: "Schema must be valid JSON.")]
            )
        }
        do {
            return try await invokeRawFFI("pearl.validate_json", payload: ["candidate": candidate, "schema": schemaObj])
        } catch {
            return PearlSchemaValidationResultDTO(
                valid: false,
                errors: [PearlSchemaValidationErrorDTO(path: "$", message: error.localizedDescription)]
            )
        }
    }

    private func syncCapDraftsFromProfile() {
        dailyCapDraft = PearlFormatting.formatMicroUSDPlain(profile.dailySpendCapMicroUsd)
        perReqCapDraft = PearlFormatting.formatMicroUSDPlain(profile.perRequestCapMicroUsd)
        concurrencyDraft = Int(max(1, min(16, profile.maxConcurrency)))
    }

    func stopActiveRequest() {
        generations.invalidateSend()
        activeSendTask?.cancel()
        activeSendTask = nil
        if case .streaming(let c, let r, _) = streamState { streamState = .clientStopped(content: c, reasoning: r) }
        else if case .preparing = streamState { streamState = .clientStopped(content: "", reasoning: "") }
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
                "pearl.gate_tool_call",
                payload: ["name": toolNameDraft, "arguments": toolArgsDraft]
            )
            let status: PearlToolApprovalItem.Status = switch gate.decision.decision {
            case "autoAllowedReadOnly": .approved
            case "blocked": .blocked(gate.decision.reason ?? "Blocked by Cloak tool policy.")
            default: .pendingApproval
            }
            toolApprovals.insert(PearlToolApprovalItem(
                toolName: gate.toolName, canonicalArgsJSON: gate.canonicalArgsJson,
                riskTier: gate.riskTier,
                reason: gate.decision.reason ?? "Classified as \(gate.riskTier.label).",
                status: status
            ), at: 0)
            if toolApprovals.count > 100 { toolApprovals.removeLast(toolApprovals.count - 100) }
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func approveToolCall(_ id: UUID) async {
        guard approvingToolID == nil,
              let idx = toolApprovals.firstIndex(where: { $0.id == id }),
              toolApprovals[idx].status == .pendingApproval else { return }
        let item = toolApprovals[idx]
        approvingToolID = id
        defer { approvingToolID = nil }
        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "Approve Pearl tool call '\(item.toolName)' (\(item.riskTier.label))",
                bypassGrace: true
            )
            if let currentIdx = toolApprovals.firstIndex(where: { $0.id == id }),
               toolApprovals[currentIdx].status == .pendingApproval {
                toolApprovals[currentIdx].status = .approved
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
        let (baseURL, openAIURL, ids) = (door.baseURL, door.address, Self.supportedCodingAgents.map(\.id))
        wiredAgents = await Task.detached(priority: .utility) {
            Set(ids.filter { AgentAutoWirer.isWired(toolID: $0, baseURL: baseURL, openAIBaseURL: openAIURL) })
        }.value
    }

    func toggleCodingAgent(id: String, name: String) async {
        guard wiringBusyID == nil else { return }
        wiringBusyID = id
        errorNotice = nil
        statusNotice = nil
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
               let registered = door.apps.first(where: { $0.matches(apiKey: existing) }) {
                pass = existing
                _ = door.updateAppPolicy(registered.id) { $0.route = .pearl; $0.localOnly = false }
            } else {
                guard let created = await door.add("\(name) (Pearl)") else {
                    errorNotice = "Could not mint a Cloak localhost pass for \(name)."
                    return
                }
                pass = created
                if let createdApp = door.apps.first(where: { $0.matches(apiKey: created) }) {
                    _ = door.updateAppPolicy(createdApp.id) { $0.route = .pearl; $0.localOnly = false }
                }
            }
            _ = try AgentAutoWirer.wire(tool: DetectedCodingTool(id: id, name: name, path: "/usr/bin/env"), baseURL: door.baseURL, openAIBaseURL: door.address, apiKey: pass)
            wiredAgents.insert(id)
            statusNotice = "Wired \(name) to \(door.address) with an isolated cloak-… pass (Pearl API key never leaves Keychain)."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    private func estimateMicroUSD(modelID: String, prompt: Int?, completion: Int?) -> UInt64? {
        guard let model = effectiveModels.first(where: { $0.id == modelID }),
              let inRate = model.inputUsdPerMtok, let outRate = model.outputUsdPerMtok else { return nil }
        let inCost = Door.safeMicroUSD(tokens: prompt ?? 0, ratePerMillion: inRate)
        let outCost = Door.safeMicroUSD(tokens: completion ?? 0, ratePerMillion: outRate)
        let (sum, ov) = inCost.addingReportingOverflow(outCost)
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

    private func applyStreamFailureToConnectionState(code: String, status: Int, message: String) {
        if status == 402 { connectionState = .creditExhausted(message) }
        else if status == 401 { connectionState = .authFailed(message) }
        else if status == 403 && (code == "pearl_residency_mismatch" || code == "pearl_redirect_refused") {
            connectionState = .residencyBlocked(message)
        }
    }

    private func applyFailureToState(code: String, status: Int, message: String) {
        switch (status, code) {
        case (401, _), (_, "pearl_unauthorized"): connectionState = .authFailed(message)
        case (402, _), (_, "pearl_credit_exhausted"): connectionState = .creditExhausted(message)
        case (403, "pearl_profile_blocked"), (403, "security_profile_blocked"), (403, "offline_session"), (403, "offline_session_enforced"): connectionState = .profileBlocked(message)
        case (403, "pearl_residency_mismatch"), (_, "pearl_redirect_refused"): connectionState = .residencyBlocked(message)
        default: connectionState = .networkError(message)
        }
        catalogState = catalogState.snapshot.map { .stale($0, reason: message) } ?? .failed(message)
    }
}

/// Owned, lock-protected reservation handle that settles `pearl.settle_turn` by value
/// even if the owning SwiftUI store or view deallocates mid-stream (SM-3).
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
        struct Params: Encodable, Sendable { let dataDir: String; let estimatedMicroUsd: UInt64 }
        let res: PearlTurnReservationDTO = try await CloakFFI.invokeDetached(
            "pearl.reserve_turn",
            params: Params(dataDir: dataDir, estimatedMicroUsd: estimatedMicroUSD)
        )
        return (PearlReservationHandle(dataDir: dataDir, reservationID: res.reservationId), res)
    }

    var wasSent: Bool {
        lock.withLock { sentToUpstream }
    }

    func markSent() {
        lock.withLock { sentToUpstream = true }
    }

    func settle(receipt: PearlUsageReceiptDTO?, sentToUpstream: Bool) async -> PearlTurnSettlementDTO? {
        let shouldSettle: Bool = lock.withLock {
            guard !settled else { return false }
            settled = true
            self.sentToUpstream = sentToUpstream
            return true
        }
        guard shouldSettle else { return nil }
        return await Self.invokeSettle(dataDir: dataDir, reservationID: reservationID, receipt: receipt, sentToUpstream: sentToUpstream)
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
        dataDir: String,
        reservationID: UInt64,
        receipt: PearlUsageReceiptDTO?,
        sentToUpstream: Bool
    ) async -> PearlTurnSettlementDTO? {
        struct Params: Encodable, Sendable {
            let dataDir: String
            let reservationId: UInt64
            let sentToUpstream: Bool
            let receipt: PearlUsageReceiptDTO?
        }
        return try? await CloakFFI.invokeDetached(
            "pearl.settle_turn",
            params: Params(dataDir: dataDir, reservationId: reservationID, sentToUpstream: sentToUpstream, receipt: receipt)
        )
    }
}
