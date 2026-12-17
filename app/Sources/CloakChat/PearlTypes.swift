import CloakControl
import Darwin
import Foundation

public enum PearlConstants {
    public static let globalBaseURL = "https://inference.pearlresearch.ai/v1"
    public static let euBaseURL = "https://inference-eu.pearlresearch.ai/v1"
    public static let dashboardURLString = "https://platform.pearlresearch.ai"
    public static let dashboardURL = URL(string: dashboardURLString)!
    public static let apiKeyPrefix = "sk-prl-infapi-"
    public static let maxCustomURLLength = 2048
}

public enum PearlResidency: String, CaseIterable, Identifiable, Codable, Hashable, Sendable {
    case global, enterpriseEu, enterpriseCustom
    public var id: Self { self }
    public var title: String {
        switch self {
        case .global: "Global (US / Global)"
        case .enterpriseEu: "Enterprise EU"
        case .enterpriseCustom: "Enterprise Custom HTTPS"
        }
    }
    public var shortBadge: String {
        switch self {
        case .global: "Global"
        case .enterpriseEu: "EU Residency"
        case .enterpriseCustom: "Custom HTTPS"
        }
    }
    public var defaultBaseURL: String? {
        self == .global ? PearlConstants.globalBaseURL : (self == .enterpriseEu ? PearlConstants.euBaseURL : nil)
    }
}

public enum PearlStorePromptsPosture: String, CaseIterable, Identifiable, Codable, Hashable, Sendable {
    case unknownUserDeclared, declaredOff, declaredOn
    public var id: Self { self }
    public var pickerTitle: String {
        switch self {
        case .unknownUserDeclared: "Unknown / verify in dashboard"
        case .declaredOff: "User declared Off"
        case .declaredOn: "User declared On"
        }
    }
    public var honestyLabel: String {
        switch self {
        case .unknownUserDeclared: "Store prompts: Unknown / user declared"
        case .declaredOff: "Store prompts: User declared Off (verify in Pearl dashboard)"
        case .declaredOn: "Store prompts: User declared On (verify in Pearl dashboard)"
        }
    }
}

public enum PearlCapability: String, CaseIterable, Identifiable, Codable, Hashable, Sendable {
    case chat, completions, vision, tools, reasoning, structuredJson
    public var id: Self { self }
    public var badgeLabel: String {
        switch self {
        case .chat: "Chat"
        case .completions: "Completions"
        case .vision: "Vision"
        case .tools: "Tools"
        case .reasoning: "Reasoning"
        case .structuredJson: "JSON Schema"
        }
    }
}

public struct PearlConnectionProfileDTO: Codable, Equatable, Sendable {
    public var residency: PearlResidency
    public var customBaseUrl: String?
    public var storePrompts: PearlStorePromptsPosture
    public var viaTor: Bool
    public var selectedModelId: String?
    public var maxConcurrency: UInt8
    public var dailySpendCapMicroUsd: UInt64
    public var sessionSpendCapMicroUsd: UInt64?
    public var perRequestCapMicroUsd: UInt64

    public init(
        residency: PearlResidency = .global, customBaseUrl: String? = nil,
        storePrompts: PearlStorePromptsPosture = .unknownUserDeclared, viaTor: Bool = false,
        selectedModelId: String? = nil, maxConcurrency: UInt8 = 4,
        dailySpendCapMicroUsd: UInt64 = 25_000_000, sessionSpendCapMicroUsd: UInt64 = 0,
        perRequestCapMicroUsd: UInt64 = 2_000_000
    ) {
        self.residency = residency
        self.customBaseUrl = customBaseUrl
        self.storePrompts = storePrompts
        self.viaTor = viaTor
        self.selectedModelId = selectedModelId
        self.maxConcurrency = maxConcurrency
        self.dailySpendCapMicroUsd = dailySpendCapMicroUsd
        self.sessionSpendCapMicroUsd = sessionSpendCapMicroUsd
        self.perRequestCapMicroUsd = perRequestCapMicroUsd
    }

    public var effectiveSessionCapMicroUsd: UInt64 { sessionSpendCapMicroUsd ?? 0 }

    public var resolvedEndpointDisplay: String {
        if let fixed = residency.defaultBaseURL { return fixed }
        let trimmed = customBaseUrl?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? "Not configured" : trimmed
    }
}

public struct PearlModelRecordDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let ownedBy: String?
    public let contextWindow: UInt64?
    public let maxOutputTokens: UInt64?
    public let quantization: String?
    public let inputUsdPerMtok: Double?
    public let outputUsdPerMtok: Double?
    public let capabilities: [PearlCapability]
    public let supportedParameters: [String]

    public var supportsVision: Bool { capabilities.contains(.vision) }
    public var supportsReasoning: Bool {
        capabilities.contains(.reasoning)
            || supportedParameters.contains("reasoning")
            || supportedParameters.contains("reasoning_effort")
    }
    public var supportsTopK: Bool { supportedParameters.contains("top_k") }
    public var supportsMinP: Bool { supportedParameters.contains("min_p") }

    enum CodingKeys: String, CodingKey {
        case id, ownedBy, contextWindow, maxOutputTokens, quantization
        case inputUsdPerMtok, outputUsdPerMtok, capabilities, supportedParameters
    }

    public init(
        id: String, ownedBy: String? = nil, contextWindow: UInt64? = nil,
        maxOutputTokens: UInt64? = nil, quantization: String? = nil,
        inputUsdPerMtok: Double? = nil, outputUsdPerMtok: Double? = nil,
        capabilities: [PearlCapability] = [.chat], supportedParameters: [String] = []
    ) {
        self.id = id
        self.ownedBy = ownedBy
        self.contextWindow = contextWindow
        self.maxOutputTokens = maxOutputTokens
        self.quantization = quantization
        self.inputUsdPerMtok = inputUsdPerMtok
        self.outputUsdPerMtok = outputUsdPerMtok
        self.capabilities = capabilities
        self.supportedParameters = supportedParameters
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        ownedBy = try c.decodeIfPresent(String.self, forKey: .ownedBy)
        contextWindow = try c.decodeIfPresent(UInt64.self, forKey: .contextWindow)
        maxOutputTokens = try c.decodeIfPresent(UInt64.self, forKey: .maxOutputTokens)
        quantization = try c.decodeIfPresent(String.self, forKey: .quantization)
        inputUsdPerMtok = try c.decodeIfPresent(Double.self, forKey: .inputUsdPerMtok)
        outputUsdPerMtok = try c.decodeIfPresent(Double.self, forKey: .outputUsdPerMtok)
        capabilities = try c.decodeIfPresent([PearlCapability].self, forKey: .capabilities) ?? [.chat]
        supportedParameters = try c.decodeIfPresent([String].self, forKey: .supportedParameters) ?? []
    }
}

