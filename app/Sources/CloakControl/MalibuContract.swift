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
}

public struct MalibuPoolSummary: Codable, Equatable, Sendable {
    public let totalProviders: Int
    public let ready: Int
    public let busy: Int
    public let degraded: Int
    public let draining: Int
    public let unavailable: Int

    enum CodingKeys: String, CodingKey {
        case totalProviders = "total_providers"
        case ready, busy, degraded, draining, unavailable
    }

    public init(
        totalProviders: Int = 0,
        ready: Int = 0,
        busy: Int = 0,
        degraded: Int = 0,
        draining: Int = 0,
        unavailable: Int = 0
    ) {
        self.totalProviders = totalProviders
        self.ready = ready
        self.busy = busy
        self.degraded = degraded
        self.draining = draining
        self.unavailable = unavailable
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.totalProviders = try c.decodeIfPresent(Int.self, forKey: .totalProviders) ?? 0
        self.ready = try c.decodeIfPresent(Int.self, forKey: .ready) ?? 0
        self.busy = try c.decodeIfPresent(Int.self, forKey: .busy) ?? 0
        self.degraded = try c.decodeIfPresent(Int.self, forKey: .degraded) ?? 0
        self.draining = try c.decodeIfPresent(Int.self, forKey: .draining) ?? 0
        self.unavailable = try c.decodeIfPresent(Int.self, forKey: .unavailable) ?? 0
    }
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
        case id
        case providerCount = "provider_count"
        case readyProviderCount = "ready_provider_count"
        case totalSlots = "total_slots"
        case slotsFree = "slots_free"
        case maxContextTokens = "max_context_tokens"
        case available
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try c.decode(String.self, forKey: .id)
        self.providerCount = try c.decodeIfPresent(Int.self, forKey: .providerCount) ?? 0
        self.readyProviderCount = try c.decodeIfPresent(Int.self, forKey: .readyProviderCount) ?? 0
        self.totalSlots = try c.decodeIfPresent(Int.self, forKey: .totalSlots) ?? 0
        self.slotsFree = try c.decodeIfPresent(Int.self, forKey: .slotsFree) ?? 0
        self.maxContextTokens = try c.decodeIfPresent(Int.self, forKey: .maxContextTokens)
        self.available = try c.decodeIfPresent(Bool.self, forKey: .available) ?? (self.readyProviderCount > 0)
    }
}

public struct MalibuStatusResponse: Codable, Equatable, Sendable {
    public let status: String
    public let degraded: Bool
    public let pool: MalibuPoolSummary
    public let models: [MalibuStatusModel]

    enum CodingKeys: String, CodingKey {
        case status, degraded, pool, models
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.status = try c.decodeIfPresent(String.self, forKey: .status) ?? "unknown"
        self.degraded = try c.decodeIfPresent(Bool.self, forKey: .degraded) ?? false
        self.pool = try c.decodeIfPresent(MalibuPoolSummary.self, forKey: .pool) ?? MalibuPoolSummary()
        self.models = try c.decodeIfPresent([MalibuStatusModel].self, forKey: .models) ?? []
    }
}

public struct MalibuModelStatRow: Codable, Equatable, Identifiable, Sendable {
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

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.model = try c.decodeIfPresent(String.self, forKey: .model)
            ?? c.decode(String.self, forKey: .id)
        self.ttftP50Ms = try c.decodeIfPresent(Double.self, forKey: .ttftP50Ms)
        self.ttftP95Ms = try c.decodeIfPresent(Double.self, forKey: .ttftP95Ms)
        self.decodeTokPerSP50 = try c.decodeIfPresent(Double.self, forKey: .decodeTokPerSP50)
        self.uptime24hPct = try c.decodeIfPresent(Double.self, forKey: .uptime24hPct)
        self.cacheHitRatePct = try c.decodeIfPresent(Double.self, forKey: .cacheHitRatePct)
        self.sampleCount24h = try c.decodeIfPresent(Int.self, forKey: .sampleCount24h)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(model, forKey: .model)
        try c.encodeIfPresent(ttftP50Ms, forKey: .ttftP50Ms)
        try c.encodeIfPresent(ttftP95Ms, forKey: .ttftP95Ms)
        try c.encodeIfPresent(decodeTokPerSP50, forKey: .decodeTokPerSP50)
        try c.encodeIfPresent(uptime24hPct, forKey: .uptime24hPct)
        try c.encodeIfPresent(cacheHitRatePct, forKey: .cacheHitRatePct)
        try c.encodeIfPresent(sampleCount24h, forKey: .sampleCount24h)
    }
}

