import CryptoKit
import Foundation

// MARK: - Malibu Public API Contracts (`https://api.malibu.tech/v1/*`)

public enum MalibuEndpoints {
    public static let apiOrigin = "https://api.malibu.tech"
    public static let statusURL = URL(string: "https://api.malibu.tech/v1/status")!
    public static let modelStatsURL = URL(string: "https://api.malibu.tech/v1/stats/models")!
    public static let modelsURL = URL(string: "https://api.malibu.tech/v1/models")!
    public static let hostPortalURL = URL(string: "https://malibu.tech/host")!
    public static let githubKeyStartURL = URL(string: "https://api.malibu.tech/auth/github/start")!
    public static let skillDocsURL = URL(string: "https://get.malibu.tech/skill.md")!
    public static let installScriptURL = URL(string: "https://get.malibu.tech/install.sh")!
    public static let uninstallScriptURL = URL(string: "https://get.malibu.tech/uninstall.sh")!
    public static let defaultChatModel = "glm-5.3-flash-uncensored"
    public static let maxModelIDLength = 160

    public static func sanitizeModelID(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: CharacterSet(charactersIn: " \t"))
        let utf8 = trimmed.utf8
        guard !utf8.isEmpty, utf8.count <= maxModelIDLength, trimmed != "cloak-local",
              utf8.allSatisfy(isAllowedModelByte)
        else { return defaultChatModel }
        return trimmed
    }

    private static func isAllowedModelByte(_ b: UInt8) -> Bool {
        (0x30...0x39).contains(b)
            || (0x41...0x5A).contains(b)
            || (0x61...0x7A).contains(b)
            || b == 0x2E || b == 0x5F || b == 0x3A || b == 0x2F || b == 0x40 || b == 0x2D
    }
}

public struct MalibuPoolSummary: Codable, Equatable, Sendable {
    public var totalProviders = 0
    public var ready = 0
    public var busy = 0
    public var degraded = 0
    public var draining = 0
    public var unavailable = 0

    enum CodingKeys: String, CodingKey {
        case totalProviders = "total_providers"
        case ready, busy, degraded, draining, unavailable
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        totalProviders = try c.decodeIfPresent(Int.self, forKey: .totalProviders) ?? 0
        ready = try c.decodeIfPresent(Int.self, forKey: .ready) ?? 0
        busy = try c.decodeIfPresent(Int.self, forKey: .busy) ?? 0
        degraded = try c.decodeIfPresent(Int.self, forKey: .degraded) ?? 0
        draining = try c.decodeIfPresent(Int.self, forKey: .draining) ?? 0
        unavailable = try c.decodeIfPresent(Int.self, forKey: .unavailable) ?? 0
    }

    public init() {}
}

public struct MalibuStatusModel: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let providerCount: Int
    public let readyProviderCount: Int
    public let totalSlots: Int
    public let slotsFree: Int
    public let maxContextTokens: Int?
    public let available: Bool

    enum CodingKeys: String, CodingKey {
        case id, available
        case providerCount = "provider_count"
        case readyProviderCount = "ready_provider_count"
        case totalSlots = "total_slots"
        case slotsFree = "slots_free"
        case maxContextTokens = "max_context_tokens"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        providerCount = try c.decodeIfPresent(Int.self, forKey: .providerCount) ?? 0
        readyProviderCount = try c.decodeIfPresent(Int.self, forKey: .readyProviderCount) ?? 0
        totalSlots = try c.decodeIfPresent(Int.self, forKey: .totalSlots) ?? 0
        slotsFree = try c.decodeIfPresent(Int.self, forKey: .slotsFree) ?? 0
        maxContextTokens = try c.decodeIfPresent(Int.self, forKey: .maxContextTokens)
        available = try c.decodeIfPresent(Bool.self, forKey: .available) ?? (readyProviderCount > 0)
    }
}

public struct MalibuStatusResponse: Codable, Equatable, Sendable {
    public let status: String
    public let degraded: Bool
    public let pool: MalibuPoolSummary
    public let models: [MalibuStatusModel]

