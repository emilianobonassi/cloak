import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import CloakSupervisor
import CryptoKit
import Foundation
import Observation

@MainActor @Observable
final class PearlStore {
    static let supportedCodingAgents: [(id: String, name: String, summary: String)] = [
        ("opencode", "OpenCode", "OpenAI-compatible localhost coding agent"),
        ("aider", "Aider", "Terminal pair programmer over 127.0.0.1"),
        ("continue", "Continue", "IDE assistant routed via Cloak Door"),
        ("cline", "Cline", "Autonomous editor agent with local approval"),
    ]

    var profile = PearlConnectionProfileDTO()
    var hasAPIKey = false
    var keyDraft = ""
    var savingKey = false
    var connectionState: PearlConnectionState = .unconfigured
    var catalogState: PearlCatalogState = .idle
    var streamState: PearlStreamState = .idle
    var receipts: [PearlUsageReceiptDTO] = []
    var toolApprovals: [PearlToolApprovalItem] = []
    var lastValidation: PearlSchemaValidationResultDTO?
    var quarantinedNotice: String?

    var searchQuery = ""
    var capabilityFilter: PearlCapability?
    var promptDraft = ""
    var systemPromptDraft = ""
    var visionDataURIDraft = ""
    var jsonCandidateDraft = #"{"summary": "Ready", "confidence": 0.92}"#
    var jsonSchemaDraft = #"{"type":"object","required":["summary","confidence"],"properties":{"summary":{"type":"string","minLength":1},"confidence":{"type":"number","minimum":0,"maximum":1}},"additionalProperties":false}"#
    var toolNameDraft = "write_file"
    var toolArgsDraft = #"{"path":"notes.md","content":"Draft output"}"#

    var wiredAgents: Set<String> = []
    var wiringBusyID: String?
    var statusNotice: String?
    var errorNotice: String?

    @ObservationIgnored private var probeGen: UInt64 = 0
    @ObservationIgnored private var catalogGen: UInt64 = 0
    @ObservationIgnored private var sendGen: UInt64 = 0
    @ObservationIgnored private var activeSendTask: Task<Void, Never>?

    private var dataDir: String { Launch.layout.support.path }
    var effectiveModels: [PearlModelRecordDTO] { catalogState.snapshot?.models ?? [] }

    var spentTodayMicroUSD: UInt64 {
        let today = Calendar.current.startOfDay(for: .now)
        return receipts
            .filter { $0.timestamp >= today }
            .compactMap(\.estimatedMicroUsd)
            .reduce(0) { acc, next in
                let (sum, ov) = acc.addingReportingOverflow(next)
                return ov ? .max : sum
            }
    }

