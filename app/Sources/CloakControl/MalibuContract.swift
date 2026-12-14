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

// MARK: - Honest Integrity & Economics Disclosures (Primitive S4)

public struct MalibuDisclosureSummary: Equatable, Sendable {
    public let weightHashStatus: String
    public let computeIntegrityStatus: String
    public let relayBlindStatus: String
    public let isTEEVerified: Bool
    public let creditsNotice: String

    public static let defaultOffline = MalibuDisclosureSummary(
        weightHashStatus: "Unknown (offline)",
        computeIntegrityStatus: "Unavailable (no cryptographic compute proof)",
        relayBlindStatus: "Unavailable (serving hosts see request plaintext)",
        isTEEVerified: false,
        creditsNotice: "Pre-beta credits only; USDC payouts are not live. Do not expect guaranteed yield or cashout."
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
            ? "Relay-blind unavailable (serving hosts see plaintext)"
            : "Relay-blind: \(relayRaw) (serving hosts still read plaintext)"

        return MalibuDisclosureSummary(
            weightHashStatus: weightLabel,
            computeIntegrityStatus: computeLabel,
            relayBlindStatus: relayLabel,
            // Cloak NEVER sets TEE-verified without local cryptographic hardware attestation verification.
            isTEEVerified: false,
            creditsNotice: "Pre-beta credits only; USDC payouts are not live. No ROI or projected-earnings claims."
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

public enum MalibuVerifiedInstaller {
    public static let maxScriptBytes = 512 * 1024

    public static func validateSourceURL(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https",
              url.host()?.lowercased() == "get.malibu.tech"
        else { return false }
        return url.path == "/install.sh" || url.path == "/uninstall.sh"
    }

    public static func sha256Hex(of data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    /// Atomically stages verified script bytes with mode `0600` (`O_CREAT | O_EXCL | O_NOFOLLOW`)
    /// inside an owner-only `0700` non-symlink directory, avoiding any `0644 -> 0600` window.
    public static func writeOwnerOnlyAtomic(data: Data, toDirectory dirURL: URL, filename: String) throws -> URL {
        guard !data.isEmpty, data.count <= maxScriptBytes else {
            throw NSError(domain: "MalibuVerifiedInstaller", code: 1, userInfo: [NSLocalizedDescriptionKey: "Script byte size out of bounds."])
        }
        guard !filename.isEmpty, !filename.contains("/"), !filename.contains("..") else {
            throw NSError(domain: "MalibuVerifiedInstaller", code: 2, userInfo: [NSLocalizedDescriptionKey: "Invalid staged filename."])
        }
        var dirStat = stat()
        if lstat(dirURL.path, &dirStat) == 0 {
            guard (dirStat.st_mode & S_IFMT) == S_IFDIR else {
                throw NSError(domain: "MalibuVerifiedInstaller", code: 3, userInfo: [NSLocalizedDescriptionKey: "Refused non-directory or symlink staging directory."])
            }
            chmod(dirURL.path, 0o700)
        } else {
            try FileManager.default.createDirectory(
                at: dirURL,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
            guard lstat(dirURL.path, &dirStat) == 0, (dirStat.st_mode & S_IFMT) == S_IFDIR else {
                throw NSError(domain: "MalibuVerifiedInstaller", code: 3, userInfo: [NSLocalizedDescriptionKey: "Staging directory failed safety check."])
            }
        }

        let tmpURL = dirURL.appendingPathComponent(".\(filename).\(UUID().uuidString).tmp")
        let fd = open(tmpURL.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode_t(0o600))
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EACCES)
        }
        var closed = false
        defer {
            if !closed { close(fd) }
        }
        do {
            try data.withUnsafeBytes { rawBuf in
                guard let base = rawBuf.baseAddress else { return }
                var written = 0
                while written < rawBuf.count {
                    let n = write(fd, base.advanced(by: written), rawBuf.count - written)
                    if n <= 0 {
                        if errno == EINTR { continue }
                        throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                    }
                    written += n
                }
            }
            _ = fsync(fd)
            close(fd)
            closed = true

            let targetURL = dirURL.appendingPathComponent(filename)
            if rename(tmpURL.path, targetURL.path) != 0 {
                let err = POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                unlink(tmpURL.path)
                throw err
            }
            return targetURL
        } catch {
            if !closed { close(fd); closed = true }
            unlink(tmpURL.path)
            throw error
        }
    }

    /// Reads and verifies exact staged bytes into memory via `O_NOFOLLOW` + `fstat` so callers
    /// can pipe verified bytes directly to `bash -s` on `standardInput` without verify->close->exec path TOCTOU.
    public static func readVerifiedStagedBytes(path: String, expectedSHA256Hex: String) -> Data? {
        let fd = open(path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_size > 0,
              st.st_size <= maxScriptBytes
        else { return nil }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: false)
        guard let data = try? handle.read(upToCount: maxScriptBytes),
              data.count == Int(st.st_size)
        else { return nil }
        return sha256Hex(of: data) == expectedSHA256Hex ? data : nil
    }

    /// Re-verifies exact staged bytes right before owner-approved execution to prevent TOCTOU tampering.
    public static func verifyStagedFileMatches(path: String, expectedSHA256Hex: String) -> Bool {
        readVerifiedStagedBytes(path: path, expectedSHA256Hex: expectedSHA256Hex) != nil
    }

    public static func boundedPreview(of data: Data, maxLines: Int = 40, maxChars: Int = 4000) -> String {
        let text = String(decoding: data, as: UTF8.self)
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false).prefix(maxLines)
        let joined = lines.joined(separator: "\n")
        if joined.count > maxChars {
            return String(joined.prefix(maxChars)) + "\n… (truncated preview)"
        }
        return joined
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