    enum CodingKeys: String, CodingKey { case status, degraded, pool, models }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        status = try c.decodeIfPresent(String.self, forKey: .status) ?? "unknown"
        degraded = try c.decodeIfPresent(Bool.self, forKey: .degraded) ?? false
        pool = try c.decodeIfPresent(MalibuPoolSummary.self, forKey: .pool) ?? MalibuPoolSummary()
        models = try c.decodeIfPresent([MalibuStatusModel].self, forKey: .models) ?? []
    }
}

public struct MalibuModelStatRow: Decodable, Equatable, Identifiable, Sendable {
    public let model: String
    public let ttftP50Ms: Double?
    public let ttftP95Ms: Double?
    public let decodeTokPerSP50: Double?
    public let uptime24hPct: Double?
    public let cacheHitRatePct: Double?
    public let sampleCount24h: Int?
    public var id: String { model }

    enum CodingKeys: String, CodingKey {
        case model, id
        case ttftP50Ms = "ttft_p50_ms"
        case ttftP95Ms = "ttft_p95_ms"
        case decodeTokPerSP50 = "decode_tok_per_s_p50"
        case uptime24hPct = "uptime_24h_pct"
        case cacheHitRatePct = "cache_hit_rate_pct"
        case sampleCount24h = "sample_count_24h"
    }

    fileprivate init(model: String, raw: MalibuRawStatPayload) {
        self.model = model
        self.ttftP50Ms = raw.ttftP50Ms
        self.ttftP95Ms = raw.ttftP95Ms
        self.decodeTokPerSP50 = raw.decodeTokPerSP50
        self.uptime24hPct = raw.uptime24hPct
        self.cacheHitRatePct = raw.cacheHitRatePct
        self.sampleCount24h = raw.sampleCount24h
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        model = try c.decodeIfPresent(String.self, forKey: .model) ?? c.decode(String.self, forKey: .id)
        ttftP50Ms = try c.decodeIfPresent(Double.self, forKey: .ttftP50Ms)
        ttftP95Ms = try c.decodeIfPresent(Double.self, forKey: .ttftP95Ms)
        decodeTokPerSP50 = try c.decodeIfPresent(Double.self, forKey: .decodeTokPerSP50)
        uptime24hPct = try c.decodeIfPresent(Double.self, forKey: .uptime24hPct)
        cacheHitRatePct = try c.decodeIfPresent(Double.self, forKey: .cacheHitRatePct)
        sampleCount24h = try c.decodeIfPresent(Int.self, forKey: .sampleCount24h)
    }
}

private struct MalibuRawStatPayload: Decodable {
    let ttftP50Ms: Double?
    let ttftP95Ms: Double?
    let decodeTokPerSP50: Double?
    let uptime24hPct: Double?
    let cacheHitRatePct: Double?
    let sampleCount24h: Int?
    enum CodingKeys: String, CodingKey {
        case ttftP50Ms = "ttft_p50_ms"
        case ttftP95Ms = "ttft_p95_ms"
        case decodeTokPerSP50 = "decode_tok_per_s_p50"
        case uptime24hPct = "uptime_24h_pct"
        case cacheHitRatePct = "cache_hit_rate_pct"
        case sampleCount24h = "sample_count_24h"
    }
}

/// Decodes both live `api.malibu.tech/v1/stats/models` map format and legacy array format.
public struct MalibuModelStatsResponse: Decodable, Equatable, Sendable {
    public let models: [MalibuModelStatRow]
    enum CodingKeys: String, CodingKey { case models, data }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        if let map = try? c.decodeIfPresent([String: MalibuRawStatPayload].self, forKey: .models) {
            models = map.keys.sorted().compactMap { k in map[k].map { MalibuModelStatRow(model: k, raw: $0) } }
        } else if let m = try? c.decodeIfPresent([MalibuModelStatRow].self, forKey: .models) {
            models = m
        } else if let d = try? c.decodeIfPresent([MalibuModelStatRow].self, forKey: .data) {
            models = d
        } else {
            models = []
        }
    }
}