public struct MalibuModelStatsResponse: Codable, Equatable, Sendable {
    public let models: [MalibuModelStatRow]

    enum CodingKeys: String, CodingKey {
        case models, data
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        if let m = try c.decodeIfPresent([MalibuModelStatRow].self, forKey: .models) {
            self.models = m
        } else if let d = try c.decodeIfPresent([MalibuModelStatRow].self, forKey: .data) {
            self.models = d
        } else {
            self.models = []
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(models, forKey: .models)
    }
}

public struct MalibuHashVerification: Codable, Equatable, Sendable {
    public let status: String?
    public let verifiedCount: Int?
    public let totalCount: Int?

    enum CodingKeys: String, CodingKey {
        case status
        case verifiedCount = "verified_count"
        case totalCount = "total_count"
    }
}

public struct MalibuComputeIntegrity: Codable, Equatable, Sendable {
    public let status: String?
    public let note: String?
}

public struct MalibuRelayBlindEncryption: Codable, Equatable, Sendable {
    public let status: String?
    public let scope: String?
}

public struct MalibuModelEntry: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let ownedBy: String?
    public let hashVerification: MalibuHashVerification?
    public let computeIntegrity: MalibuComputeIntegrity?
    public let relayBlindEncryption: MalibuRelayBlindEncryption?

    enum CodingKeys: String, CodingKey {
        case id
        case ownedBy = "owned_by"
        case hashVerification = "hash_verification"
        case computeIntegrity = "compute_integrity"
        case relayBlindEncryption = "relay_blind_request_encryption"
    }
}

public struct MalibuModelsResponse: Codable, Equatable, Sendable {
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
        self.data = try c.decodeIfPresent([MalibuModelEntry].self, forKey: .data) ?? []
        self.hashVerification = try c.decodeIfPresent(MalibuHashVerification.self, forKey: .hashVerification)
        self.computeIntegrity = try c.decodeIfPresent(MalibuComputeIntegrity.self, forKey: .computeIntegrity)
        self.relayBlindEncryption = try c.decodeIfPresent(MalibuRelayBlindEncryption.self, forKey: .relayBlindEncryption)
    }
}

// MARK: - Honest Integrity & Dual-Axis Economics Disclosures (Uses WorkHostDisclosureContract)

public struct MalibuDisclosureSummary: Equatable, Sendable {
    public let contract: WorkHostDisclosureContract

    public var weightHashStatus: String { contract.trustBoundary.weightIntegrityStatus }
    public var computeIntegrityStatus: String { contract.trustBoundary.computeIntegrityStatus }
    public var relayBlindStatus: String { contract.trustBoundary.plaintextBoundaryStatus }
    public var attestationBoundaryNote: String {
        contract.trustBoundary.attestationBoundaryNote ?? Self.defaultAppAttestNote
    }
    public var isTEEVerified: Bool { contract.trustBoundary.isHardwareTEEVerified }
    public var usdcEarningsNotice: String { contract.economics.currencyAxisNotice }
    public var malibuPointsNotice: String {
        contract.economics.pointsAxisNotice ?? Self.defaultMalibuPointsNotice
    }
    /// Combined economics summary retained for compact single-line views.
    public var creditsNotice: String {
        "\(usdcEarningsNotice) \(malibuPointsNotice)"
    }

    public static let defaultUSDCEarningsNotice =
        "USDC earnings are recorded per served work on Base Mainnet (chain 8453); payouts remain gated by coordinator beta flag (payoutsEnabled)."
    public static let defaultMalibuPointsNotice =
        "MALIBU beta points track Provisional/Trusted tier progress; held points are not released and have no withdrawals yet. No ROI or $/time claims."
    public static let defaultAppAttestNote =
        "macOS 27+ Apple App Attest binds to Malibu.app's bundle ID; Cloak never forges another app's attestation."