public enum PearlOutputMode: String, CaseIterable, Identifiable, Codable, Hashable, Sendable {
    case text, jsonObject, validatedJson
    public var id: Self { self }

    public var title: String {
        switch self {
        case .text: "Text"
        case .jsonObject: "JSON"
        case .validatedJson: "Validated JSON (Cloak)"
        }
    }

    public var sendsJSONResponseFormat: Bool { self != .text }
}

public enum PearlReasoningEffort: String, CaseIterable, Identifiable, Codable, Hashable, Sendable {
    case defaultEffort, low, medium, high
    public var id: Self { self }

    public var title: String {
        switch self {
        case .defaultEffort: "Default"
        case .low: "Low"
        case .medium: "Medium"
        case .high: "High"
        }
    }

    public var apiValue: String? {
        switch self {
        case .defaultEffort: nil
        case .low: "low"
        case .medium: "medium"
        case .high: "high"
        }
    }
}

public struct PearlSamplingControls: Equatable, Sendable {
    public var topK: Int?
    public var minP: Double?
    public var reasoningEffort: PearlReasoningEffort

    public init(topK: Int? = nil, minP: Double? = nil, reasoningEffort: PearlReasoningEffort = .defaultEffort) {
        self.topK = topK
        self.minP = minP
        self.reasoningEffort = reasoningEffort
    }

    public var isDefault: Bool { topK == nil && minP == nil && reasoningEffort == .defaultEffort }

    public func extraRequestParameters() -> [String: Any] {
        var out: [String: Any] = [:]
        if let topK, topK > 0 { out["top_k"] = topK }
        if let minP, minP.isFinite, minP >= 0, minP <= 1 { out["min_p"] = minP }
        if let effort = reasoningEffort.apiValue { out["reasoning"] = ["effort": effort] }
        return out
    }
}

public struct PearlCatalogSnapshotDTO: Codable, Equatable, Sendable {
    public let residency: PearlResidency
    public let endpointOrigin: String
    public let keyFingerprintPrefix: String
    public let fetchedAt: Date
    public let models: [PearlModelRecordDTO]

    public init(
        residency: PearlResidency, endpointOrigin: String, keyFingerprintPrefix: String,
        fetchedAt: Date, models: [PearlModelRecordDTO]
    ) {
        self.residency = residency
        self.endpointOrigin = endpointOrigin
        self.keyFingerprintPrefix = keyFingerprintPrefix
        self.fetchedAt = fetchedAt
        self.models = models
    }
}

public struct PearlUsageReceiptDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let timestamp: Date
    public let residency: PearlResidency
    public let endpointHost: String
    public let modelId: String
    public let upstreamRequestId: String?
    public let promptTokens: UInt64?
    public let completionTokens: UInt64?
    public let cachedPromptTokens: UInt64?
    public let reasoningTokens: UInt64?
    public var estimatedMicroUsd: UInt64?
    public let status: String
    public let partialStream: Bool
    public let clientStopped: Bool
    public let storePromptsPosture: PearlStorePromptsPosture
    public let viaTor: Bool?
    public let latencyMs: UInt64?
    public let privacyMaskedCount: UInt32?
    public let redactedSummary: String

    public init(
        id: String = UUID().uuidString, timestamp: Date = .now, residency: PearlResidency,
        endpointHost: String, modelId: String, upstreamRequestId: String? = nil,
        promptTokens: UInt64? = nil, completionTokens: UInt64? = nil,
        cachedPromptTokens: UInt64? = nil, reasoningTokens: UInt64? = nil,
        estimatedMicroUsd: UInt64? = nil, status: String, partialStream: Bool = false,
        clientStopped: Bool = false, storePromptsPosture: PearlStorePromptsPosture = .unknownUserDeclared,
        viaTor: Bool = false, latencyMs: UInt64? = nil, privacyMaskedCount: UInt32 = 0,
        redactedSummary: String
    ) {
        self.id = id
        self.timestamp = timestamp
        self.residency = residency
        self.endpointHost = endpointHost
        self.modelId = modelId
        self.upstreamRequestId = upstreamRequestId
        self.promptTokens = promptTokens
        self.completionTokens = completionTokens
        self.cachedPromptTokens = cachedPromptTokens
        self.reasoningTokens = reasoningTokens
        self.estimatedMicroUsd = estimatedMicroUsd
        self.status = status
        self.partialStream = partialStream
        self.clientStopped = clientStopped
        self.storePromptsPosture = storePromptsPosture
        self.viaTor = viaTor
        self.latencyMs = latencyMs
        self.privacyMaskedCount = privacyMaskedCount
        self.redactedSummary = redactedSummary
    }

    public var isViaTor: Bool { viaTor ?? false }
    public var maskedCount: UInt32 { privacyMaskedCount ?? 0 }
    public var transportLabel: String { isViaTor ? "Tor · TLS 1.3" : "Direct HTTPS · TLS 1.3" }

    public func residencyVerified(customBaseURL: String?) -> Bool {
        let actual = endpointHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !actual.isEmpty else { return false }
        let base: String? = switch residency {
        case .global: PearlConstants.globalBaseURL
        case .enterpriseEu: PearlConstants.euBaseURL
        case .enterpriseCustom:
            customBaseURL.flatMap { PearlFormatting.validateCustomHTTPSURL($0) == nil ? $0 : nil }
        }
        return base.flatMap { URL(string: $0)?.host()?.lowercased() } == actual
    }
}