public struct MalibuHashVerification: Decodable, Equatable, Sendable {
    public let status: String?
    public let verifiedCount: Int?
    public let totalCount: Int?
    enum CodingKeys: String, CodingKey {
        case status
        case verifiedCount = "verified_count"
        case verifiedProviderCount = "verified_provider_count"
        case totalCount = "total_count"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        status = try c.decodeIfPresent(String.self, forKey: .status)
        verifiedCount = try c.decodeIfPresent(Int.self, forKey: .verifiedProviderCount)
            ?? c.decodeIfPresent(Int.self, forKey: .verifiedCount)
        totalCount = try c.decodeIfPresent(Int.self, forKey: .totalCount)
    }
}

public struct MalibuComputeIntegrity: Codable, Equatable, Sendable {
    public let status: String?
    public let note: String?
}

public struct MalibuRelayBlindEncryption: Decodable, Equatable, Sendable {
    public let status: String?
    public let scope: String?
    private struct EndpointFamilies: Decodable {
        struct ChatFamily: Decodable {
            let requiredMode: String?
            enum CodingKeys: String, CodingKey { case requiredMode = "required_mode" }
        }
        let chatCompletions: ChatFamily?
        enum CodingKeys: String, CodingKey { case chatCompletions = "chat_completions" }
    }
    enum CodingKeys: String, CodingKey {
        case status, scope
        case endpointFamilies = "endpoint_families"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        scope = try c.decodeIfPresent(String.self, forKey: .scope)
        let direct = try c.decodeIfPresent(String.self, forKey: .status)
        let nested = try c.decodeIfPresent(EndpointFamilies.self, forKey: .endpointFamilies)?
            .chatCompletions?.requiredMode
        status = direct ?? nested
    }
}

public struct MalibuModelCapabilities: Decodable, Equatable, Sendable {
    public let tools: Bool
    public let reasoning: Bool
    public let responseFormat: Bool
    public let vision: Bool
    enum CodingKeys: String, CodingKey {
        case tools, reasoning, vision
        case responseFormat = "response_format"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        tools = try c.decodeIfPresent(Bool.self, forKey: .tools) ?? false
        reasoning = try c.decodeIfPresent(Bool.self, forKey: .reasoning) ?? false
        responseFormat = try c.decodeIfPresent(Bool.self, forKey: .responseFormat) ?? false
        vision = try c.decodeIfPresent(Bool.self, forKey: .vision) ?? false
    }
}

public struct MalibuModelEntry: Decodable, Equatable, Identifiable, Sendable {
    public let id: String
    public let aliases: [String]
    public let ownedBy: String?
    public let capabilities: MalibuModelCapabilities?
    public let hashVerification: MalibuHashVerification?
    public let computeIntegrity: MalibuComputeIntegrity?
    public let relayBlindEncryption: MalibuRelayBlindEncryption?
    enum CodingKeys: String, CodingKey {
        case id, aliases, capabilities
        case ownedBy = "owned_by"
        case hashVerification = "hash_verification"
        case computeIntegrity = "compute_integrity"
        case relayBlindEncryption = "relay_blind_request_encryption"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        aliases = try c.decodeIfPresent([String].self, forKey: .aliases) ?? []
        ownedBy = try c.decodeIfPresent(String.self, forKey: .ownedBy)
        capabilities = try c.decodeIfPresent(MalibuModelCapabilities.self, forKey: .capabilities)
        hashVerification = try c.decodeIfPresent(MalibuHashVerification.self, forKey: .hashVerification)
        computeIntegrity = try c.decodeIfPresent(MalibuComputeIntegrity.self, forKey: .computeIntegrity)
        relayBlindEncryption = try c.decodeIfPresent(MalibuRelayBlindEncryption.self, forKey: .relayBlindEncryption)
    }
}