    public init(contract: WorkHostDisclosureContract) {
        self.contract = contract
    }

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
            economics: WorkDualAxisEconomics(
                currencyAxisLabel: "USDC Earnings (Base)",
                currencyAxisNotice: defaultUSDCEarningsNotice,
                pointsAxisLabel: "MALIBU (Beta Points)",
                pointsAxisNotice: defaultMalibuPointsNotice
            )
        )
    )

    public static func evaluate(from models: MalibuModelsResponse?) -> Self {
        guard let models else { return .defaultOffline }
        let hashRaw = models.hashVerification?.status
            ?? models.data.compactMap { $0.hashVerification?.status }.first
            ?? "unreported"
        let computeRaw = models.computeIntegrity?.status
            ?? models.data.compactMap { $0.computeIntegrity?.status }.first
            ?? "unavailable"
        let relayRaw = models.relayBlindEncryption?.status
            ?? models.data.compactMap { $0.relayBlindEncryption?.status }.first
            ?? "required_unavailable"

        let weightLabel = hashRaw == "all_verified"
            ? "Weight hashes verified (model files only)"
            : "Weight hash status: \(hashRaw)"
        let computeLabel = computeRaw == "unavailable"
            ? "Unavailable (weight hashes do not prove honest compute)"
            : "Compute integrity: \(computeRaw) (unverified by Cloak)"
        let relayLabel = relayRaw.contains("unavailable")
            ? "Relay-blind unavailable on direct API (serving hosts see plaintext; Cloak Privacy Shield scrubs prompts before egress)"
            : "Relay-blind: \(relayRaw) (serving hosts still see plaintext; Cloak Privacy Shield scrubs prompts before egress)"

        return MalibuDisclosureSummary(
            contract: WorkHostDisclosureContract(
                networkId: "malibu",
                trustBoundary: WorkTrustBoundaryDisclosure(
                    weightIntegrityStatus: weightLabel,
                    computeIntegrityStatus: computeLabel,
                    plaintextBoundaryStatus: relayLabel,
                    attestationBoundaryNote: defaultAppAttestNote,
                    // Cloak NEVER sets TEE-verified without local cryptographic hardware attestation verification.
                    isHardwareTEEVerified: false
                ),
                economics: WorkDualAxisEconomics(
                    currencyAxisLabel: "USDC Earnings (Base)",
                    currencyAxisNotice: defaultUSDCEarningsNotice,
                    pointsAxisLabel: "MALIBU (Beta Points)",
                    pointsAxisNotice: defaultMalibuPointsNotice
                )
            )
        )
    }
}

// MARK: - Redacting Invite Parser (Zero Secret Echoing)

public struct MalibuParsedInvite: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let normalizedKey: String

    public var description: String { "[REDACTED_MALIBU_INVITE]" }
    public var debugDescription: String { "[REDACTED_MALIBU_INVITE]" }

    public static func parse(_ rawInput: String) -> Result<MalibuParsedInvite, MalibuInviteError> {
        let trimmed = rawInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .failure(.empty) }
        guard !trimmed.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) || CharacterSet.whitespacesAndNewlines.contains($0) }) else {
            return .failure(.invalidFormat)
        }

        let candidate: String
        if trimmed.lowercased().hasPrefix("https://") || trimmed.lowercased().hasPrefix("http://") || trimmed.lowercased().hasPrefix("malibu.tech/") {
            let withScheme = trimmed.lowercased().hasPrefix("http") ? trimmed : "https://\(trimmed)"
            guard let url = URL(string: withScheme),
                  let host = url.host()?.lowercased(),
                  host == "malibu.tech" || host == "www.malibu.tech"
            else {
                return .failure(.wrongHost)
            }
            guard let fragment = url.fragment, !fragment.isEmpty else {
                return .failure(.missingInviteFragment)
            }
            candidate = fragment.hasPrefix("/") ? String(fragment.dropFirst()) : fragment
        } else {
            candidate = trimmed
        }

        guard candidate.hasPrefix("MAL1-"),
              candidate.count >= 20,
              candidate.count <= 160,
              candidate.unicodeScalars.allSatisfy({
                  ($0.value >= 48 && $0.value <= 57) // 0-9
                      || ($0.value >= 65 && $0.value <= 90) // A-Z
                      || ($0.value >= 97 && $0.value <= 122) // a-z
                      || $0 == "-" || $0 == "_"
              })
        else {
            return .failure(.invalidFormat)
        }
        return .success(MalibuParsedInvite(normalizedKey: candidate))
    }
}

public enum MalibuInviteError: Error, Equatable, Sendable, LocalizedError {
    case empty
    case wrongHost
    case missingInviteFragment
    case invalidFormat
    case keychainFailure(String)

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

// MARK: - Strict Argv-Only CLI Diagnostics & Verified Installer Envelope (Primitive S3)

public enum MalibuCLIAction: String, CaseIterable, Identifiable, Sendable {
    case version
    case statusJSON
    case doctorOffline
    case doctorReportJSON
    case modelsDiscoverJSON
    case autotuneCheckJSON
    case updateCheck