public struct PearlTelemetrySummaryDTO: Codable, Equatable, Sendable {
    public let avgLatencyMs: UInt64?
    public let cacheHitPct: UInt8?
    public let cachedTokensSaved: UInt64
    public let verifiedReceiptCount: Int
    public let totalReceiptCount: Int
    public let totalPrivacyMasked: UInt64
}

public struct PearlEgressPreviewDTO: Codable, Equatable, Sendable {
    public let allowed: Bool
    public let blockedSecrets: [String]
    public let maskedPiiCount: UInt32
    public let previewPrompt: String
    public let estimatedPromptTokens: UInt64
    public let estimatedMicroUsd: UInt64?
    public let estimatedCachedSavingsPct: UInt8?
    public let localAiMicroUsd: UInt64
    public let residencyHost: String
    public let viaTor: Bool
    public let transportLabel: String

    public init(
        allowed: Bool, blockedSecrets: [String] = [], maskedPiiCount: UInt32 = 0,
        previewPrompt: String, estimatedPromptTokens: UInt64 = 1, estimatedMicroUsd: UInt64? = nil,
        estimatedCachedSavingsPct: UInt8? = nil, localAiMicroUsd: UInt64 = 0,
        residencyHost: String, viaTor: Bool = false, transportLabel: String = "Direct HTTPS · TLS 1.3"
    ) {
        self.allowed = allowed
        self.blockedSecrets = blockedSecrets
        self.maskedPiiCount = maskedPiiCount
        self.previewPrompt = previewPrompt
        self.estimatedPromptTokens = estimatedPromptTokens
        self.estimatedMicroUsd = estimatedMicroUsd
        self.estimatedCachedSavingsPct = estimatedCachedSavingsPct
        self.localAiMicroUsd = localAiMicroUsd
        self.residencyHost = residencyHost
        self.viaTor = viaTor
        self.transportLabel = transportLabel
    }
}

public struct PearlDailySpendLedgerDTO: Codable, Equatable, Sendable {
    public var utcDay: String
    public var settledMicroUsd, settledTurns, conservativeFallbackTurns: UInt64

    public init(utcDay: String = "", settledMicroUsd: UInt64 = 0, settledTurns: UInt64 = 0, conservativeFallbackTurns: UInt64 = 0) {
        self.utcDay = utcDay
        self.settledMicroUsd = settledMicroUsd
        self.settledTurns = settledTurns
        self.conservativeFallbackTurns = conservativeFallbackTurns
    }
}

public struct PearlSpendSummaryDTO: Codable, Equatable, Sendable {
    public let utcDay: String
    public let settledTodayMicroUsd, inFlightReservedMicroUsd, effectiveTodayMicroUsd: UInt64
    public let sessionSettledMicroUsd, sessionEffectiveMicroUsd: UInt64?
    public let activeTurns: Int
    public let dailySpend: PearlDailySpendLedgerDTO
}

public struct PearlTurnReservationDTO: Codable, Equatable, Sendable {
    public let reservationId, reservedMicroUsd, settledTodayMicroUsd, inFlightReservedMicroUsd: UInt64
    public let utcDay: String
    public let activeTurns: Int
}

public struct PearlTurnSettlementDTO: Codable, Equatable, Sendable {
    public let reservationId, chargedMicroUsd, settledTodayMicroUsd, inFlightReservedMicroUsd: UInt64
    public let alreadySettled, usedConservativeFallback: Bool
    public let activeTurns, receiptCount: Int
    public let dailySpend: PearlDailySpendLedgerDTO
}

public struct PearlPersistedStateDTO: Codable, Equatable, Sendable {
    public var profile: PearlConnectionProfileDTO
    public var cachedCatalog: PearlCatalogSnapshotDTO?
    public var recentReceipts: [PearlUsageReceiptDTO]
    public var dailySpend: PearlDailySpendLedgerDTO?
    public var quarantinedCorruptPath: String?
}

public struct PearlGenerationTracker: Equatable, Sendable {
    public private(set) var probeGen: UInt64 = 0
    public private(set) var catalogGen: UInt64 = 0
    public private(set) var sendGen: UInt64 = 0
    public init() {}

    public mutating func beginProbe() -> (probe: UInt64, catalog: UInt64) {
        probeGen &+= 1
        catalogGen &+= 1
        return (probeGen, catalogGen)
    }
    public mutating func beginSend() -> UInt64 {
        sendGen &+= 1
        return sendGen
    }
    public mutating func invalidateSend() { sendGen &+= 1 }
    public mutating func invalidateAll() {
        probeGen &+= 1
        catalogGen &+= 1
        sendGen &+= 1
    }
    public func isCurrentProbe(_ gen: UInt64) -> Bool { probeGen == gen }
    public func isCurrentCatalog(_ gen: UInt64) -> Bool { catalogGen == gen }
    public func isCurrentSend(_ gen: UInt64) -> Bool { sendGen == gen }
}

public struct PearlTurnReconciler: Equatable, Sendable {
    public let reservationId, reservedMicroUsd: UInt64
    public private(set) var sentToUpstream = false
    public private(set) var settled = false