    func loadInitial(settings: AppSettings) async {
        do {
            let state: PearlPersistedStateDTO = try await CloakFFI.invokeDetached(
                "pearl.load_state",
                params: CloakFFIDataDirParams(dataDir: dataDir)
            )
            profile = state.profile
            receipts = state.recentReceipts
            quarantinedNotice = state.quarantinedCorruptPath.map {
                "Previous Pearl state file was corrupt and quarantined to \($0)."
            }
            if let cached = state.cachedCatalog { catalogState = .loaded(cached) }
            syncSettingsFromProfile(settings)
        } catch {
            errorNotice = error.localizedDescription
        }
        await refreshKeyStatus(settings: settings)
        await refreshWiringStatuses()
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
        } else if case .unconfigured = connectionState, let snap = catalogState.snapshot {
            connectionState = .connected(modelCount: snap.models.count, latencyMs: 1, host: snap.endpointOrigin)
        } else if case .profileBlocked = connectionState {
            connectionState = catalogState.snapshot.map { .connected(modelCount: $0.models.count, latencyMs: 1, host: $0.endpointOrigin) } ?? .unconfigured
        }
    }

    func saveAPIKey(settings: AppSettings) async {
        let trimmed = keyDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !savingKey else { return }
        await mutateKeychain {
            try await ProviderKeychain.pearl.store(trimmed)
            keyDraft = ""
            hasAPIKey = true
            statusNotice = "Saved Pearl API key in macOS Keychain."
            await testConnectionAndRefreshCatalog(settings: settings)
        }
    }

    func removeAPIKey(settings: AppSettings) async {
        guard !savingKey else { return }
        await mutateKeychain {
            try await ProviderKeychain.pearl.remove()
            hasAPIKey = false
            connectionState = .unconfigured
            catalogState = .idle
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

    func saveProfile(settings: AppSettings) async {
        errorNotice = nil
        statusNotice = nil
        if profile.residency == .enterpriseCustom,
           let err = PearlFormatting.validateCustomHTTPSURL(profile.customBaseUrl ?? "") {
            connectionState = .residencyBlocked(err)
            errorNotice = err
            return
        }
        struct Params: Encodable, Sendable { let dataDir: String; let profile: PearlConnectionProfileDTO }
        do {
            let updated: PearlPersistedStateDTO = try await CloakFFI.invokeDetached(
                "pearl.save_profile",
                params: Params(dataDir: dataDir, profile: profile)
            )
            profile = updated.profile
            if updated.cachedCatalog == nil { catalogState = .idle }
            syncSettingsFromProfile(settings)
            AppDelegate.current?.door.invalidateModelsCache(route: .pearl)
            AppDelegate.current?.turnDoor()
            statusNotice = "Saved Pearl residency & policy (\(profile.residency.shortBadge))."
        } catch {
            errorNotice = error.localizedDescription
        }
    }

    func selectModel(_ modelID: String, settings: AppSettings) async {
        profile.selectedModelId = modelID
        settings.setCompatModel(modelID, for: .pearl)
        await saveProfile(settings: settings)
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
        if profile.residency == .enterpriseCustom,
           let err = PearlFormatting.validateCustomHTTPSURL(profile.customBaseUrl ?? "") {
            connectionState = .residencyBlocked(err)
            return
        }
        probeGen &+= 1
        catalogGen &+= 1
        let (myProbe, myCatalog) = (probeGen, catalogGen)
        connectionState = .probing(generation: myProbe)
        catalogState = .loading(generation: myCatalog)
        let started = ContinuousClock.now
        let residency = profile.residency
        let endpointOrigin = URL(string: profile.resolvedEndpointDisplay)?.host() ?? profile.resolvedEndpointDisplay
        struct ParseParams: Encodable, Sendable {
            let dataDir, bodyBase64, endpointOrigin, keyFingerprint: String
            let residency: PearlResidency
        }
        do {
            let raw = try await AppDelegate.compatDoorHTTP(route: .pearl, suffix: "/models", method: "GET", body: nil)
            guard myProbe == probeGen else { return }
            let elapsed = started.duration(to: .now)
            let ms = max(1, Int(elapsed.components.seconds * 1000 + elapsed.components.attoseconds / 1_000_000_000_000_000))
            let fp = (try? ProviderKeychain.pearl.key()).map { key in
                Data(SHA256.hash(data: Data(key.trimmingCharacters(in: .whitespacesAndNewlines).utf8)))
                    .prefix(6).map { String(format: "%02x", $0) }.joined()
            } ?? ""
            let snap: PearlCatalogSnapshotDTO = try await CloakFFI.invokeDetached(
                "pearl.parse_models",
                params: ParseParams(
                    dataDir: dataDir, bodyBase64: raw.base64EncodedString(),
                    endpointOrigin: endpointOrigin, keyFingerprint: fp, residency: residency
                )
            )
            guard myCatalog == catalogGen else { return }
            catalogState = .loaded(snap)
            connectionState = .connected(modelCount: snap.models.count, latencyMs: ms, host: snap.endpointOrigin)
            if let selected = profile.selectedModelId, !snap.models.contains(where: { $0.id == selected }) {
                statusNotice = "Previously selected model '\(selected)' is no longer in Pearl's live catalog. Choose an available model explicitly."
            }
        } catch let f as CloakDoor.Failure {
            guard myProbe == probeGen else { return }
            applyFailureToState(code: f.code, status: f.status, message: f.message)
        } catch {
            guard myProbe == probeGen else { return }
            connectionState = .networkError(error.localizedDescription)
            catalogState = catalogState.snapshot.map { .stale($0, reason: error.localizedDescription) } ?? .failed(error.localizedDescription)
        }
    }

    func sendPrompt(settings: AppSettings) async {
        errorNotice = nil
        let prompt = promptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty else { return }
        guard !settings.offlineSessionEnforced else {
            streamState = .failed(code: "offline_session_enforced", message: "Strict Offline Session is active — Pearl cloud requests are paused.", preCharge: true)
            return
        }
        guard settings.effectiveSecurityProfile.allowsTokenInference else {
            streamState = .failed(code: "pearl_profile_blocked", message: settings.effectiveSecurityProfile.refusalMessage(for: "Pearl"), preCharge: true)
            return
        }
        guard hasAPIKey else {
            streamState = .failed(code: "pearl_not_configured", message: "Save a Pearl API key first.", preCharge: true)
            return
        }
        guard let modelID = profile.selectedModelId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !modelID.isEmpty, effectiveModels.contains(where: { $0.id == modelID }) else {
            streamState = .failed(
                code: "pearl_model_not_found",
                message: "Select an available model from Pearl's live GET /models catalog before sending (zero fallback).",
                preCharge: true
            )
            return
        }
        if let visionErr = PearlFormatting.validateInlineVisionDataURI(visionDataURIDraft) {
            streamState = .failed(code: "pearl_bad_request", message: visionErr, preCharge: true)
            return
        }
        let secretHits = PrivacyShield.detectSecrets(in: prompt)
        if !secretHits.isEmpty {
            let kinds = Array(Set(secretHits.map(\.kind))).sorted().joined(separator: ", ")
            streamState = .failed(code: "secret_blocked", message: "Privacy Shield blocked detected secret(s): \(kinds).", preCharge: true)
            return
        }
        let sys = systemPromptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let estPromptTokens = max(1, (prompt.utf8.count + sys.utf8.count + 3) / 4)
        let estTurnMicroUSD = estimateMicroUSD(modelID: modelID, prompt: estPromptTokens, completion: 1_024) ?? 50_000
        if let capErr = PearlFormatting.checkLocalSpendCap(
            profile: profile,
            spentTodayMicroUSD: spentTodayMicroUSD,
            estimatedTurnMicroUSD: estTurnMicroUSD
        ) {
            streamState = .failed(code: "pearl_spend_cap_exceeded", message: capErr, preCharge: true)
            return
        }

        activeSendTask?.cancel()
        sendGen &+= 1
        let myGen = sendGen
        streamState = .preparing

        var messages: [[String: Any]] = sys.isEmpty ? [] : [["role": "system", "content": sys]]
        let visionURI = visionDataURIDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if !visionURI.isEmpty {
            messages.append(["role": "user", "content": [["type": "text", "text": prompt], ["type": "image_url", "image_url": ["url": visionURI]]]])
        } else {
            messages.append(["role": "user", "content": prompt])
        }
        guard let reqData = try? JSONSerialization.data(withJSONObject: ["model": modelID, "messages": messages, "stream": false]) else {
            streamState = .failed(code: "invalid_request", message: "Could not encode Pearl request.", preCharge: true)
            return
        }

        let residency = profile.residency
        let host = URL(string: profile.resolvedEndpointDisplay)?.host() ?? profile.resolvedEndpointDisplay
        let posture = profile.storePrompts
        activeSendTask = Task { [weak self] in
            guard let self else { return }
            do {
                let resData = try await AppDelegate.compatDoorHTTP(route: .pearl, suffix: "/chat/completions", method: "POST", body: reqData)
                guard !Task.isCancelled, self.sendGen == myGen else {
                    self.streamState = .clientStopped(content: "", reasoning: "")
                    return
                }
                let p = Self.parsePearlCompletion(resData)
                self.streamState = .completed(content: p.content, reasoning: p.reasoning, promptTokens: p.promptTokens, completionTokens: p.completionTokens, cachedTokens: p.cachedTokens)
                await self.recordReceipt(PearlUsageReceiptDTO(
                    residency: residency, endpointHost: host, modelId: modelID, upstreamRequestId: p.requestID,
                    promptTokens: p.promptTokens.map { UInt64(max(0, $0)) },
                    completionTokens: p.completionTokens.map { UInt64(max(0, $0)) },
                    cachedPromptTokens: p.cachedTokens.map { UInt64(max(0, $0)) },
                    reasoningTokens: p.reasoningTokens.map { UInt64(max(0, $0)) },
                    estimatedMicroUsd: self.estimateMicroUSD(modelID: modelID, prompt: p.promptTokens, completion: p.completionTokens),
                    status: "completed", storePromptsPosture: posture,
                    redactedSummary: "Completed via Pearl \(residency.shortBadge)"
                ))
            } catch is CancellationError {
                guard self.sendGen == myGen else { return }
                self.streamState = .clientStopped(content: "", reasoning: "")
            } catch let f as CloakDoor.Failure {
                guard self.sendGen == myGen else { return }
                self.streamState = .failed(code: f.code, message: f.message, preCharge: Door.isDefinitePreChargeCode(f.code, status: f.status))
                if f.status == 402 { self.connectionState = .creditExhausted(f.message) }
                else if f.status == 401 { self.connectionState = .authFailed(f.message) }
            } catch {
                guard self.sendGen == myGen else { return }
                self.streamState = .failed(code: "pearl_network_error", message: error.localizedDescription, preCharge: false)
            }
        }
    }

    func stopActiveRequest() {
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
        guard let schemaData = jsonSchemaDraft.data(using: .utf8),
              let schemaObj = try? JSONSerialization.jsonObject(with: schemaData) else {
            lastValidation = PearlSchemaValidationResultDTO(
                valid: false,
                errors: [PearlSchemaValidationErrorDTO(path: "$", message: "Schema must be valid JSON.")]
            )
            return
        }
        do {
            lastValidation = try await invokeRawFFI("pearl.validate_json", payload: ["candidate": jsonCandidateDraft, "schema": schemaObj])
        } catch {
            lastValidation = PearlSchemaValidationResultDTO(
                valid: false,
                errors: [PearlSchemaValidationErrorDTO(path: "$", message: error.localizedDescription)]
            )
        }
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
        guard let idx = toolApprovals.firstIndex(where: { $0.id == id }),
              toolApprovals[idx].status == .pendingApproval else { return }
        let item = toolApprovals[idx]
        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "Approve Pearl tool call '\(item.toolName)' (\(item.riskTier.label))",
                bypassGrace: true
            )
            if let currentIdx = toolApprovals.firstIndex(where: { $0.id == id }) {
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

    private func recordReceipt(_ receipt: PearlUsageReceiptDTO) async {
        receipts.insert(receipt, at: 0)
        if receipts.count > 1_000 { receipts.removeLast(receipts.count - 1_000) }
        struct Params: Encodable, Sendable { let dataDir: String; let receipt: PearlUsageReceiptDTO }
        struct Out: Decodable, Sendable { let recorded: Bool }
        _ = try? await CloakFFI.invokeDetached("pearl.record_receipt", params: Params(dataDir: dataDir, receipt: receipt)) as Out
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

    private static func parsePearlCompletion(_ data: Data) -> (content: String, reasoning: String, requestID: String?, promptTokens: Int?, completionTokens: Int?, cachedTokens: Int?, reasoningTokens: Int?) {
        guard let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return ("", "", nil, nil, nil, nil, nil)
        }
        let msg = ((root["choices"] as? [[String: Any]])?.first)?["message"] as? [String: Any]
        let content = (msg?["content"] as? String) ?? ""
        let reasoning = (msg?["reasoning"] as? String)
            ?? (msg?["reasoning_content"] as? String)
            ?? (msg?["reasoning_text"] as? String)
            ?? ((msg?["reasoning"] as? [String: Any]).flatMap { ($0["text"] as? String) ?? ($0["content"] as? String) })
            ?? ""
        let u = root["usage"] as? [String: Any]
        let cached = ((u?["prompt_tokens_details"] as? [String: Any])?["cached_tokens"] as? Int) ?? (u?["input_cache_read"] as? Int)
        let reasonTok = (u?["completion_tokens_details"] as? [String: Any])?["reasoning_tokens"] as? Int
        return (content, reasoning, root["id"] as? String, u?["prompt_tokens"] as? Int, u?["completion_tokens"] as? Int, cached, reasonTok)
    }
}