    public var id: String { rawValue }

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

    /// Fail-closed: ONLY guaranteed-offline flags (`--version`, `doctor --offline`) are offline-safe.
    /// All other CLI actions require `MalibuPostureGate.canUseNetwork` (`All modes`, Offline Session off).
    public var isOfflineSafe: Bool {
        switch self {
        case .version, .doctorOffline:
            true
        case .statusJSON, .doctorReportJSON, .modelsDiscoverJSON, .autotuneCheckJSON, .updateCheck:
            false
        }
    }

    /// Strict fixed argv array — never interpolated through a shell (`sh -c`).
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
    case install
    case uninstall

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .install: "Install Malibu Host"
        case .uninstall: "Uninstall Malibu Host"
        }
    }

    public var pinnedURL: URL {
        switch self {
        case .install: MalibuEndpoints.installScriptURL
        case .uninstall: MalibuEndpoints.uninstallScriptURL
        }
    }

    public var stagedFilename: String {
        switch self {
        case .install: "malibu-install.sh"
        case .uninstall: "malibu-uninstall.sh"
        }
    }

    public var dryRunArguments: [String] { ["--dry-run"] }

    public var dryRunEnvironment: [String: String] {
        switch self {
        case .install: [:]
        case .uninstall: ["MACPROVIDER_NO_PROMPT": "1"]
        }
    }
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
        kind: MalibuScriptKind,
        sourceURL: URL,
        stagedPath: String,
        byteCount: Int,
        sha256Hex: String,
        syntaxCheckPassed: Bool,
        syntaxCheckOutput: String,
        dryRunOutput: String? = nil,
        previewLines: String,
        fetchedAt: Date = .now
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

    public var canExecuteVerified: Bool {
        syntaxCheckPassed && byteCount > 0 && sha256Hex.count == 64
    }
}

// MARK: - Canonical Malibu Binary Resolver & Exit-Code Classifier (Uses WorkHostPrimitives)

/// Resolves Malibu's `macprovider-cli` using canonical `MalibuAI/malibu-apple` precedence
/// (`~/macprovider/macprovider-cli` first) and strict Apple Developer ID + Hardened Runtime verification.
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

    public static func controlSocketURL(
        temporaryDirectory: URL = FileManager.default.temporaryDirectory
    ) -> URL {
        temporaryDirectory
            .appendingPathComponent("macprovider-cli", isDirectory: true)
            .appendingPathComponent("ctl.sock")
    }

    public static func resolve(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        expectedUID: uid_t = geteuid(),
        codesignValidator: VerifiedBinaryResolver.CodesignValidator = { url, policy in
            policy.validateBinary(at: url)
        }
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

/// Maps `install.sh` exit codes to structured recovery guidance matching `MalibuAI/malibu-apple` `CLIInstallRunner`.
public enum MalibuInstallExitClassifier {
    public static func classify(
        exitCode: Int32,
        repairExistingInstall: Bool = false
    ) -> WorkInstallExitClassification? {
        guard exitCode != 0 else { return nil }
        if exitCode == 8 {
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "developer_tools_required",
                retryable: true,
                userMessage: "This Mac needs a working python3 or Apple Command Line Developer Tools to finish Malibu setup.",
                nextAction: "Check network connectivity or install Apple Command Line Tools (`xcode-select --install`), then retry."
            )
        }
        if exitCode == 28 || (repairExistingInstall && exitCode == 20) {
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "repair_evidence_missing",
                retryable: true,
                userMessage: "Existing Malibu install could not be verified for repair. Your provider identity was not changed.",
                nextAction: "Inspect existing provider diagnostics before attempting repair again."
            )
        }
        if exitCode == 30 {
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "no_paid_model_available",
                retryable: true,
                userMessage: "Couldn't confirm a paid MLX model on this Mac after several tries — nothing was changed.",
                nextAction: "Retry after freeing memory, or run as a donor node via Malibu's host portal."
            )
        }
        switch exitCode {
        case 20:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_required",
                retryable: true,
                userMessage: "A Malibu provider invite key (MAL1-…) is required to join right now.",
                nextAction: "Save your invite key in macOS Keychain above and re-run the verified installer."
            )
        case 21:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_invalid",
                retryable: true,
                userMessage: "The supplied Malibu invite key was rejected as invalid.",
                nextAction: "Re-paste a valid malibu.tech/j#/MAL1-… invite link into Keychain and retry."
            )
        case 22:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_expired",
                retryable: false,
                userMessage: "This Malibu invite key has expired.",
                nextAction: "Request a fresh invite key from the sender."
            )
        case 23:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_revoked",
                retryable: false,
                userMessage: "This Malibu invite key was revoked.",
                nextAction: "Request a different invite key from the sender."
            )
        case 24:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_exhausted",
                retryable: false,
                userMessage: "This Malibu invite key has no redemptions remaining.",
                nextAction: "Request a new single-use invite key."
            )
        case 25:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_conflict",
                retryable: false,
                userMessage: "This provider identity is already bound to a different referral attempt.",
                nextAction: "Retry with the original invite key or contact Malibu support."
            )
        case 26:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_rate_limited",
                retryable: true,
                userMessage: "Too many referral attempts were submitted.",
                nextAction: "Wait before retrying."
            )
        case 27:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "referral_unavailable",
                retryable: true,
                userMessage: "Invite setup is temporarily unavailable on the Malibu coordinator. Your provider identity is preserved.",
                nextAction: "Retry later."
            )
        default:
            return WorkInstallExitClassification(
                exitCode: exitCode,
                category: "non_zero_exit",
                retryable: true,
                userMessage: "Provider installer exited with status \(exitCode). Your existing identity was not changed.",
                nextAction: "Review the command output below for details."
            )
        }
    }
}