    public init(reservationId: UInt64, reservedMicroUsd: UInt64) {
        self.reservationId = reservationId
        self.reservedMicroUsd = reservedMicroUsd
    }
    public mutating func markSent() { sentToUpstream = true }

    public mutating func settle(actualMicroUsd: UInt64?, preChargeFailure: Bool) -> (chargeMicroUsd: UInt64, usedFallback: Bool)? {
        guard !settled else { return nil }
        settled = true
        if preChargeFailure && !sentToUpstream { return (0, false) }
        if let actual = actualMicroUsd, actual > 0 { return (actual, false) }
        return (reservedMicroUsd, reservedMicroUsd > 0)
    }
}

public struct PearlSchemaValidationErrorDTO: Codable, Equatable, Identifiable, Sendable {
    public let path: String
    public let message: String
    public var id: String { "\(path):\(message)" }

    public init(path: String, message: String) {
        self.path = path
        self.message = message
    }
}

public struct PearlSchemaValidationResultDTO: Codable, Equatable, Sendable {
    public let valid: Bool
    public let validatedBy: String
    public let errors: [PearlSchemaValidationErrorDTO]

    public init(valid: Bool, validatedBy: String = "Cloak", errors: [PearlSchemaValidationErrorDTO] = []) {
        self.valid = valid
        self.validatedBy = validatedBy
        self.errors = errors
    }
}

public enum PearlToolRiskTier: String, Codable, Equatable, Sendable {
    case readOnly, mutating, highRisk, secretBearing

    public var label: String {
        switch self {
        case .readOnly: "Read-only"
        case .mutating: "Mutating"
        case .highRisk: "High risk"
        case .secretBearing: "Secret blocked"
        }
    }
}

public struct PearlToolApprovalDecisionDTO: Codable, Equatable, Sendable {
    public let decision: String
    public let riskTier: PearlToolRiskTier?
    public let reason: String?
}

public struct PearlToolCallGateResultDTO: Codable, Equatable, Sendable {
    public let toolName: String
    public let canonicalArgsJson: String
    public let riskTier: PearlToolRiskTier
    public let decision: PearlToolApprovalDecisionDTO
    public let schemaErrors: [PearlSchemaValidationErrorDTO]
    public let detectedSecretKinds: [String]
}

// MARK: - Explicit Pearl State Machines (SM-15)

public enum PearlConnectionState: Equatable, Sendable {
    case unconfigured
    case keySaved
    case probing(generation: UInt64)
    case connected(modelCount: Int, latencyMs: Int, host: String)
    case authFailed(String)
    case creditExhausted(String)
    case residencyBlocked(String)
    case profileBlocked(String)
    case networkError(String)

    public var isConnected: Bool {
        if case .connected = self { return true }
        return false
    }

    public var badgeTitle: String {
        switch self {
        case .unconfigured: "Not connected"
        case .keySaved: "Key saved"
        case .probing: "Testing…"
        case .connected(let n, _, _): "Connected · \(PearlFormatting.formatCount(n, singular: "model", plural: "models"))"
        case .authFailed: "Auth error (401)"
        case .creditExhausted: "Credit exhausted (402)"
        case .residencyBlocked: "Residency blocked"
        case .profileBlocked: "Blocked by Profile"
        case .networkError: "Unavailable"
        }
    }
}