public struct MalibuModelsResponse: Decodable, Equatable, Sendable {
    public let data: [MalibuModelEntry]
    public let hashVerification: MalibuHashVerification?
    public let computeIntegrity: MalibuComputeIntegrity?
    public let relayBlindEncryption: MalibuRelayBlindEncryption?
    enum CodingKeys: String, CodingKey {
        case data
        case hashVerification = "hash_verification"
        case computeIntegrity = "compute_integrity"
        case relayBlindEncryption = "relay_blind_request_encryption"
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        data = try c.decodeIfPresent([MalibuModelEntry].self, forKey: .data) ?? []
        hashVerification = try c.decodeIfPresent(MalibuHashVerification.self, forKey: .hashVerification)
        computeIntegrity = try c.decodeIfPresent(MalibuComputeIntegrity.self, forKey: .computeIntegrity)
        relayBlindEncryption = try c.decodeIfPresent(MalibuRelayBlindEncryption.self, forKey: .relayBlindEncryption)
    }
}

/// Joins HF repo IDs from `/v1/status` to canonical buyer IDs from `/v1/models` and 24h stats.
public enum MalibuCatalogBridge {
    public struct JoinedModel: Equatable, Sendable {
        public let canonicalID: String
        public let entry: MalibuModelEntry?
        public let stats: MalibuModelStatRow?
    }

    public static func resolve(
        statusModelID: String,
        catalog: MalibuModelsResponse?,
        statsByModel: [String: MalibuModelStatRow]
    ) -> JoinedModel {
        let normStatus = statusModelID.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let tail = normStatus.split(separator: "/").last.map(String.init) ?? normStatus
        let entry = catalog?.data.first { m in
            let nid = m.id.lowercased()
            return nid == normStatus || m.aliases.contains { $0.lowercased() == normStatus }
                || (!nid.isEmpty && tail.hasPrefix(nid))
        }
        let canonical = entry?.id ?? statusModelID
        let stats = statsByModel[canonical] ?? statsByModel[statusModelID]
            ?? statsByModel.first { $0.key.lowercased() == canonical.lowercased() }?.value
            ?? statsByModel.first {
                let key = $0.key.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                return !key.isEmpty && tail.hasPrefix(key)
            }?.value
        return JoinedModel(canonicalID: canonical, entry: entry, stats: stats)
    }
}

/// Structured summary extracted from read-only `macprovider-cli` JSON diagnostics.
public struct MalibuHostCLISummary: Equatable, Sendable {
    public let running: Bool
    public let providerState: String?
    public let servedModel: String?
    public let recommendedModel: String?
    public let tier: String?
    public let activeSlots: Int?
    public let discoveredModelCount: Int?