public enum MalibuVerifiedInstaller {
    public static let maxScriptBytes = VerifiedScriptEnvelope.defaultMaxBytes
    public static let originPolicy = VerifiedScriptOriginPolicy(
        allowedHosts: ["get.malibu.tech"],
        allowedPaths: ["/install.sh", "/uninstall.sh"],
        maxBytes: maxScriptBytes
    )

    public static func validateSourceURL(_ url: URL) -> Bool {
        originPolicy.validate(url)
    }

    public static func sha256Hex(of data: Data) -> String {
        VerifiedScriptEnvelope.sha256Hex(of: data)
    }

    /// Atomically stages verified script bytes with mode `0600` (`O_CREAT | O_EXCL | O_NOFOLLOW`)
    /// inside an owner-only `0700` non-symlink directory, avoiding any `0644 -> 0600` window.
    public static func writeOwnerOnlyAtomic(data: Data, toDirectory dirURL: URL, filename: String) throws -> URL {
        try VerifiedScriptEnvelope.writeOwnerOnlyAtomic(
            data: data,
            toDirectory: dirURL,
            filename: filename,
            maxBytes: maxScriptBytes
        )
    }

    /// Reads and verifies exact staged bytes into memory via `O_NOFOLLOW` + `fstat` so callers
    /// can pipe verified bytes directly to `bash -s` on `standardInput` without verify->close->exec path TOCTOU.
    public static func readVerifiedStagedBytes(path: String, expectedSHA256Hex: String) -> Data? {
        VerifiedScriptEnvelope.readVerifiedStagedBytes(
            path: path,
            expectedSHA256Hex: expectedSHA256Hex,
            maxBytes: maxScriptBytes
        )
    }

    /// Re-verifies exact staged bytes right before owner-approved execution to prevent TOCTOU tampering.
    public static func verifyStagedFileMatches(path: String, expectedSHA256Hex: String) -> Bool {
        readVerifiedStagedBytes(path: path, expectedSHA256Hex: expectedSHA256Hex) != nil
    }

    public static func boundedPreview(of data: Data, maxLines: Int = 40, maxChars: Int = 4000) -> String {
        VerifiedScriptEnvelope.boundedPreview(of: data, maxLines: maxLines, maxChars: maxChars)
    }
}

// MARK: - Posture & RateLimitGate Evaluator (Reuses AppPlatformPrimitives)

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

    /// Parses HTTP `Retry-After` (delta seconds) or falls back to 60s for `429 quota_exhausted`.
    public static func applyRateLimitIfNeeded(
        statusCode: Int,
        retryAfterHeader: String?,
        gate: inout RateLimitGate,
        now: Date = .now
    ) -> Bool {
        guard statusCode == 429 else { return false }
        let parsed = retryAfterHeader
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap(TimeInterval.init)
        gate.apply(retryAfterSeconds: parsed ?? 60, at: now)
        return true
    }
}