/// Deterministic human & UI action-graph guide for Pearl screens: surfaces the single
/// highest-priority blocker with direct 1-click unblock actions for every user state.
public struct PearlActionGuide: Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case offlineSession, profileBlocked, noAPIKey, authFailed, creditExhausted
        case residencyInvalid, residencyUnapplied, torStopped, catalogEmpty
        case modelRemoved(String), modelUnselected, spendCapReached, visionUnsupported, doorPaused
    }

    public let kind: Kind
    public let title: String
    public let detail: String
    public let isBlockingError: Bool

    public static func evaluate(
        offlineSession: Bool, allowsCloud: Bool, profileRefusalMessage: String, hasAPIKey: Bool,
        connectionState: PearlConnectionState, profile: PearlConnectionProfileDTO,
        residencyDraft: PearlResidency, customBaseURLDraft: String, torRunning: Bool,
        catalog: PearlCatalogSnapshotDTO?, spentTodayMicroUSD: UInt64,
        hasVisionAttachment: Bool, doorPaused: Bool = false, hasWiredAgents: Bool = false
    ) -> PearlActionGuide? {
        func g(_ k: Kind, _ t: String, _ d: String, err: Bool = false) -> PearlActionGuide {
            PearlActionGuide(kind: k, title: t, detail: d, isBlockingError: err)
        }
        func joinDetail(_ raw: String, _ suffix: String) -> String {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty || trimmed.lowercased().contains("platform.pearlresearch.ai") { return suffix }
            let ended = [".", "!", "?"].contains(where: { trimmed.hasSuffix($0) }) ? trimmed : "\(trimmed)."
            return "\(ended) \(suffix)"
        }
        if offlineSession {
            return g(.offlineSession, "Strict Offline Session is active",
                     "Pearl cloud requests are paused. Local JSON validation and tool-call checks still work offline.")
        }
        if !allowsCloud { return g(.profileBlocked, "Pearl requires All modes (Cloud allowed)", profileRefusalMessage) }
        if !hasAPIKey {
            return g(.noAPIKey, "Connect your Pearl account",
                     "1. Create an account & key at platform.pearlresearch.ai (prepaid USD, no crypto). 2. Paste key below.")
        }
        if case .authFailed(let msg) = connectionState {
            return g(.authFailed, "Pearl rejected your API key (HTTP 401)",
                     joinDetail(msg, "Replace your key below or create a new key at platform.pearlresearch.ai."), err: true)
        }
        if case .creditExhausted(let msg) = connectionState {
            return g(.creditExhausted, "Pearl prepaid credits exhausted (HTTP 402)",
                     joinDetail(msg, "Top up USD credits at platform.pearlresearch.ai, then click Re-test /models."), err: true)
        }
        if residencyDraft == .enterpriseCustom {
            let trimmed = customBaseURLDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if let err = PearlFormatting.validateCustomHTTPSURL(trimmed) {
                return g(.residencyInvalid, "Enterprise Custom URL needs a valid HTTPS endpoint", err, err: true)
            }
            if profile.residency != .enterpriseCustom || profile.customBaseUrl != trimmed {
                return g(.residencyUnapplied, "Unapplied Enterprise Custom endpoint",
                         "Click Apply to activate \(trimmed) before refreshing models or sending prompts.")
            }
        } else if case .residencyBlocked(let msg) = connectionState {
            return g(.residencyInvalid, "Residency endpoint rejected", msg, err: true)
        }
        if profile.viaTor && !torRunning {
            return g(.torStopped, "Tor is stopped",
                     "Pearl pauses instead of switching to direct HTTPS silently. Start Tor or switch Pearl to Direct HTTPS.")
        }
        let models = catalog?.models ?? []
        if models.isEmpty {
            return g(.catalogEmpty, "Load Pearl’s live model catalog",
                     "Your key is saved in Keychain. Fetch GET /models to load the live models on your endpoint.")
        }
        let sel = profile.selectedModelId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if sel.isEmpty {
            return g(.modelUnselected, "Select a Pearl model below",
                     "Choose a model explicitly from the live catalog below before sending (zero silent fallback).")
        }
        guard let selectedModel = models.first(where: { $0.id == sel }) else {
            return g(.modelRemoved(sel), "Selected model is no longer in the live catalog",
                     "‘\(sel)’ is unavailable on this endpoint. Choose an available model below or refresh GET /models.", err: true)
        }
        if profile.dailySpendCapMicroUsd > 0 && spentTodayMicroUSD >= profile.dailySpendCapMicroUsd {
            let spent = PearlFormatting.formatMicroUSD(spentTodayMicroUSD)
            let cap = PearlFormatting.formatMicroUSD(profile.dailySpendCapMicroUsd)
            return g(.spendCapReached, "Local daily spend cap reached",
                     "Estimated spend today (\(spent)) reached your \(cap) cap. Raise it below or wait for UTC midnight.")
        }
        if hasVisionAttachment && !selectedModel.supportsVision {
            return g(.visionUnsupported, "Selected model doesn’t advertise Vision",
                     "‘\(selectedModel.id)’ does not support images. Filter to Vision models or remove the image.")
        }
        if doorPaused && hasWiredAgents {
            return g(.doorPaused, "Cloak Incognito is paused",
                     "Wired coding agents cannot reach localhost Pearl routing until Cloak Incognito is resumed.")
        }
        return nil
    }
}

public enum PearlCatalogState: Equatable, Sendable {
    case idle
    case loading(generation: UInt64)
    case loaded(PearlCatalogSnapshotDTO)
    case stale(PearlCatalogSnapshotDTO, reason: String)
    case failed(String)

    public var snapshot: PearlCatalogSnapshotDTO? {
        switch self {
        case .loaded(let snap), .stale(let snap, _): snap
        case .idle, .loading, .failed: nil
        }
    }
}

public enum PearlStreamState: Equatable, Sendable {
    case idle
    case preparing
    case streaming(content: String, reasoning: String, emittedTokens: Bool)
    case completed(content: String, reasoning: String, promptTokens: Int?, completionTokens: Int?, cachedTokens: Int?)
    case partialStream(content: String, reasoning: String, reason: String)
    case clientStopped(content: String, reasoning: String)
    case failed(code: String, message: String, preCharge: Bool)

    public var isInFlight: Bool {
        switch self {
        case .preparing, .streaming: true
        default: false
        }
    }
}

public struct PearlToolApprovalItem: Identifiable, Equatable, Sendable {
    public enum Status: Equatable, Sendable {
        case pendingApproval, approved, denied, blocked(String)
    }

    public let id: UUID
    public let createdAt: Date
    public let toolName: String
    public let canonicalArgsJSON: String
    public let riskTier: PearlToolRiskTier
    public let reason: String
    public var status: Status

    public init(
        id: UUID = UUID(), createdAt: Date = .now, toolName: String, canonicalArgsJSON: String,
        riskTier: PearlToolRiskTier, reason: String, status: Status = .pendingApproval
    ) {
        self.id = id
        self.createdAt = createdAt
        self.toolName = toolName
        self.canonicalArgsJSON = canonicalArgsJSON
        self.riskTier = riskTier
        self.reason = reason
        self.status = status
    }
}

// MARK: - Deterministic Formatting, SSRF & Spend Cap Validation (/break-ui #7)

public enum PearlFormatting {
    private static let usdRateFormat = Decimal.FormatStyle.Currency(code: "USD").precision(.fractionLength(2...4))

    public static func formatCount(_ count: Int, singular: String, plural: String) -> String {
        let clamped = max(0, count)
        return "\(clamped.formatted(.number)) \(clamped == 1 ? singular : plural)"
    }

    public static func formatLatencyMs(_ ms: Int) -> String {
        "\(max(1, ms).formatted(.number)) ms"
    }

    public static func formatMicroUSD(_ microUSD: UInt64?) -> String {
        guard let microUSD else { return "Pricing unknown" }
        return ArcUSDC(microUnits: microUSD).formattedUSD
    }

    public static func formatRatePerMillion(_ rate: Double?) -> String {
        guard let rate, rate.isFinite, rate >= 0 else { return "Pricing unknown" }
        return "\(Decimal(rate).formatted(usdRateFormat)) / 1M"
    }