    public static func parse(action: MalibuCLIAction, output: String) -> Self? {
        guard let data = output.data(using: .utf8),
              let raw = try? JSONSerialization.jsonObject(with: data)
        else { return nil }
        let dict = raw as? [String: Any] ?? [:]
        func str(_ keys: [String]) -> String? {
            keys.compactMap { (dict[$0] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
        }
        let state = str(["status", "state", "admission_status"])
        let running = (dict["running"] as? Bool)
            ?? state.map { ["ready", "running", "serving", "admitted"].contains($0.lowercased()) } ?? false
        let rec = str(["recommended_model", "recommendation", "best_model"])
            ?? ((dict["recommended"] as? [String: Any])?["id"] as? String)
        let discovered = action == .modelsDiscoverJSON
            ? ((dict["models"] as? [Any])?.count ?? (raw as? [Any])?.count) : nil
        return MalibuHostCLISummary(
            running: running,
            providerState: state,
            servedModel: str(["model", "active_model", "served_model", "selected_model"]),
            recommendedModel: rec,
            tier: str(["tier", "trust_tier", "provider_tier"]),
            activeSlots: (dict["active_slots"] as? Int) ?? (dict["slots_in_use"] as? Int),
            discoveredModelCount: discovered
        )
    }
}

// MARK: - Honest Integrity & Dual-Axis Economics Disclosures

public struct MalibuDisclosureSummary: Equatable, Sendable {
    public let contract: WorkHostDisclosureContract
    public var weightHashStatus: String { contract.trustBoundary.weightIntegrityStatus }
    public var computeIntegrityStatus: String { contract.trustBoundary.computeIntegrityStatus }
    public var relayBlindStatus: String { contract.trustBoundary.plaintextBoundaryStatus }
    public var attestationBoundaryNote: String { contract.trustBoundary.attestationBoundaryNote ?? Self.defaultAppAttestNote }
    public var isTEEVerified: Bool { contract.trustBoundary.isHardwareTEEVerified }
    public var usdcEarningsNotice: String { contract.economics.currencyAxisNotice }
    public var malibuPointsNotice: String { contract.economics.pointsAxisNotice ?? Self.defaultMalibuPointsNotice }
    public var creditsNotice: String { "\(usdcEarningsNotice) \(malibuPointsNotice)" }

    public static let defaultUSDCEarningsNotice =
        "USDC earnings are recorded per served work on Base Mainnet (chain 8453); payouts remain gated by coordinator beta flag (payoutsEnabled)."
    public static let defaultMalibuPointsNotice =
        "MALIBU beta points track Provisional/Trusted tier progress; held points are not released and have no withdrawals yet. No ROI or $/time claims."
    public static let defaultAppAttestNote =
        "macOS 27+ Apple App Attest binds to Malibu.app's bundle ID; Cloak never forges another app's attestation."

    private static let defaultEconomics = WorkDualAxisEconomics(
        currencyAxisLabel: "USDC Earnings (Base)",
        currencyAxisNotice: defaultUSDCEarningsNotice,
        pointsAxisLabel: "MALIBU (Beta Points)",
        pointsAxisNotice: defaultMalibuPointsNotice
    )

    public static let defaultOffline = MalibuDisclosureSummary(
        contract: WorkHostDisclosureContract(
            networkId: "malibu",
            trustBoundary: WorkTrustBoundaryDisclosure(
                weightIntegrityStatus: "Unknown (offline)",
                computeIntegrityStatus: "Unavailable (no cryptographic compute proof)",
                plaintextBoundaryStatus: "Unavailable (serving hosts see request plaintext)",
                attestationBoundaryNote: defaultAppAttestNote,
                isHardwareTEEVerified: false
            ),
            economics: defaultEconomics
        )
    )

    public static func evaluate(from models: MalibuModelsResponse?) -> Self {
        guard let models else { return .defaultOffline }
        let hashRaw = models.hashVerification?.status ?? models.data.compactMap { $0.hashVerification?.status }.first ?? "unreported"
        let computeRaw = models.computeIntegrity?.status ?? models.data.compactMap { $0.computeIntegrity?.status }.first ?? "unavailable"
        let relayRaw = models.relayBlindEncryption?.status
            ?? models.data.compactMap { $0.relayBlindEncryption?.status }.first
            ?? "required_unavailable"
        let weightLabel = hashRaw == "all_verified" ? "Weight hashes verified (model files only)" : "Weight hash status: \(hashRaw)"
        let computeLabel = computeRaw == "unavailable"
            ? "Unavailable (weight hashes do not prove honest compute)"
            : "Compute integrity: \(computeRaw) (unverified by Cloak)"
        let relayLabel = relayRaw.contains("unavailable")
            ? "Relay-blind unavailable on direct API (serving hosts see plaintext; Cloak Privacy Shield scrubs prompts before sending)"
            : "Relay-blind: \(relayRaw) (serving hosts still see plaintext; Cloak Privacy Shield scrubs prompts before sending)"
        return MalibuDisclosureSummary(
            contract: WorkHostDisclosureContract(
                networkId: "malibu",
                trustBoundary: WorkTrustBoundaryDisclosure(
                    weightIntegrityStatus: weightLabel,
                    computeIntegrityStatus: computeLabel,
                    plaintextBoundaryStatus: relayLabel,
                    attestationBoundaryNote: defaultAppAttestNote,
                    isHardwareTEEVerified: false
                ),
                economics: defaultEconomics
            )
        )
    }
}

// MARK: - Redacting Invite Parser & CLI / Installer Contracts

public struct MalibuParsedInvite: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let normalizedKey: String
    public var description: String { "[REDACTED_MALIBU_INVITE]" }
    public var debugDescription: String { "[REDACTED_MALIBU_INVITE]" }

    public static func parse(_ rawInput: String) -> Result<MalibuParsedInvite, MalibuInviteError> {
        let trimmed = rawInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .failure(.empty) }
        let bad = trimmed.unicodeScalars.contains {
            CharacterSet.controlCharacters.contains($0) || CharacterSet.whitespacesAndNewlines.contains($0)
        }
        guard !bad else { return .failure(.invalidFormat) }

        let lower = trimmed.lowercased()
        let candidate: String
        if lower.hasPrefix("https://") || lower.hasPrefix("http://") || lower.hasPrefix("malibu.tech/") {
            let withScheme = lower.hasPrefix("http") ? trimmed : "https://\(trimmed)"
            guard let url = URL(string: withScheme), let host = url.host()?.lowercased(),
                  host == "malibu.tech" || host == "www.malibu.tech" else { return .failure(.wrongHost) }
            guard let fragment = url.fragment, !fragment.isEmpty else { return .failure(.missingInviteFragment) }
            candidate = fragment.hasPrefix("/") ? String(fragment.dropFirst()) : fragment
        } else {
            candidate = trimmed
        }

        let okChars = candidate.unicodeScalars.allSatisfy {
            ($0.value >= 48 && $0.value <= 57) || ($0.value >= 65 && $0.value <= 90)
                || ($0.value >= 97 && $0.value <= 122) || $0 == "-" || $0 == "_"
        }
        guard candidate.hasPrefix("MAL1-"), candidate.count >= 20, candidate.count <= 160, okChars else {
            return .failure(.invalidFormat)
        }
        return .success(MalibuParsedInvite(normalizedKey: candidate))
    }
}

public enum MalibuInviteError: Error, Equatable, Sendable, LocalizedError {
    case empty, wrongHost, missingInviteFragment, invalidFormat, keychainFailure(String)
    public var errorDescription: String? {
        switch self {
        case .empty: "Paste a Malibu provider invite link (malibu.tech/j#/MAL1-...) or MAL1-... key."
        case .wrongHost: "Invite link must point to malibu.tech."
        case .missingInviteFragment: "Invite link is missing the #/MAL1-... key fragment."
        case .invalidFormat: "Invite must be a valid MAL1-... provider key or malibu.tech/j#/MAL1-... link."
        case .keychainFailure(let msg): "Could not store invite in macOS Keychain: \(msg)"
        }
    }
}

public enum MalibuCLIAction: String, CaseIterable, Identifiable, Sendable {
    case version, statusJSON, doctorOffline, doctorReportJSON, modelsDiscoverJSON, autotuneCheckJSON, updateCheck
    public var id: String { rawValue }
    public var isOfflineSafe: Bool { self == .version || self == .doctorOffline }
    public var title: String {
        switch self {
        case .version: "CLI Version"
        case .statusJSON: "Host Status"
        case .doctorOffline: "Offline Doctor"
        case .doctorReportJSON: "Doctor Report"
        case .modelsDiscoverJSON: "Discover Models"
        case .autotuneCheckJSON: "Autotune Check"
        case .updateCheck: "Check Update"
        }
    }
    public var arguments: [String] {
        switch self {
        case .version: ["--version"]
        case .statusJSON: ["status", "--json"]
        case .doctorOffline: ["doctor", "--offline"]
        case .doctorReportJSON: ["doctor", "report", "--json"]
        case .modelsDiscoverJSON: ["models", "discover", "--json"]
        case .autotuneCheckJSON: ["autotune", "--recommend", "--check-only", "--no-submit-hardware-evidence", "--json"]
        case .updateCheck: ["update", "--check"]
        }
    }
}

public enum MalibuScriptKind: String, CaseIterable, Identifiable, Sendable {
    case install, uninstall
    public var id: String { rawValue }
    public var title: String { self == .install ? "Install Malibu Host" : "Uninstall Malibu Host" }
    public var pinnedURL: URL { self == .install ? MalibuEndpoints.installScriptURL : MalibuEndpoints.uninstallScriptURL }
    public var stagedFilename: String { self == .install ? "malibu-install.sh" : "malibu-uninstall.sh" }
    public var dryRunArguments: [String] { ["--dry-run"] }
    public var dryRunEnvironment: [String: String] { self == .install ? [:] : ["MACPROVIDER_NO_PROMPT": "1"] }
}