    public static func formatPricingPair(input: Double?, output: Double?) -> String {
        guard let i = input, let o = output, i.isFinite, o.isFinite, i >= 0, o >= 0 else {
            return "Pricing unknown"
        }
        return "\(Decimal(i).formatted(usdRateFormat)) in · \(Decimal(o).formatted(usdRateFormat)) out / 1M"
    }

    private static func formatTokenCount(_ tokens: UInt64?, suffix: String) -> String? {
        guard let tokens, tokens > 0 else { return nil }
        if tokens >= 1_000_000 { return "\((Decimal(tokens) / 1_000_000).formatted(.number.precision(.fractionLength(1))))M \(suffix)" }
        if tokens >= 1_000 { return "\((tokens / 1_000).formatted(.number))K \(suffix)" }
        return "\(tokens.formatted(.number)) \(suffix)"
    }

    public static func formatContextWindow(_ tokens: UInt64?) -> String? { formatTokenCount(tokens, suffix: "ctx") }
    public static func formatMaxOutputTokens(_ tokens: UInt64?) -> String? { formatTokenCount(tokens, suffix: "out") }

    public static func validateRequestCapabilities(
        model: PearlModelRecordDTO,
        hasVisionImage: Bool,
        controls: PearlSamplingControls
    ) -> String? {
        func noCap(_ c: String) -> String { "Model '\(model.id)' does not advertise \(c) support in Pearl's live GET /models catalog." }
        if hasVisionImage && !model.supportsVision { return noCap("vision") }
        if controls.topK != nil && !model.supportsTopK { return noCap("'top_k'") }
        if controls.minP != nil && !model.supportsMinP { return noCap("'min_p'") }
        if controls.reasoningEffort != .defaultEffort && !model.supportsReasoning { return noCap("'reasoning' effort") }
        return nil
    }

    /// Extracts raw JSON payload from model output, stripping optional markdown ```json ... ``` fences.
    public static func extractJSONCandidate(from raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("```") else { return trimmed }
        var lines = trimmed.components(separatedBy: .newlines)
        if !lines.isEmpty { lines.removeFirst() }
        if let last = lines.last, last.trimmingCharacters(in: .whitespaces).hasPrefix("```") {
            lines.removeLast()
        }
        return lines.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public static func parseUSDToMicroUSD(_ raw: String) -> UInt64? {
        let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "$", with: "")
        guard !cleaned.isEmpty, let value = Double(cleaned), value.isFinite, value >= 0 else { return nil }
        let micro = (value * 1_000_000.0).rounded()
        guard micro.isFinite, micro <= Double(UInt64.max / 2) else { return nil }
        return UInt64(micro)
    }

    public static func formatMicroUSDPlain(_ microUSD: UInt64) -> String {
        let usd = Double(microUSD) / 1_000_000.0
        return String(format: "%.2f", usd)
    }

    public static func clampedSpendProgress(spentMicroUSD: UInt64, capMicroUSD: UInt64) -> Double {
        guard capMicroUSD > 0 else { return 0 }
        let ratio = Double(spentMicroUSD) / Double(capMicroUSD)
        return ratio.isFinite ? min(1.0, max(0.0, ratio)) : 1.0
    }

    public static func formatRelativeTimestamp(_ date: Date, now: Date = .now) -> String {
        guard date.timeIntervalSince1970 > 0 else { return "Unknown" }
        let delta = now.timeIntervalSince(date)
        if abs(delta) < 60 { return "just now" }
        if delta > 0 && delta < 3_600 { return "\(Int(delta / 60))m ago" }
        if delta > 0 && delta < 86_400 { return "\(Int(delta / 3_600))h ago" }
        if delta > 0 && delta < 7 * 86_400 { return "\(Int(delta / 86_400))d ago" }
        return date.formatted(date: .abbreviated, time: .shortened)
    }

    private static func isDisallowedIPv4(_ b: (UInt8, UInt8, UInt8, UInt8)) -> Bool {
        let cgnat = b.0 == 100 && (b.1 & 0xC0) == 64
        let bench = b.0 == 198 && (b.1 == 18 || b.1 == 19)
        let doc = (b.0 == 192 && b.1 == 0 && b.2 == 2)
            || (b.0 == 198 && b.1 == 51 && b.2 == 100)
            || (b.0 == 203 && b.1 == 0 && b.2 == 113)
        return b.0 == 0 || b.0 == 10 || b.0 == 127
            || (b.0 == 169 && b.1 == 254)
            || (b.0 == 172 && (16...31).contains(b.1))
            || (b.0 == 192 && b.1 == 168)
            || b.0 >= 224 || cgnat || bench || doc
    }