public struct MalibuStagedScript: Equatable, Sendable {
    public let kind: MalibuScriptKind
    public let sourceURL: URL
    public let stagedPath: String
    public let byteCount: Int
    public let sha256Hex: String
    public let syntaxCheckPassed: Bool
    public let syntaxCheckOutput: String
    public let dryRunOutput: String?
    public let previewLines: String
    public let fetchedAt: Date

    public init(
        kind: MalibuScriptKind, sourceURL: URL, stagedPath: String, byteCount: Int, sha256Hex: String,
        syntaxCheckPassed: Bool, syntaxCheckOutput: String, dryRunOutput: String? = nil,
        previewLines: String, fetchedAt: Date = .now
    ) {
        self.kind = kind
        self.sourceURL = sourceURL
        self.stagedPath = stagedPath
        self.byteCount = byteCount
        self.sha256Hex = sha256Hex
        self.syntaxCheckPassed = syntaxCheckPassed
        self.syntaxCheckOutput = syntaxCheckOutput
        self.dryRunOutput = dryRunOutput
        self.previewLines = previewLines
        self.fetchedAt = fetchedAt
    }

    public var canExecuteVerified: Bool { syntaxCheckPassed && byteCount > 0 && sha256Hex.count == 64 }
}

public enum MalibuHostResolver {
    public static let developerIDPolicy = DeveloperIDTrustPolicy(
        teamIdentifier: "YF7XNRJUG4",
        signingIdentifier: "live.malibu.provider.cli",
        requireHardenedRuntime: true
    )

    public static let candidates: [WorkBinaryCandidate] = [
        .relativeToHome("macprovider/macprovider-cli", requireOwnerPrivateChainUnderHome: true),
        .relativeToHome(".local/bin/macprovider-cli", requireOwnerPrivateChainUnderHome: true),
        .relativeToHome(".local/bin/malibu-cli", requireOwnerPrivateChainUnderHome: true),
        .absolutePath("/Applications/Malibu.app/Contents/MacOS/macprovider-cli"),
        .absolutePath("/opt/homebrew/bin/malibu-cli"),
        .absolutePath("/usr/local/bin/malibu-cli"),
    ]

    public static func controlSocketURL(temporaryDirectory: URL = FileManager.default.temporaryDirectory) -> URL {
        temporaryDirectory.appendingPathComponent("macprovider-cli/ctl.sock")
    }

    public static func resolve(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        expectedUID: uid_t = geteuid(),
        codesignValidator: VerifiedBinaryResolver.CodesignValidator = { url, policy in policy.validateBinary(at: url) }
    ) -> WorkBinaryProbeResult {
        VerifiedBinaryResolver.resolve(
            candidates: candidates,
            codesign: .developerID(developerIDPolicy),
            homeDirectory: homeDirectory,
            expectedUID: expectedUID,
            codesignValidator: codesignValidator
        )
    }
}

public enum MalibuInstallExitClassifier {
    private static let exitCatalog: [Int32: (category: String, retryable: Bool, message: String, nextAction: String)] = [
        8: ("developer_tools_required", true, "This Mac needs a working python3 or Apple Command Line Developer Tools to finish Malibu setup.", "Check network connectivity or install Apple Command Line Tools (`xcode-select --install`), then retry."),
        20: ("referral_required", true, "A Malibu provider invite key (MAL1-…) is required to join right now.", "Save your invite key in macOS Keychain above and re-run the verified installer."),
        21: ("referral_invalid", true, "The supplied Malibu invite key was rejected as invalid.", "Re-paste a valid malibu.tech/j#/MAL1-… invite link into Keychain and retry."),
        22: ("referral_expired", false, "This Malibu invite key has expired.", "Request a fresh invite key from the sender."),
        23: ("referral_revoked", false, "This Malibu invite key was revoked.", "Request a different invite key from the sender."),
        24: ("referral_exhausted", false, "This Malibu invite key has no redemptions remaining.", "Request a new single-use invite key."),
        25: ("referral_conflict", false, "This provider identity is already bound to a different referral attempt.", "Retry with the original invite key or contact Malibu support."),
        26: ("referral_rate_limited", true, "Too many referral attempts were submitted.", "Wait before retrying."),
        27: ("referral_unavailable", true, "Invite setup is temporarily unavailable on the Malibu coordinator. Your provider identity is preserved.", "Retry later."),
        28: ("repair_evidence_missing", true, "Existing Malibu install could not be verified for repair. Your provider identity was not changed.", "Inspect existing provider diagnostics before attempting repair again."),
        30: ("no_paid_model_available", true, "Couldn't confirm a paid MLX model on this Mac after several tries — nothing was changed.", "Retry after freeing memory, or run as a donor node via Malibu's host portal."),
    ]