    public static func validateCustomHTTPSURL(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= PearlConstants.maxCustomURLLength else {
            return "Custom Pearl URL must be between 1 and 2,048 characters."
        }
        if trimmed.contains("..") || trimmed.lowercased().contains("%2e%2e") {
            return "Custom Pearl URL cannot contain path traversal segments."
        }
        guard let comps = URLComponents(string: trimmed), comps.scheme?.lowercased() == "https",
              let rawHost = comps.host?.lowercased(), !rawHost.isEmpty else {
            return "Enterprise Custom endpoint must be a valid HTTPS URL."
        }
        if comps.user != nil || comps.password != nil { return "Custom Pearl URL cannot contain embedded credentials." }
        if comps.query != nil || comps.fragment != nil { return "Custom Pearl base URL cannot include query parameters or fragments." }
        let host = (rawHost.hasPrefix("[") && rawHost.hasSuffix("]")) ? String(rawHost.dropFirst().dropLast()) : rawHost
        if host.isEmpty || host.contains("%") || host.contains("[") || host.contains("]") {
            return "Custom Pearl URL contains an invalid or zone-scoped host."
        }
        let norm = host.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        if norm.isEmpty || norm == "localhost" || norm.hasSuffix(".localhost")
            || norm.hasSuffix(".local") || norm.hasSuffix(".internal") {
            return "Custom Pearl URL cannot target localhost or local-network hosts."
        }
        var v4 = in_addr()
        if inet_pton(AF_INET, norm, &v4) == 1 || inet_aton(norm, &v4) != 0 {
            let bytes = withUnsafeBytes(of: v4.s_addr) { ($0[0], $0[1], $0[2], $0[3]) }
            return isDisallowedIPv4(bytes) ? "Custom Pearl URL cannot target private, loopback, CGNAT, or reserved IPv4 addresses." : nil
        }
        var v6 = in6_addr()
        if inet_pton(AF_INET6, host, &v6) == 1 {
            let a = withUnsafeBytes(of: v6) { Array($0) }
            guard a.count == 16 else { return "Custom Pearl URL contains an invalid IPv6 host." }
            let z10 = a[0..<10].allSatisfy { $0 == 0 }
            let z12 = z10 && a[10] == 0 && a[11] == 0
            let blocked = (z12 && (a[12..<16].allSatisfy { $0 == 0 } || (a[12] == 0 && a[13] == 0 && a[14] == 0 && a[15] == 1)))
                || (a[0] & 0xFE) == 0xFC || (a[0] == 0xFE && (a[1] & 0xC0) == 0x80) || a[0] == 0xFF
                || ((z12 || (z10 && a[10] == 0xFF && a[11] == 0xFF)) && isDisallowedIPv4((a[12], a[13], a[14], a[15])))
            if blocked { return "Custom Pearl URL cannot target private, loopback, link-local, or IPv4-mapped local IPv6 addresses." }
        }
        return nil
    }

    public static func validateInlineVisionDataURI(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        guard trimmed.lowercased().hasPrefix("data:image/"), trimmed.contains(";base64,") else {
            return "Pearl vision images must be inline data:image/...;base64,... URIs (remote URLs are blocked)."
        }
        return trimmed.utf8.count > 2 * 1024 * 1024 ? "Inline vision image exceeds the 2 MiB size bound." : nil
    }

    public static func utcDayString(for date: Date = .now) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone(secondsFromGMT: 0) ?? .gmt
        let c = cal.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 1970, c.month ?? 1, c.day ?? 1)
    }

    public static func effectiveDailySpentMicroUSD(
        ledger: PearlDailySpendLedgerDTO, receipts: [PearlUsageReceiptDTO], inFlightReserved: UInt64 = 0, now: Date = .now
    ) -> UInt64 {
        let today = utcDayString(for: now)
        let settled: UInt64 = if ledger.utcDay == today {
            ledger.settledMicroUsd
        } else if ledger.utcDay.isEmpty {
            receipts.filter { utcDayString(for: $0.timestamp) == today }.compactMap(\.estimatedMicroUsd)
                .reduce(0) { acc, next in
                    let (sum, ov) = acc.addingReportingOverflow(next)
                    return ov ? .max : sum
                }
        } else {
            0
        }
        let (total, ov) = settled.addingReportingOverflow(inFlightReserved)
        return ov ? .max : total
    }

    public static func checkLocalSpendCap(
        profile: PearlConnectionProfileDTO, spentTodayMicroUSD: UInt64, estimatedTurnMicroUSD: UInt64
    ) -> String? {
        if profile.perRequestCapMicroUsd > 0 && estimatedTurnMicroUSD > profile.perRequestCapMicroUsd {
            let est = formatMicroUSD(estimatedTurnMicroUSD)
            let cap = formatMicroUSD(profile.perRequestCapMicroUsd)
            return "Estimated turn cost (\(est)) exceeds your Pearl per-request cap (\(cap))."
        }
        if profile.dailySpendCapMicroUsd > 0 {
            let (projected, overflow) = spentTodayMicroUSD.addingReportingOverflow(estimatedTurnMicroUSD)
            if overflow || projected > profile.dailySpendCapMicroUsd {
                let p = formatMicroUSD(overflow ? .max : projected)
                let cap = formatMicroUSD(profile.dailySpendCapMicroUsd)
                return "Projected Pearl daily spend (\(p)) exceeds your daily cap (\(cap))."
            }
        }
        return nil
    }

    public static func summarizeTelemetry(receipts: [PearlUsageReceiptDTO], customBaseURL: String?) -> PearlTelemetrySummaryDTO {
        func satAdd(_ a: UInt64, _ b: UInt64) -> UInt64 {
            let (sum, ov) = a.addingReportingOverflow(b)
            return ov ? .max : sum
        }
        let lats = receipts.compactMap { $0.latencyMs.flatMap { $0 > 0 ? $0 : nil } }
        let promptSum = receipts.reduce(UInt64(0)) { satAdd($0, $1.promptTokens ?? 0) }
        let cachedSum = receipts.reduce(UInt64(0)) { satAdd($0, $1.cachedPromptTokens ?? 0) }
        let verified = receipts.filter { $0.residencyVerified(customBaseURL: customBaseURL) }.count
        let masked = receipts.reduce(UInt64(0)) { satAdd($0, UInt64($1.maskedCount)) }
        let pct: UInt8? = (promptSum > 0 && cachedSum > 0) ? {
            let capped = min(cachedSum, promptSum)
            let (num, ov) = capped.multipliedReportingOverflow(by: 100)
            let raw = ov ? capped / max(1, promptSum / 100) : num / promptSum
            return UInt8(min(100, raw))
        }() : nil
        return PearlTelemetrySummaryDTO(
            avgLatencyMs: lats.isEmpty ? nil : max(1, lats.reduce(0, satAdd) / UInt64(lats.count)), cacheHitPct: pct,
            cachedTokensSaved: cachedSum, verifiedReceiptCount: verified,
            totalReceiptCount: receipts.count, totalPrivacyMasked: masked
        )
    }
}