    public static func classify(exitCode: Int32, repairExistingInstall: Bool = false) -> WorkInstallExitClassification? {
        guard exitCode != 0 else { return nil }
        let lookupCode: Int32 = (repairExistingInstall && exitCode == 20) ? 28 : exitCode
        if let e = exitCatalog[lookupCode] {
            return WorkInstallExitClassification(
                exitCode: exitCode, category: e.category, retryable: e.retryable,
                userMessage: e.message, nextAction: e.nextAction
            )
        }
        return WorkInstallExitClassification(
            exitCode: exitCode, category: "non_zero_exit", retryable: true,
            userMessage: "Provider installer exited with status \(exitCode). Your existing identity was not changed.",
            nextAction: "Review the command output below for details."
        )
    }
}

public enum MalibuVerifiedInstaller {
    public static let maxScriptBytes = VerifiedScriptEnvelope.defaultMaxBytes
    public static let originPolicy = VerifiedScriptOriginPolicy(
        allowedHosts: ["get.malibu.tech"],
        allowedPaths: ["/install.sh", "/uninstall.sh"],
        maxBytes: maxScriptBytes
    )
    public static func validateSourceURL(_ url: URL) -> Bool { originPolicy.validate(url) }
    public static func sha256Hex(of data: Data) -> String { VerifiedScriptEnvelope.sha256Hex(of: data) }
    public static func writeOwnerOnlyAtomic(data: Data, toDirectory dirURL: URL, filename: String) throws -> URL {
        try VerifiedScriptEnvelope.writeOwnerOnlyAtomic(
            data: data, toDirectory: dirURL, filename: filename, maxBytes: maxScriptBytes
        )
    }
    public static func readVerifiedStagedBytes(path: String, expectedSHA256Hex: String) -> Data? {
        VerifiedScriptEnvelope.readVerifiedStagedBytes(
            path: path, expectedSHA256Hex: expectedSHA256Hex, maxBytes: maxScriptBytes
        )
    }
    public static func boundedPreview(of data: Data, maxLines: Int = 40, maxChars: Int = 4000) -> String {
        VerifiedScriptEnvelope.boundedPreview(of: data, maxLines: maxLines, maxChars: maxChars)
    }
}

public enum MalibuPostureGate {
    public static let support: AppPostureSupport = .privateCloudOnly
    public static func canUseNetwork(profileRaw: String, offline: Bool) -> Bool {
        support.isRunnable(profileRaw: profileRaw, offline: offline)
    }
    public static func blockReason(profileRaw: String, offline: Bool) -> String? {
        if offline {
            return "Strict Offline Session is active — all Malibu network reads and host connections are blocked."
        }
        guard profileRaw == "privateCloud" else {
            return "Malibu host and direct API require All modes (Private Cloud). Disabled in Local only and Anon only (Tor-only) modes."
        }
        return nil
    }
    public static func applyRateLimitIfNeeded(
        statusCode: Int, retryAfterHeader: String?, gate: inout RateLimitGate, now: Date = .now
    ) -> Bool {
        guard statusCode == 429 else { return false }
        let parsed = retryAfterHeader.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.flatMap(TimeInterval.init)
        gate.apply(retryAfterSeconds: parsed ?? 60, at: now)
        return true
    }
}