public enum PearlRetryPolicy: Sendable {
    public static func parseRetryAfterSeconds(_ headerValue: String?) -> Int? {
        guard let raw = headerValue?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return nil }
        if let secs = Int(raw), secs >= 0 { return secs }
        let df = DateFormatter()
        df.locale = Locale(identifier: "en_US_POSIX")
        df.timeZone = TimeZone(secondsFromGMT: 0)
        df.dateFormat = "EEE, dd MMM yyyy HH:mm:ss zzz"
        return df.date(from: raw).map { max(1, Int(ceil($0.timeIntervalSinceNow))) }
    }

    public static func retryDelayMs(
        status: Int, code: String, retryAfterSecs: Int?, attempt: Int, emittedAnyToken: Bool
    ) -> UInt64? {
        guard !emittedAnyToken, (0..<2).contains(attempt),
              code != "pearl_tor_required", code != "pearl_redirect_refused" else { return nil }
        if status == 429 || code == "pearl_rate_limited" {
            return UInt64(min(30, max(1, retryAfterSecs ?? (attempt == 0 ? 1 : 3)))) * 1_000
        }
        if (500...599).contains(status) { return attempt == 0 ? 400 : 1_200 }
        return code == "pearl_network_error" ? (attempt == 0 ? 350 : 1_000) : nil
    }
}

/// Incremental UTF-8/line-safe OpenAI/Pearl SSE parser preserving reasoning deltas, cached tokens, and clean vs partial EOF.
public struct PearlSSEParser: Sendable {
    public enum Event: Equatable, Sendable {
        case delta(content: String, reasoning: String, requestID: String?)
        case usage(promptTokens: Int?, completionTokens: Int?, cachedTokens: Int?, reasoningTokens: Int?, requestID: String?)
        case done(finishReason: String?)
        case upstreamError(message: String)
    }

    private var byteBuffer = Data()
    public private(set) var sawDone = false
    public private(set) var sawFinishReason = false
    public private(set) var lastFinishReason: String?
    public private(set) var lastRequestID: String?

    public init() {}

    public var completedCleanly: Bool { sawDone || sawFinishReason }

    public mutating func push(_ chunk: Data) -> [Event] {
        guard !chunk.isEmpty else { return [] }
        byteBuffer.append(chunk)
        var events: [Event] = []
        while let nl = byteBuffer.firstIndex(of: 0x0A) {
            let lineData = byteBuffer[..<nl]
            byteBuffer.removeSubrange(...nl)
            if let line = String(data: lineData, encoding: .utf8) {
                events.append(contentsOf: pushLine(line))
            }
        }
        return events
    }

    public mutating func finish() -> [Event] {
        guard !byteBuffer.isEmpty else { return [] }
        let tail = byteBuffer
        byteBuffer.removeAll(keepingCapacity: false)
        guard let line = String(data: tail, encoding: .utf8) else { return [] }
        return pushLine(line)
    }

    public mutating func pushLine(_ rawLine: String) -> [Event] {
        let line = rawLine.trimmingCharacters(in: CharacterSet(charactersIn: "\r\n"))
        guard !line.isEmpty, !line.hasPrefix(":") else { return [] }
        let payload = line.hasPrefix("data:")
            ? line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            : (line.hasPrefix("{") ? line : "")
        if payload.isEmpty { return [] }
        if payload == "[DONE]" {
            sawDone = true
            return [.done(finishReason: lastFinishReason)]
        }
        guard let data = payload.data(using: .utf8),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [] }
        if let errObj = root["error"] as? [String: Any] {
            return [.upstreamError(message: (errObj["message"] as? String) ?? "Pearl stream error.")]
        }
        var out: [Event] = []
        if let id = root["id"] as? String, !id.isEmpty { lastRequestID = id }
        if let first = (root["choices"] as? [[String: Any]])?.first {
            let box = (first["delta"] as? [String: Any]) ?? (first["message"] as? [String: Any])
            let content = (box?["content"] as? String)
                ?? (box?["content"] as? [[String: Any]])?.compactMap { $0["text"] as? String }.joined() ?? ""
            let reasoning = Self.extractReasoning(from: box)
            if !content.isEmpty || !reasoning.isEmpty {
                out.append(.delta(content: content, reasoning: reasoning, requestID: lastRequestID))
            }
            if let reason = first["finish_reason"] as? String, !reason.isEmpty {
                sawFinishReason = true
                lastFinishReason = reason
            }
        }
        if let u = root["usage"] as? [String: Any] {
            let pt = (u["prompt_tokens"] as? NSNumber)?.intValue
            let ct = (u["completion_tokens"] as? NSNumber)?.intValue
            let cached = ((u["prompt_tokens_details"] as? [String: Any])?["cached_tokens"] as? NSNumber)?.intValue
                ?? (u["cache_read_input_tokens"] as? NSNumber)?.intValue
                ?? (u["input_cache_read"] as? NSNumber)?.intValue
            let rtok = ((u["completion_tokens_details"] as? [String: Any])?["reasoning_tokens"] as? NSNumber)?.intValue
            if pt != nil || ct != nil || cached != nil || rtok != nil {
                out.append(.usage(
                    promptTokens: pt, completionTokens: ct, cachedTokens: cached,
                    reasoningTokens: rtok, requestID: lastRequestID
                ))
            }
        }
        return out
    }

    private static func extractReasoning(from c: [String: Any]?) -> String {
        guard let c else { return "" }
        for k in ["reasoning", "reasoning_content", "reasoning_text"] {
            if let s = c[k] as? String, !s.isEmpty { return s }
        }
        if let obj = c["reasoning"] as? [String: Any] {
            for k in ["text", "content"] {
                if let s = obj[k] as? String, !s.isEmpty { return s }
            }
        }
        return ""
    }
}
