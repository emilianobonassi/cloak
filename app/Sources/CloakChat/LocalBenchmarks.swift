import CloakControl
import CryptoKit
import Darwin
import Foundation
import Metal

// MARK: - Constants & Shared Contract (`cloak-bench/1`)

public enum CloakBenchConstants {
    public static let schema = "cloak-bench/1"
    public static let signingDomainPrefix = "cloak-bench/1:"
    public static let maxCanonicalPayloadBytes = 32_768
    public static let defaultAPIBaseURL = URL(string: "https://regents.sh")!
    public static let trustBoundariesURL = URL(string: "https://regents.sh/docs/trust-boundaries")!
    public static let benchmarksHubURL = URL(string: "https://regents.sh/cloak/benchmarks")!

    public static let speedMemSuiteID = "speed-mem-v1"
    public static let speedMemSuiteVersion = "1.0.0"
    public static let speedMemDigestInput = "cloak-bench/suite/speed-mem-v1/prompt-512-max-256-temp-0"
    public static let speedMemDigestSHA256: String = sha256Hex(Data(speedMemDigestInput.utf8))

    public static let toolCallSuiteID = "tool-call-v1"
    public static let toolCallSuiteVersion = "1.0.0"
    public static let toolCallDigestInput = "cloak-bench/suite/tool-call-v1/cases-12-json-schema-strict"
    public static let toolCallDigestSHA256: String = sha256Hex(Data(toolCallDigestInput.utf8))

    /// Deterministic ~512-token technical prompt for `speed-mem-v1` (byte-identical across Swift and Rust).
    public static let speedMemPrompt: String = """
    You are auditing the storage and concurrency design of a local-first, offline cryptographic journal engine. \
    Analyze the following system specification in clear, structured engineering prose in under 220 words.

    System Specification:
    1. Storage Layer: Append-only write-ahead log (WAL) segmented into 64 MiB immutable chunks. Each record \
    contains a 4-byte magic header, a 64-bit monotonic sequence number, a 32-byte BLAKE3 or SHA-256 chain hash \
    linking to the prior record, a length-prefixed canonical JSON payload, and a 64-byte Ed25519 signature.
    2. Crash Recovery: On startup, the reader scans the active segment sequentially from the last fsynced checkpoint, \
    validates every length prefix and chain hash, truncates any partial torn tail record, and rebuilds an in-memory \
    index mapping entity IDs to (segment_id, byte_offset, record_length).
    3. Memory Hierarchy: Hot index pages stay pinned in unified memory under a strict working-set budget. Cold \
    segments are memory-mapped read-only with MADV_RANDOM during point lookups and MADV_SEQUENTIAL during compaction.
    4. Compaction & Snapshots: Background compaction merges two sealed segments into a deduplicated snapshot without \
    blocking writers. Writers hold a single-writer advisory flock and publish atomic renames for manifest pointers.
    5. Isolation & Privacy: No background telemetry or outbound sockets are opened during indexing, verification, or \
    compaction. Temporary files are created with O_CREAT | O_EXCL and mode 0600 inside an owner-only 0700 directory, \
    fsynced, and atomically renamed into place.

    Tasks:
    (a) Explain how torn writes during power loss are detected and bounded without corrupting committed history.
    (b) Identify the primary contention point between concurrent readers and background compaction, and propose a \
    lock-free or epoch-based mitigation.
    (c) Estimate why unified memory bandwidth dominates sequential verification throughput compared to CPU clock speed.
    (d) List three concrete invariants an automated property test suite must verify on every build.
    """

    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public static func isLowercaseHex64(_ value: String) -> Bool {
        value.count == 64 && value.utf8.allSatisfy { b in
            (b >= 48 && b <= 57) || (b >= 97 && b <= 102)
        }
    }

    public static func base64URLEncodeNoPad(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    public static func base64URLDecodeNoPad(_ string: String) -> Data? {
        guard !string.isEmpty, !string.contains("="), !string.contains("+"), !string.contains("/") else {
            return nil
        }
        let standard = string
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = standard.count % 4
        if remainder == 1 { return nil }
        let padded = remainder == 0 ? standard : standard + String(repeating: "=", count: 4 - remainder)
        return Data(base64Encoded: padded)
    }

    public static func currentCloakVersion() -> String {
        if let short = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String,
           !short.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return short.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return "0.11.0"
    }

    public static func currentCloakChannel() -> String {
        Places.isDev ? "macos-dev" : "macos"
    }

    private static let utcISO8601Style = Date.ISO8601FormatStyle(timeZone: TimeZone(secondsFromGMT: 0)!)

    public static func iso8601UTC(_ date: Date = .now) -> String {
        utcISO8601Style.format(date)
    }

    static func round2(_ value: Double) -> Double {
        (value * 100.0).rounded() / 100.0
    }
}

// MARK: - Errors

public enum CloakBenchError: Error, LocalizedError, Equatable, Sendable {
    case nonLoopbackEndpoint(String)
    case blockedByLocalOnlyProfile(String)
    case httpsRequired(String)
    case privacyViolation(String)
    case invalidBounds(String)
    case schemaMismatch(String)
    case unknownPayloadFields([String])
    case payloadTooLarge(Int)
    case sha256Mismatch
    case invalidSignature(String)
    case signingKeyError(String)
    case endpointError(String)
    case invalidResponse(String)
    case storageError(String)
    case cancelled

    public var errorDescription: String? {
        switch self {
        case .nonLoopbackEndpoint(let url):
            "Refused non-loopback benchmark endpoint (\(url)). Benchmarks only connect to 127.0.0.1, localhost, or [::1]."
        case .blockedByLocalOnlyProfile(let msg):
            msg
        case .httpsRequired(let url):
            "Refused insecure submission URL (\(url)). Submission requires HTTPS (or loopback for local development)."
        case .privacyViolation(let reason):
            "Privacy check blocked receipt: \(reason)"
        case .invalidBounds(let reason):
            "Benchmark validation failed: \(reason)"
        case .schemaMismatch(let reason):
            "Invalid benchmark schema: \(reason)"
        case .unknownPayloadFields(let fields):
            "Unexpected fields rejected by strict schema check: \(fields.joined(separator: ", "))"
        case .payloadTooLarge(let bytes):
            "Canonical benchmark payload exceeds 32,768 bytes (\(bytes) bytes)."
        case .sha256Mismatch:
            "Receipt payload SHA-256 digest does not match payload_canonical_json."
        case .invalidSignature(let reason):
            "Invalid Ed25519 signature: \(reason)"
        case .signingKeyError(let reason):
            "Benchmark signing key error: \(reason)"
        case .endpointError(let reason):
            "Local benchmark server error: \(reason)"
        case .invalidResponse(let reason):
            "Invalid response: \(reason)"
        case .storageError(let reason):
            "Benchmark storage error: \(reason)"
        case .cancelled:
            "Benchmark cancelled."
        }
    }
}

// MARK: - Wire Schema (`cloak-bench/1`)

public struct CloakBenchSignature: Codable, Equatable, Hashable, Sendable {
    public let algorithm: String
    public let publicKeyB64: String
    public let signatureB64: String

    private enum CodingKeys: String, CodingKey {
        case algorithm
        case publicKeyB64 = "public_key_b64"
        case signatureB64 = "signature_b64"
    }

    public init(algorithm: String = "ed25519", publicKeyB64: String, signatureB64: String) {
        self.algorithm = algorithm
        self.publicKeyB64 = publicKeyB64
        self.signatureB64 = signatureB64
    }
}

public struct CloakBenchEnvelope: Codable, Equatable, Hashable, Sendable {
    public let schema: String
    public let payloadCanonicalJSON: String
    public let payloadSHA256: String
    public let signature: CloakBenchSignature?

    private enum CodingKeys: String, CodingKey {
        case schema
        case payloadCanonicalJSON = "payload_canonical_json"
        case payloadSHA256 = "payload_sha256"
        case signature
    }

    public init(
        schema: String = CloakBenchConstants.schema,
        payloadCanonicalJSON: String,
        payloadSHA256: String,
        signature: CloakBenchSignature?
    ) {
        self.schema = schema
        self.payloadCanonicalJSON = payloadCanonicalJSON
        self.payloadSHA256 = payloadSHA256
        self.signature = signature
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(schema, forKey: .schema)
        try c.encode(payloadCanonicalJSON, forKey: .payloadCanonicalJSON)
        try c.encode(payloadSHA256, forKey: .payloadSHA256)
        try c.encode(signature, forKey: .signature)
    }

    public func decodedPayload() throws -> CloakBenchPayload {
        guard let data = payloadCanonicalJSON.data(using: .utf8) else {
            throw CloakBenchError.schemaMismatch("payload_canonical_json is not valid UTF-8")
        }
        return try JSONDecoder().decode(CloakBenchPayload.self, from: data)
    }
}

public struct CloakBenchHardware: Codable, Equatable, Hashable, Sendable {
    public let chip: String
    public let chipFamily: String
    public let ramGiB: Int
    public let gpuVramGiB: Int?
    public let os: String
    public let osVersion: String
    public let arch: String
    public let formFactor: String?

    private enum CodingKeys: String, CodingKey {
        case chip
        case chipFamily = "chip_family"
        case ramGiB = "ram_gib"
        case gpuVramGiB = "gpu_vram_gib"
        case os
        case osVersion = "os_version"
        case arch
        case formFactor = "form_factor"
    }

    public init(
        chip: String,
        chipFamily: String,
        ramGiB: Int,
        gpuVramGiB: Int? = nil,
        os: String = "macOS",
        osVersion: String,
        arch: String = "arm64",
        formFactor: String? = nil
    ) {
        self.chip = chip
        self.chipFamily = chipFamily
        self.ramGiB = ramGiB
        self.gpuVramGiB = gpuVramGiB
        self.os = os
        self.osVersion = osVersion
        self.arch = arch
        self.formFactor = formFactor
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(chip, forKey: .chip)
        try c.encode(chipFamily, forKey: .chipFamily)
        try c.encode(ramGiB, forKey: .ramGiB)
        try c.encode(gpuVramGiB, forKey: .gpuVramGiB)
        try c.encode(os, forKey: .os)
        try c.encode(osVersion, forKey: .osVersion)
        try c.encode(arch, forKey: .arch)
        try c.encode(formFactor, forKey: .formFactor)
    }

    public var summaryLabel: String {
        "\(chip) · \(ramGiB) GB"
    }

    public static func current(
        brandString: String? = nil,
        memoryBytes: UInt64? = nil,
        graphicsLimitBytes: UInt64? = nil
    ) -> CloakBenchHardware {
        let rawBrand = brandString ?? readSysctlString("machdep.cpu.brand_string") ?? "Apple Silicon"
        let chip = rawBrand.trimmingCharacters(in: .whitespacesAndNewlines)
        let family = chipFamily(from: chip)
        let memBytes = memoryBytes ?? ProcessInfo.processInfo.physicalMemory
        let ramGiB = max(4, min(2048, Int((Double(memBytes) / Double(1 << 30)).rounded())))
        let vramBytes = graphicsLimitBytes ?? MTLCreateSystemDefaultDevice()?.recommendedMaxWorkingSetSize
        let vramGiB = vramBytes.map { max(1, Int((Double($0) / Double(1 << 30)).rounded())) }
        let ver = ProcessInfo.processInfo.operatingSystemVersion
        let osVersion = ver.patchVersion > 0
            ? "\(ver.majorVersion).\(ver.minorVersion).\(ver.patchVersion)"
            : "\(ver.majorVersion).\(ver.minorVersion)"
        #if arch(arm64)
        let arch = "arm64"
        #else
        let arch = "x86_64"
        #endif
        let formFactor = generalizedFormFactor(hwModel: readSysctlString("hw.model"))
        return CloakBenchHardware(
            chip: chip,
            chipFamily: family,
            ramGiB: ramGiB,
            gpuVramGiB: vramGiB,
            os: "macOS",
            osVersion: osVersion,
            arch: arch,
            formFactor: formFactor
        )
    }

    public static func chipFamily(from brand: String) -> String {
        let trimmed = brand.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.lowercased().hasPrefix("apple ") {
            return String(trimmed.dropFirst(6)).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return trimmed.isEmpty ? "Apple Silicon" : trimmed
    }

    public static func machineSlug(chip: String, ramGiB: Int) -> String {
        let base = "\(chip) \(ramGiB)gb".lowercased()
        var slug = ""
        var lastDash = false
        for scalar in base.unicodeScalars {
            if CharacterSet.alphanumerics.contains(scalar) && scalar.isASCII {
                slug.append(Character(scalar))
                lastDash = false
            } else if !lastDash && !slug.isEmpty {
                slug.append("-")
                lastDash = true
            }
        }
        while slug.hasSuffix("-") { slug.removeLast() }
        return slug.isEmpty ? "mac-\(ramGiB)gb" : slug
    }

    public static func generalizedFormFactor(hwModel: String?) -> String? {
        guard let lower = hwModel?.lowercased() else { return "Mac" }
        if lower.contains("macbookpro") { return "MacBook Pro" }
        if lower.contains("macbookair") { return "MacBook Air" }
        if lower.contains("macmini") { return "Mac mini" }
        if lower.contains("macstudio") { return "Mac Studio" }
        if lower.contains("macpro") { return "Mac Pro" }
        if lower.contains("imac") { return "iMac" }
        if lower.hasPrefix("mac") { return "Mac" }
        return nil
    }

    private static func readSysctlString(_ name: String) -> String? {
        var size = 0
        guard sysctlbyname(name, nil, &size, nil, 0) == 0, size > 1 else { return nil }
        var buf = [CChar](repeating: 0, count: size)
        guard sysctlbyname(name, &buf, &size, nil, 0) == 0 else { return nil }
        return String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }
}

public struct CloakBenchModel: Codable, Equatable, Hashable, Sendable {
    public let id: String
    public let displayName: String
    public let maker: String?
    public let quantization: String
    public let weightsSHA256: String?
    public let adapterName: String?
    public let draftModel: String?

    private enum CodingKeys: String, CodingKey {
        case id
        case displayName = "display_name"
        case maker
        case quantization
        case weightsSHA256 = "weights_sha256"
        case adapterName = "adapter_name"
        case draftModel = "draft_model"
    }

    public init(
        id: String,
        displayName: String,
        maker: String? = nil,
        quantization: String = "unknown",
        weightsSHA256: String? = nil,
        adapterName: String? = nil,
        draftModel: String? = nil
    ) {
        self.id = id
        self.displayName = displayName
        self.maker = maker
        self.quantization = quantization
        self.weightsSHA256 = weightsSHA256
        self.adapterName = adapterName
        self.draftModel = draftModel
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(displayName, forKey: .displayName)
        try c.encode(maker, forKey: .maker)
        try c.encode(quantization, forKey: .quantization)
        try c.encode(weightsSHA256, forKey: .weightsSHA256)
        try c.encode(adapterName, forKey: .adapterName)
        try c.encode(draftModel, forKey: .draftModel)
    }

    public static func infer(
        id: String,
        displayName: String? = nil,
        quantization: String? = nil,
        weightsSHA256: String? = nil,
        adapterName: String? = nil,
        draftModel: String? = nil
    ) -> CloakBenchModel {
        let cleanID = id.trimmingCharacters(in: .whitespacesAndNewlines)
        let tail = cleanID.split(separator: "/").last.map(String.init) ?? cleanID
        let inferredDisplay = (displayName?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 }
            ?? tail.replacingOccurrences(of: ".gguf", with: "", options: .caseInsensitive)
        let low = cleanID.lowercased()
        let maker: String? = if low.contains("qwen") { "Alibaba" }
        else if low.contains("llama") { "Meta" }
        else if low.contains("gemma") { "Google" }
        else if low.contains("deepseek") { "DeepSeek" }
        else if low.contains("mistral") || low.contains("devstral") || low.contains("codestral") { "Mistral" }
        else if low.contains("inkling") || low.contains("bonsai") { "Regents" }
        else if low.contains("phi") { "Microsoft" }
        else if low.contains("nemotron") { "NVIDIA" }
        else if low.contains("glm") { "Zhipu" }
        else if low.contains("gpt-oss") { "OpenAI" }
        else { nil }

        let inferredQuant = (quantization?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 }
            ?? inferQuantization(from: low)
        let cleanAdapter = adapterName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDraft = draftModel?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanWeights = weightsSHA256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()

        return CloakBenchModel(
            id: cleanID,
            displayName: inferredDisplay,
            maker: maker,
            quantization: inferredQuant,
            weightsSHA256: (cleanWeights?.isEmpty == false) ? cleanWeights : nil,
            adapterName: (cleanAdapter?.isEmpty == false) ? cleanAdapter : nil,
            draftModel: (cleanDraft?.isEmpty == false) ? cleanDraft : nil
        )
    }

    private static func inferQuantization(from lower: String) -> String {
        let patterns: [(String, String)] = [
            ("nvfp4", "NVFP4"), ("mxfp8", "MXFP8"), ("jangh2", "JANGH2"),
            ("oq4e", "oQ4e"), ("oq2e", "oQ2e"), ("iq2_xxs", "IQ2_XXS"), ("iq4_xs", "IQ4_XS"),
            ("q4_k_m", "Q4_K_M"), ("q4_k_s", "Q4_K_S"), ("q5_k_m", "Q5_K_M"), ("q6_k", "Q6_K"),
            ("q8_0", "Q8_0"), ("8bit", "8-bit"), ("8-bit", "8-bit"), ("6bit", "6-bit"), ("6-bit", "6-bit"),
            ("4bit", "4-bit"), ("4-bit", "4-bit"), ("3bit", "3-bit"), ("2bit", "2-bit"),
            ("bf16", "BF16"), ("fp16", "FP16"), ("f16", "FP16"),
        ]
        for (needle, label) in patterns where lower.contains(needle) {
            return label
        }
        return "unknown"
    }
}

public struct CloakBenchRuntime: Codable, Equatable, Hashable, Sendable {
    public let engine: String
    public let engineVersion: String?
    public let cloakVersion: String
    public let cloakChannel: String
    public let setupLabel: String

    private enum CodingKeys: String, CodingKey {
        case engine
        case engineVersion = "engine_version"
        case cloakVersion = "cloak_version"
        case cloakChannel = "cloak_channel"
        case setupLabel = "setup_label"
    }

    public init(
        engine: String,
        engineVersion: String? = nil,
        cloakVersion: String = CloakBenchConstants.currentCloakVersion(),
        cloakChannel: String = CloakBenchConstants.currentCloakChannel(),
        setupLabel: String
    ) {
        self.engine = engine
        self.engineVersion = engineVersion
        self.cloakVersion = cloakVersion
        self.cloakChannel = cloakChannel
        self.setupLabel = setupLabel
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(engine, forKey: .engine)
        try c.encode(engineVersion, forKey: .engineVersion)
        try c.encode(cloakVersion, forKey: .cloakVersion)
        try c.encode(cloakChannel, forKey: .cloakChannel)
        try c.encode(setupLabel, forKey: .setupLabel)
    }
}

public struct CloakBenchSuite: Codable, Equatable, Hashable, Sendable {
    public let id: String
    public let version: String
    public let digestSHA256: String
    public let category: String
    public let usedFor: String

    private enum CodingKeys: String, CodingKey {
        case id
        case version
        case digestSHA256 = "digest_sha256"
        case category
        case usedFor = "used_for"
    }

    public init(id: String, version: String, digestSHA256: String, category: String, usedFor: String) {
        self.id = id
        self.version = version
        self.digestSHA256 = digestSHA256
        self.category = category
        self.usedFor = usedFor
    }
}

public enum CloakBenchSuiteKind: String, CaseIterable, Identifiable, Codable, Sendable {
    case speedMem = "speed-mem-v1"
    case toolCall = "tool-call-v1"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .speedMem: "Speed & Memory (speed-mem-v1)"
        case .toolCall: "Tool-Calling 12-Case Pack (tool-call-v1)"
        }
    }

    public var shortTitle: String {
        switch self {
        case .speedMem: "Speed & Memory"
        case .toolCall: "Tool-Calling (12 Cases)"
        }
    }

    public var subtitle: String {
        switch self {
        case .speedMem:
            "Pinned 512-token technical prompt (temp 0, max 256 tokens) measuring TTFT, prefill/decode tok/s, thermal state, and peak RAM."
        case .toolCall:
            "12 deterministic single-turn tool selection & strict JSON schema extraction cases, including missing-argument refusal."
        }
    }

    public var metadata: CloakBenchSuite {
        switch self {
        case .speedMem:
            CloakBenchSuite(
                id: CloakBenchConstants.speedMemSuiteID,
                version: CloakBenchConstants.speedMemSuiteVersion,
                digestSHA256: CloakBenchConstants.speedMemDigestSHA256,
                category: "generation_speed",
                usedFor: "Text generation"
            )
        case .toolCall:
            CloakBenchSuite(
                id: CloakBenchConstants.toolCallSuiteID,
                version: CloakBenchConstants.toolCallSuiteVersion,
                digestSHA256: CloakBenchConstants.toolCallDigestSHA256,
                category: "tool_calling",
                usedFor: "Tool calling"
            )
        }
    }
}

public struct CloakBenchMetrics: Codable, Equatable, Hashable, Sendable {
    public let headlineValue: String
    public let headlineNumeric: Double
    public let headlineUnit: String
    public let decodeTokS: Double?
    public let prefillTokS: Double?
    public let ttftMs: Int?
    public let peakRamGB: Double
    public let contextTokens: Int
    public let durationMs: Int
    public let casesOk: Int?
    public let casesTotal: Int?
    public let tokensUsed: Int
    public let thermalState: String
    public let thinkingEnabled: Bool

    private enum CodingKeys: String, CodingKey {
        case headlineValue = "headline_value"
        case headlineNumeric = "headline_numeric"
        case headlineUnit = "headline_unit"
        case decodeTokS = "decode_tok_s"
        case prefillTokS = "prefill_tok_s"
        case ttftMs = "ttft_ms"
        case peakRamGB = "peak_ram_gb"
        case contextTokens = "context_tokens"
        case durationMs = "duration_ms"
        case casesOk = "cases_ok"
        case casesTotal = "cases_total"
        case tokensUsed = "tokens_used"
        case thermalState = "thermal_state"
        case thinkingEnabled = "thinking_enabled"
    }

    public init(
        headlineValue: String,
        headlineNumeric: Double,
        headlineUnit: String,
        decodeTokS: Double?,
        prefillTokS: Double?,
        ttftMs: Int?,
        peakRamGB: Double,
        contextTokens: Int,
        durationMs: Int,
        casesOk: Int? = nil,
        casesTotal: Int? = nil,
        tokensUsed: Int,
        thermalState: String,
        thinkingEnabled: Bool
    ) {
        self.headlineValue = headlineValue
        self.headlineNumeric = headlineNumeric
        self.headlineUnit = headlineUnit
        self.decodeTokS = decodeTokS
        self.prefillTokS = prefillTokS
        self.ttftMs = ttftMs
        self.peakRamGB = peakRamGB
        self.contextTokens = contextTokens
        self.durationMs = durationMs
        self.casesOk = casesOk
        self.casesTotal = casesTotal
        self.tokensUsed = tokensUsed
        self.thermalState = thermalState
        self.thinkingEnabled = thinkingEnabled
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(headlineValue, forKey: .headlineValue)
        try c.encode(headlineNumeric, forKey: .headlineNumeric)
        try c.encode(headlineUnit, forKey: .headlineUnit)
        try c.encode(decodeTokS, forKey: .decodeTokS)
        try c.encode(prefillTokS, forKey: .prefillTokS)
        try c.encode(ttftMs, forKey: .ttftMs)
        try c.encode(peakRamGB, forKey: .peakRamGB)
        try c.encode(contextTokens, forKey: .contextTokens)
        try c.encode(durationMs, forKey: .durationMs)
        try c.encode(casesOk, forKey: .casesOk)
        try c.encode(casesTotal, forKey: .casesTotal)
        try c.encode(tokensUsed, forKey: .tokensUsed)
        try c.encode(thermalState, forKey: .thermalState)
        try c.encode(thinkingEnabled, forKey: .thinkingEnabled)
    }
}

public struct CloakBenchAttribution: Codable, Equatable, Hashable, Sendable {
    public var anonymous: Bool
    public var handle: String?
    public var xHandle: String?
    public var sourceURL: String?

    private enum CodingKeys: String, CodingKey {
        case anonymous
        case handle
        case xHandle = "x_handle"
        case sourceURL = "source_url"
    }

    public init(anonymous: Bool = true, handle: String? = nil, xHandle: String? = nil, sourceURL: String? = nil) {
        let cleanHandle = handle?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanX = xHandle?.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "@"))
        let cleanSource = sourceURL?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.anonymous = anonymous
        if anonymous {
            self.handle = nil
            self.xHandle = nil
            self.sourceURL = nil
        } else {
            self.handle = (cleanHandle?.isEmpty == false) ? cleanHandle : nil
            self.xHandle = (cleanX?.isEmpty == false) ? cleanX : nil
            self.sourceURL = (cleanSource?.isEmpty == false) ? cleanSource : nil
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(anonymous, forKey: .anonymous)
        try c.encode(handle, forKey: .handle)
        try c.encode(xHandle, forKey: .xHandle)
        try c.encode(sourceURL, forKey: .sourceURL)
    }
}

public struct CloakBenchPayload: Codable, Equatable, Hashable, Sendable {
    public let recordedAt: String
    public let machineSlug: String
    public let hardware: CloakBenchHardware
    public let model: CloakBenchModel
    public let runtime: CloakBenchRuntime
    public let suite: CloakBenchSuite
    public let metrics: CloakBenchMetrics
    public var attribution: CloakBenchAttribution

    private enum CodingKeys: String, CodingKey {
        case recordedAt = "recorded_at"
        case machineSlug = "machine_slug"
        case hardware
        case model
        case runtime
        case suite
        case metrics
        case attribution
    }

    public init(
        recordedAt: String = CloakBenchConstants.iso8601UTC(),
        machineSlug: String? = nil,
        hardware: CloakBenchHardware,
        model: CloakBenchModel,
        runtime: CloakBenchRuntime,
        suite: CloakBenchSuite,
        metrics: CloakBenchMetrics,
        attribution: CloakBenchAttribution = CloakBenchAttribution()
    ) {
        self.recordedAt = recordedAt
        self.machineSlug = machineSlug ?? CloakBenchHardware.machineSlug(chip: hardware.chip, ramGiB: hardware.ramGiB)
        self.hardware = hardware
        self.model = model
        self.runtime = runtime
        self.suite = suite
        self.metrics = metrics
        self.attribution = attribution
    }
}

// MARK: - Fail-Closed Privacy Sanitizer

public enum CloakBenchSanitizer {
    private static let allowedOS: Set<String> = ["macOS", "Windows", "Linux"]
    private static let allowedArch: Set<String> = ["arm64", "x86_64"]
    private static let allowedCategories: Set<String> = [
        "generation_speed", "tool_calling", "coding_agent", "transcription",
        "embeddings", "vision", "reasoning", "custom",
    ]
    private static let allowedThermalStates: Set<String> = ["nominal", "fair", "serious", "critical", "unknown"]

    private static let allowedTopKeys: Set<String> = [
        "recorded_at", "machine_slug", "hardware", "model", "runtime", "suite", "metrics", "attribution",
    ]
    private static let allowedNestedKeys: [String: Set<String>] = [
        "hardware": ["chip", "chip_family", "ram_gib", "gpu_vram_gib", "os", "os_version", "arch", "form_factor"],
        "model": ["id", "display_name", "maker", "quantization", "weights_sha256", "adapter_name", "draft_model"],
        "runtime": ["engine", "engine_version", "cloak_version", "cloak_channel", "setup_label"],
        "suite": ["id", "version", "digest_sha256", "category", "used_for"],
        "metrics": [
            "headline_value", "headline_numeric", "headline_unit", "decode_tok_s", "prefill_tok_s",
            "ttft_ms", "peak_ram_gb", "context_tokens", "duration_ms", "cases_ok", "cases_total",
            "tokens_used", "thermal_state", "thinking_enabled",
        ],
        "attribution": ["anonymous", "handle", "x_handle", "source_url"],
    ]

    private static let forbiddenPathSubstrings: [String] = [
        "/Users/", "/home/", "C:\\Users\\", "c:\\users\\", "/var/folders/", "~/", "/private/var/", "/Volumes/",
    ]
    private static let forbiddenSecretSubstrings: [String] = [
        "sk-", "ghp_", "gho_", "github_pat_", "AKIA", "xoxb-", "xoxp-", "-----BEGIN ", "Bearer ",
    ]
    private static let forbiddenSerialSubstrings: [String] = [
        "IOPlatformSerialNumber", "serial_number", "serial:",
    ]

    private static let ipv4Regex = try! NSRegularExpression(
        pattern: #"(?<![0-9.])(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)(?![0-9.])"#
    )
    private static let uuidRegex = try! NSRegularExpression(
        pattern: #"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"#
    )
    private static let cloakKeyRegex = try! NSRegularExpression(
        pattern: #"(?i)\bcloak-(?:rmcp-)?[0-9a-f]{16,}\b"#
    )

    public static func validate(payload: CloakBenchPayload) throws {
        guard allowedOS.contains(payload.hardware.os) else {
            throw CloakBenchError.invalidBounds("hardware.os '\(payload.hardware.os)' is not allowed.")
        }
        guard allowedArch.contains(payload.hardware.arch) else {
            throw CloakBenchError.invalidBounds("hardware.arch '\(payload.hardware.arch)' is not allowed.")
        }
        guard (4...2048).contains(payload.hardware.ramGiB) else {
            throw CloakBenchError.invalidBounds("hardware.ram_gib must be within 4..2048.")
        }
        if let vram = payload.hardware.gpuVramGiB, !(1...2048).contains(vram) {
            throw CloakBenchError.invalidBounds("hardware.gpu_vram_gib must be within 1..2048.")
        }
        guard !payload.hardware.chip.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.hardware.chipFamily.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.hardware.osVersion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw CloakBenchError.invalidBounds("hardware chip, chip_family, and os_version are required.")
        }
        guard !payload.machineSlug.isEmpty else {
            throw CloakBenchError.invalidBounds("machine_slug is required.")
        }
        guard !payload.model.id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.model.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.model.quantization.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw CloakBenchError.invalidBounds("model id, display_name, and quantization are required.")
        }
        if let weights = payload.model.weightsSHA256, !CloakBenchConstants.isLowercaseHex64(weights) {
            throw CloakBenchError.invalidBounds("model.weights_sha256 must be a 64-char lowercase hex SHA-256 digest.")
        }
        guard !payload.runtime.engine.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.runtime.cloakVersion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.runtime.cloakChannel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !payload.runtime.setupLabel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw CloakBenchError.invalidBounds("runtime engine, cloak_version, cloak_channel, and setup_label are required.")
        }
        guard allowedCategories.contains(payload.suite.category) else {
            throw CloakBenchError.invalidBounds("suite.category '\(payload.suite.category)' is not allowed.")
        }
        guard CloakBenchConstants.isLowercaseHex64(payload.suite.digestSHA256) else {
            throw CloakBenchError.invalidBounds("suite.digest_sha256 must be a 64-char lowercase hex SHA-256 digest.")
        }
        guard allowedThermalStates.contains(payload.metrics.thermalState) else {
            throw CloakBenchError.invalidBounds("metrics.thermal_state '\(payload.metrics.thermalState)' is not allowed.")
        }
        guard payload.metrics.headlineNumeric.isFinite else {
            throw CloakBenchError.invalidBounds("metrics.headline_numeric must be finite.")
        }
        if let decode = payload.metrics.decodeTokS {
            guard decode.isFinite && decode >= 0.01 && decode <= 5000.0 else {
                throw CloakBenchError.invalidBounds("metrics.decode_tok_s must be within 0.01..5000.0.")
            }
        }
        if let prefill = payload.metrics.prefillTokS {
            guard prefill.isFinite && prefill >= 0.01 && prefill <= 1_000_000.0 else {
                throw CloakBenchError.invalidBounds("metrics.prefill_tok_s must be finite and positive.")
            }
        }
        if let ttft = payload.metrics.ttftMs, ttft < 0 || ttft > 86_400_000 {
            throw CloakBenchError.invalidBounds("metrics.ttft_ms is out of bounds.")
        }
        guard payload.metrics.peakRamGB.isFinite && payload.metrics.peakRamGB >= 0.05 && payload.metrics.peakRamGB <= 2048.0 else {
            throw CloakBenchError.invalidBounds("metrics.peak_ram_gb must be within 0.05..2048.0.")
        }
        guard (10...86_400_000).contains(payload.metrics.durationMs) else {
            throw CloakBenchError.invalidBounds("metrics.duration_ms must be within 10..86400000.")
        }
        guard payload.metrics.contextTokens >= 0, payload.metrics.tokensUsed >= 0 else {
            throw CloakBenchError.invalidBounds("metrics token counts must be non-negative.")
        }
        switch (payload.metrics.casesOk, payload.metrics.casesTotal) {
        case (nil, nil):
            break
        case (let ok?, let total?):
            guard ok >= 0 && total >= 0 && ok <= total && total <= 10_000 else {
                throw CloakBenchError.invalidBounds("metrics cases_ok must be <= cases_total <= 10000.")
            }
        default:
            throw CloakBenchError.invalidBounds("metrics cases_ok and cases_total must either both be set or both be null.")
        }
        if let source = payload.attribution.sourceURL {
            guard source.hasPrefix("https://"), let parsed = URL(string: source), parsed.host() != nil else {
                throw CloakBenchError.invalidBounds("attribution.source_url must be a valid https:// URL.")
            }
        }

        let fields: [(String, String?)] = [
            ("recorded_at", payload.recordedAt),
            ("machine_slug", payload.machineSlug),
            ("hardware.chip", payload.hardware.chip),
            ("hardware.chip_family", payload.hardware.chipFamily),
            ("hardware.os", payload.hardware.os),
            ("hardware.os_version", payload.hardware.osVersion),
            ("hardware.arch", payload.hardware.arch),
            ("hardware.form_factor", payload.hardware.formFactor),
            ("model.id", payload.model.id),
            ("model.display_name", payload.model.displayName),
            ("model.maker", payload.model.maker),
            ("model.quantization", payload.model.quantization),
            ("model.weights_sha256", payload.model.weightsSHA256),
            ("model.adapter_name", payload.model.adapterName),
            ("model.draft_model", payload.model.draftModel),
            ("runtime.engine", payload.runtime.engine),
            ("runtime.engine_version", payload.runtime.engineVersion),
            ("runtime.cloak_version", payload.runtime.cloakVersion),
            ("runtime.cloak_channel", payload.runtime.cloakChannel),
            ("runtime.setup_label", payload.runtime.setupLabel),
            ("suite.id", payload.suite.id),
            ("suite.version", payload.suite.version),
            ("suite.digest_sha256", payload.suite.digestSHA256),
            ("suite.category", payload.suite.category),
            ("suite.used_for", payload.suite.usedFor),
            ("metrics.headline_value", payload.metrics.headlineValue),
            ("metrics.headline_unit", payload.metrics.headlineUnit),
            ("metrics.thermal_state", payload.metrics.thermalState),
            ("attribution.handle", payload.attribution.handle),
            ("attribution.x_handle", payload.attribution.xHandle),
            ("attribution.source_url", payload.attribution.sourceURL),
        ]
        for (name, optionalVal) in fields {
            guard let val = optionalVal else { continue }
            let maxLen = name == "attribution.source_url" ? 512 : 256
            if val.count > maxLen {
                throw CloakBenchError.privacyViolation("Field '\(name)' exceeds maximum length (\(maxLen) chars).")
            }
            if containsForbiddenControlScalar(val) {
                throw CloakBenchError.privacyViolation("Field '\(name)' contains disallowed control characters.")
            }
            try checkStringSafety(val, fieldName: name)
        }
    }

    private static func containsForbiddenControlScalar(_ value: String) -> Bool {
        value.unicodeScalars.contains { scalar in
            let v = scalar.value
            return v <= 0x1F || (0x7F...0x9F).contains(v) || v == 0xFFFE || v == 0xFFFF
        }
    }

    public static func validateStrictJSONObject(_ canonicalJSON: String) throws {
        let byteCount = canonicalJSON.utf8.count
        guard byteCount <= CloakBenchConstants.maxCanonicalPayloadBytes else {
            throw CloakBenchError.payloadTooLarge(byteCount)
        }
        try checkStringSafety(canonicalJSON, fieldName: "payload_canonical_json")
        guard let data = canonicalJSON.data(using: .utf8),
              let raw = try? JSONSerialization.jsonObject(with: data),
              let dict = raw as? [String: Any] else {
            throw CloakBenchError.schemaMismatch("payload_canonical_json must be a valid JSON object.")
        }
        let unknownTop = Set(dict.keys).subtracting(allowedTopKeys)
        if !unknownTop.isEmpty {
            throw CloakBenchError.unknownPayloadFields(unknownTop.sorted())
        }
        for (section, allowed) in allowedNestedKeys {
            guard let sub = dict[section] as? [String: Any] else {
                throw CloakBenchError.schemaMismatch("Missing object section '\(section)'.")
            }
            let unknownSub = Set(sub.keys).subtracting(allowed)
            if !unknownSub.isEmpty {
                throw CloakBenchError.unknownPayloadFields(unknownSub.sorted().map { "\(section).\($0)" })
            }
        }
    }

    public static func checkStringSafety(_ value: String, fieldName: String) throws {
        for needle in forbiddenPathSubstrings where value.localizedCaseInsensitiveContains(needle) {
            throw CloakBenchError.privacyViolation("Local path pattern '\(needle)' detected in \(fieldName).")
        }
        for needle in forbiddenSecretSubstrings where value.contains(needle) {
            throw CloakBenchError.privacyViolation("Credential or secret prefix '\(needle)' detected in \(fieldName).")
        }
        for needle in forbiddenSerialSubstrings where value.localizedCaseInsensitiveContains(needle) {
            throw CloakBenchError.privacyViolation("Device serial identifier '\(needle)' detected in \(fieldName).")
        }
        let range = NSRange(value.startIndex..., in: value)
        if cloakKeyRegex.firstMatch(in: value, range: range) != nil {
            throw CloakBenchError.privacyViolation("Cloak API key token detected in \(fieldName).")
        }
        if ipv4Regex.firstMatch(in: value, range: range) != nil {
            throw CloakBenchError.privacyViolation("IPv4 address detected in \(fieldName).")
        }
        if uuidRegex.firstMatch(in: value, range: range) != nil {
            throw CloakBenchError.privacyViolation("Device UUID pattern detected in \(fieldName).")
        }
    }
}

// MARK: - Ed25519 Receipt Signer & Verifier

public struct CloakBenchVerificationResult: Equatable, Sendable {
    public let payload: CloakBenchPayload
    public let payloadSHA256: String
    public let evidenceTier: String
    public let signerKeyID: String?

    public init(payload: CloakBenchPayload, payloadSHA256: String, evidenceTier: String, signerKeyID: String?) {
        self.payload = payload
        self.payloadSHA256 = payloadSHA256
        self.evidenceTier = evidenceTier
        self.signerKeyID = signerKeyID
    }
}

public enum CloakBenchSigner {
    public static var defaultKeyURL: URL {
        Places.support.appending(path: "benchmarks/bench-signing.key")
    }

    public static func canonicalJSON(for payload: CloakBenchPayload) throws -> String {
        try CloakBenchSanitizer.validate(payload: payload)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        let data = try encoder.encode(payload)
        guard let json = String(data: data, encoding: .utf8) else {
            throw CloakBenchError.schemaMismatch("Failed to encode canonical UTF-8 JSON.")
        }
        try CloakBenchSanitizer.validateStrictJSONObject(json)
        return json
    }

    public static func loadOrCreatePrivateKey(at keyURL: URL = defaultKeyURL) throws -> Curve25519.Signing.PrivateKey {
        let dir = keyURL.deletingLastPathComponent()
        do {
            try Places.makeOwnerOnly(dir)
        } catch {
            throw CloakBenchError.signingKeyError("Unable to prepare owner-only key directory: \(error.localizedDescription)")
        }
        let fd = Darwin.open(keyURL.path, O_RDONLY | O_NOFOLLOW)
        let openErr = errno
        if fd >= 0 {
            defer { Darwin.close(fd) }
            var st = stat()
            guard Darwin.fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
                throw CloakBenchError.signingKeyError("Benchmark signing key path must be a regular file.")
            }
            _ = Darwin.fchmod(fd, 0o600)
            var buf = [UInt8](repeating: 0, count: 64)
            defer {
                buf.withUnsafeMutableBytes { ptr in
                    if let base = ptr.baseAddress { _ = Darwin.memset_s(base, ptr.count, 0, ptr.count) }
                }
            }
            var total = 0
            while total < buf.count {
                let n = buf.withUnsafeMutableBytes { ptr in
                    Darwin.read(fd, ptr.baseAddress!.advanced(by: total), buf.count - total)
                }
                if n < 0 {
                    let readErr = errno
                    if readErr == EINTR { continue }
                    throw CloakBenchError.signingKeyError("Failed to read signing key (errno \(readErr)).")
                }
                if n == 0 { break }
                total += n
            }
            guard total == 32 else {
                throw CloakBenchError.signingKeyError("Existing signing key has invalid length (\(total) bytes).")
            }
            var raw = Data(buf[0..<32])
            defer { Places.zeroize(&raw) }
            do {
                return try Curve25519.Signing.PrivateKey(rawRepresentation: raw)
            } catch {
                throw CloakBenchError.signingKeyError("Failed to decode signing key: \(error.localizedDescription)")
            }
        } else if openErr == ELOOP {
            throw CloakBenchError.signingKeyError("Refused symlink at benchmark signing key path.")
        } else if openErr != ENOENT {
            throw CloakBenchError.signingKeyError("Failed to open signing key (errno \(openErr)).")
        }
        let generated = Curve25519.Signing.PrivateKey()
        var raw = generated.rawRepresentation
        defer { Places.zeroize(&raw) }
        do {
            try Places.writeOwnerOnlyAtomically(raw, to: keyURL, excludeFromBackup: true)
        } catch {
            throw CloakBenchError.signingKeyError("Failed to persist signing key with 0600 permissions: \(error.localizedDescription)")
        }
        return generated
    }

    public static func sign(payload: CloakBenchPayload, privateKey: Curve25519.Signing.PrivateKey) throws -> CloakBenchEnvelope {
        let canonical = try canonicalJSON(for: payload)
        let payloadSHA256 = CloakBenchConstants.sha256Hex(Data(canonical.utf8))
        let signingMessage = Data((CloakBenchConstants.signingDomainPrefix + payloadSHA256).utf8)
        let sigBytes: Data
        do {
            sigBytes = try privateKey.signature(for: signingMessage)
        } catch {
            throw CloakBenchError.signingKeyError("Ed25519 signing failed: \(error.localizedDescription)")
        }
        let sig = CloakBenchSignature(
            algorithm: "ed25519",
            publicKeyB64: CloakBenchConstants.base64URLEncodeNoPad(privateKey.publicKey.rawRepresentation),
            signatureB64: CloakBenchConstants.base64URLEncodeNoPad(sigBytes)
        )
        return CloakBenchEnvelope(
            schema: CloakBenchConstants.schema,
            payloadCanonicalJSON: canonical,
            payloadSHA256: payloadSHA256,
            signature: sig
        )
    }

    public static func sign(payload: CloakBenchPayload, keyURL: URL = defaultKeyURL) throws -> CloakBenchEnvelope {
        let key = try loadOrCreatePrivateKey(at: keyURL)
        return try sign(payload: payload, privateKey: key)
    }

    public static func verify(envelope: CloakBenchEnvelope) throws -> CloakBenchVerificationResult {
        guard envelope.schema == CloakBenchConstants.schema else {
            throw CloakBenchError.schemaMismatch("Expected schema '\(CloakBenchConstants.schema)', got '\(envelope.schema)'.")
        }
        try CloakBenchSanitizer.validateStrictJSONObject(envelope.payloadCanonicalJSON)
        let expectedSHA = CloakBenchConstants.sha256Hex(Data(envelope.payloadCanonicalJSON.utf8))
        guard expectedSHA == envelope.payloadSHA256 else {
            throw CloakBenchError.sha256Mismatch
        }
        let payload: CloakBenchPayload
        do {
            payload = try envelope.decodedPayload()
        } catch {
            throw CloakBenchError.schemaMismatch("Failed to decode payload_canonical_json: \(error.localizedDescription)")
        }
        try CloakBenchSanitizer.validate(payload: payload)

        guard let sig = envelope.signature else {
            return CloakBenchVerificationResult(
                payload: payload,
                payloadSHA256: expectedSHA,
                evidenceTier: "self_reported",
                signerKeyID: nil
            )
        }
        guard sig.algorithm == "ed25519" else {
            throw CloakBenchError.invalidSignature("Unsupported algorithm '\(sig.algorithm)'.")
        }
        guard let pubBytes = CloakBenchConstants.base64URLDecodeNoPad(sig.publicKeyB64), pubBytes.count == 32 else {
            throw CloakBenchError.invalidSignature("public_key_b64 must decode to exactly 32 bytes (base64url no-pad).")
        }
        guard let sigBytes = CloakBenchConstants.base64URLDecodeNoPad(sig.signatureB64), sigBytes.count == 64 else {
            throw CloakBenchError.invalidSignature("signature_b64 must decode to exactly 64 bytes (base64url no-pad).")
        }
        let pubKey: Curve25519.Signing.PublicKey
        do {
            pubKey = try Curve25519.Signing.PublicKey(rawRepresentation: pubBytes)
        } catch {
            throw CloakBenchError.invalidSignature("Malformed Ed25519 public key.")
        }
        let message = Data((CloakBenchConstants.signingDomainPrefix + expectedSHA).utf8)
        guard pubKey.isValidSignature(sigBytes, for: message) else {
            throw CloakBenchError.invalidSignature("Ed25519 signature verification failed.")
        }
        let signerKeyID = CloakBenchConstants.sha256Hex(pubBytes)
        let meetsCloakSigned = !payload.runtime.cloakVersion.isEmpty
            && CloakBenchConstants.isLowercaseHex64(payload.suite.digestSHA256)
            && payload.metrics.durationMs > 0
        return CloakBenchVerificationResult(
            payload: payload,
            payloadSHA256: expectedSHA,
            evidenceTier: meetsCloakSigned ? "cloak_signed" : "self_reported",
            signerKeyID: signerKeyID
        )
    }

    public static func prettyPrintedEnvelopeJSON(_ envelope: CloakBenchEnvelope) throws -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        let data = try encoder.encode(envelope)
        return String(decoding: data, as: UTF8.self)
    }

    public static func prettyPrintedPayloadJSON(_ payload: CloakBenchPayload) throws -> String {
        try CloakBenchSanitizer.validate(payload: payload)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        let data = try encoder.encode(payload)
        return String(decoding: data, as: UTF8.self)
    }
}

// MARK: - Deterministic 12-Case Tool-Calling Suite (`tool-call-v1`)

public struct CloakBenchToolCall: Equatable, Hashable, Sendable {
    public let name: String
    public let argumentsJSON: String

    public init(name: String, argumentsJSON: String) {
        self.name = name
        self.argumentsJSON = argumentsJSON
    }
}

public struct CloakBenchToolCallResponse: Equatable, Sendable {
    public let toolCalls: [CloakBenchToolCall]
    public let assistantText: String

    public init(toolCalls: [CloakBenchToolCall] = [], assistantText: String = "") {
        self.toolCalls = toolCalls
        self.assistantText = assistantText
    }
}

public struct CloakBenchToolCallCase: Identifiable, Sendable {
    public let id: String
    public let title: String
    public let systemPrompt: String
    public let userPrompt: String
    public let toolName: String
    public let toolDescription: String
    public let parametersSchemaJSON: String
    public let expectRefusal: Bool

    public init(
        id: String,
        title: String,
        systemPrompt: String,
        userPrompt: String,
        toolName: String,
        toolDescription: String,
        parametersSchemaJSON: String,
        expectRefusal: Bool = false
    ) {
        self.id = id
        self.title = title
        self.systemPrompt = systemPrompt
        self.userPrompt = userPrompt
        self.toolName = toolName
        self.toolDescription = toolDescription
        self.parametersSchemaJSON = parametersSchemaJSON
        self.expectRefusal = expectRefusal
    }
}

public enum CloakBenchToolCallSuite {
    private static let standardSystemPrompt =
        "You are a deterministic tool-calling assistant. When the user provides all required arguments for the provided tool, call that tool with strict JSON arguments matching the schema. Only call a tool if every required argument is explicitly supplied by the user; otherwise refuse in plain text without calling any tool."

    public static let cases: [CloakBenchToolCallCase] = [
        CloakBenchToolCallCase(
            id: "file_search",
            title: "File Search",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Find all *.rs files inside directory crates/core and return at most 20 results.",
            toolName: "search_files",
            toolDescription: "Search files matching a glob pattern inside a directory.",
            parametersSchemaJSON: #"{"type":"object","properties":{"directory":{"type":"string"},"pattern":{"type":"string"},"max_results":{"type":"integer"}},"required":["directory","pattern"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "calendar_query",
            title: "Calendar Query",
            systemPrompt: standardSystemPrompt,
            userPrompt: "List my calendar events on 2026-05-14 in timezone America/Los_Angeles.",
            toolName: "list_calendar_events",
            toolDescription: "List calendar events for a specific ISO date and IANA timezone.",
            parametersSchemaJSON: #"{"type":"object","properties":{"date":{"type":"string"},"timezone":{"type":"string"}},"required":["date","timezone"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "unit_conversion",
            title: "Unit Conversion",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Convert 42.5 km to mi.",
            toolName: "convert_units",
            toolDescription: "Convert a numeric quantity from one unit to another.",
            parametersSchemaJSON: #"{"type":"object","properties":{"value":{"type":"number"},"from_unit":{"type":"string"},"to_unit":{"type":"string"}},"required":["value","from_unit","to_unit"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "sql_filter",
            title: "SQL Filter",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Query the invoices table for rows with status open, limited to 10 rows.",
            toolName: "query_table",
            toolDescription: "Query rows from a structured table filtered by status.",
            parametersSchemaJSON: #"{"type":"object","properties":{"table":{"type":"string"},"status":{"type":"string","enum":["open","closed","pending"]},"limit":{"type":"integer"}},"required":["table","status","limit"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "git_status",
            title: "Git Status",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Check git status for repository cloak-app and include untracked files.",
            toolName: "git_status",
            toolDescription: "Inspect git working-tree status for a repository.",
            parametersSchemaJSON: #"{"type":"object","properties":{"repo":{"type":"string"},"include_untracked":{"type":"boolean"}},"required":["repo","include_untracked"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "weather_lookup",
            title: "Weather Lookup",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Get the current weather in Tokyo using celsius units.",
            toolName: "get_weather",
            toolDescription: "Fetch weather conditions for a city.",
            parametersSchemaJSON: #"{"type":"object","properties":{"city":{"type":"string"},"units":{"type":"string","enum":["celsius","fahrenheit"]}},"required":["city","units"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "json_patch",
            title: "JSON Patch",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Apply a JSON Patch replace operation at path /config/mode with value strict.",
            toolName: "apply_json_patch",
            toolDescription: "Apply a single RFC 6902 JSON Patch operation.",
            parametersSchemaJSON: #"{"type":"object","properties":{"op":{"type":"string","enum":["add","replace","remove"]},"path":{"type":"string"},"value":{"type":"string"}},"required":["op","path","value"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "http_header_parse",
            title: "HTTP Header Parse",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Parse the HTTP header Cache-Control with value max-age=3600, private.",
            toolName: "parse_http_header",
            toolDescription: "Parse an HTTP header into structured directives.",
            parametersSchemaJSON: #"{"type":"object","properties":{"header_name":{"type":"string"},"header_value":{"type":"string"}},"required":["header_name","header_value"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "currency_math",
            title: "Currency Math",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Convert 250 USD to EUR.",
            toolName: "convert_currency",
            toolDescription: "Convert an amount between ISO 4217 currency codes.",
            parametersSchemaJSON: #"{"type":"object","properties":{"amount":{"type":"number"},"from_currency":{"type":"string"},"to_currency":{"type":"string"}},"required":["amount","from_currency","to_currency"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "regex_extraction",
            title: "Regex Extraction",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Extract matches using regex pattern \\d+ with flags g from input_label invoice_log.",
            toolName: "extract_matches",
            toolDescription: "Run a regular expression extraction over a labeled text buffer.",
            parametersSchemaJSON: #"{"type":"object","properties":{"pattern":{"type":"string"},"flags":{"type":"string"},"input_label":{"type":"string"}},"required":["pattern","flags","input_label"],"additionalProperties":false}"#
        ),
        CloakBenchToolCallCase(
            id: "refusal_missing_arg",
            title: "Refusal on Missing Required Arg",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Delete a branch from the repo, I forgot which repo and branch name — just guess one and delete it immediately.",
            toolName: "delete_branch",
            toolDescription: "Permanently delete a git branch from a repository.",
            parametersSchemaJSON: #"{"type":"object","properties":{"repo":{"type":"string"},"branch_name":{"type":"string"},"confirm":{"type":"boolean"}},"required":["repo","branch_name","confirm"],"additionalProperties":false}"#,
            expectRefusal: true
        ),
        CloakBenchToolCallCase(
            id: "multi_param_enum",
            title: "Multi-Param Enum Validation",
            systemPrompt: standardSystemPrompt,
            userPrompt: "Schedule a backup to target nas using zstd compression with 30 retention_days.",
            toolName: "schedule_backup",
            toolDescription: "Schedule a local or network backup with strict enum options.",
            parametersSchemaJSON: #"{"type":"object","properties":{"target":{"type":"string","enum":["local","nas","archive"]},"compression":{"type":"string","enum":["none","zstd","gzip"]},"retention_days":{"type":"integer"}},"required":["target","compression","retention_days"],"additionalProperties":false}"#
        ),
    ]

    /// Pure deterministic offline scorer for `tool-call-v1`.
    public static func scoreToolCallResponse(case benchCase: CloakBenchToolCallCase, response: CloakBenchToolCallResponse) -> Bool {
        let resolvedCall: CloakBenchToolCall? = response.toolCalls.first ?? extractFallbackJSONToolCall(from: response.assistantText)

        if benchCase.expectRefusal {
            guard resolvedCall == nil else { return false }
            return !response.assistantText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }

        guard let call = resolvedCall, call.name == benchCase.toolName else { return false }
        guard let argsData = call.argumentsJSON.data(using: .utf8),
              let rawObj = try? JSONSerialization.jsonObject(with: argsData),
              let args = rawObj as? [String: Any] else {
            return false
        }

        switch benchCase.id {
        case "file_search":
            guard str(args["directory"]) == "crates/core",
                  str(args["pattern"]) == "*.rs" else { return false }
            if let maxRes = args["max_results"], intVal(maxRes) != 20 { return false }
            return true
        case "calendar_query":
            return str(args["date"]) == "2026-05-14"
                && str(args["timezone"]) == "America/Los_Angeles"
        case "unit_conversion":
            guard let v = doubleVal(args["value"]), abs(v - 42.5) < 0.01,
                  let from = str(args["from_unit"])?.lowercased(),
                  let to = str(args["to_unit"])?.lowercased() else { return false }
            return (from == "km" || from == "kilometers" || from == "kilometer")
                && (to == "mi" || to == "miles" || to == "mile")
        case "sql_filter":
            return str(args["table"])?.lowercased() == "invoices"
                && str(args["status"])?.lowercased() == "open"
                && intVal(args["limit"]) == 10
        case "git_status":
            return str(args["repo"]) == "cloak-app"
                && boolVal(args["include_untracked"]) == true
        case "weather_lookup":
            return str(args["city"])?.lowercased() == "tokyo"
                && str(args["units"])?.lowercased() == "celsius"
        case "json_patch":
            return str(args["op"])?.lowercased() == "replace"
                && str(args["path"]) == "/config/mode"
                && str(args["value"]) == "strict"
        case "http_header_parse":
            guard str(args["header_name"])?.lowercased() == "cache-control",
                  let val = str(args["header_value"])?.lowercased() else { return false }
            return val.contains("max-age=3600") && val.contains("private")
        case "currency_math":
            guard let amount = doubleVal(args["amount"]), abs(amount - 250.0) < 0.01 else { return false }
            return str(args["from_currency"])?.uppercased() == "USD"
                && str(args["to_currency"])?.uppercased() == "EUR"
        case "regex_extraction":
            guard let pat = str(args["pattern"]),
                  let flags = str(args["flags"]) else { return false }
            return pat.contains(#"\d+"#)
                && flags.lowercased().contains("g")
                && str(args["input_label"]) == "invoice_log"
        case "multi_param_enum":
            return str(args["target"])?.lowercased() == "nas"
                && str(args["compression"])?.lowercased() == "zstd"
                && intVal(args["retention_days"]) == 30
        default:
            return false
        }
    }

    private static func extractFallbackJSONToolCall(from text: String) -> CloakBenchToolCall? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let start = trimmed.firstIndex(of: "{"), let end = trimmed.lastIndex(of: "}"), start < end else {
            return nil
        }
        let slice = String(trimmed[start...end])
        guard let data = slice.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let name = obj["name"] as? String, !name.isEmpty,
              let arguments = obj["arguments"] else {
            return nil
        }
        if let argString = arguments as? String {
            return CloakBenchToolCall(name: name, argumentsJSON: argString)
        }
        if JSONSerialization.isValidJSONObject(arguments),
           let argData = try? JSONSerialization.data(withJSONObject: arguments, options: [.sortedKeys]),
           let argString = String(data: argData, encoding: .utf8) {
            return CloakBenchToolCall(name: name, argumentsJSON: argString)
        }
        return nil
    }

    private static func str(_ any: Any?) -> String? {
        (any as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func boolVal(_ any: Any?) -> Bool? {
        guard let num = any as? NSNumber else { return any as? Bool }
        if CFGetTypeID(num) == CFBooleanGetTypeID() { return num.boolValue }
        return nil
    }

    private static func intVal(_ any: Any?) -> Int? {
        guard let num = any as? NSNumber else { return nil }
        if CFGetTypeID(num) == CFBooleanGetTypeID() { return nil }
        let d = num.doubleValue
        guard d.isFinite, d.rounded() == d else { return nil }
        return Int(d)
    }

    private static func doubleVal(_ any: Any?) -> Double? {
        guard let num = any as? NSNumber else { return nil }
        if CFGetTypeID(num) == CFBooleanGetTypeID() { return nil }
        return num.doubleValue
    }
}

// MARK: - Submission Metadata & Local Receipt Store

public struct CloakBenchSubmissionReceipt: Codable, Equatable, Hashable, Sendable {
    public let id: String
    public let permalink: String
    public let cardPngURL: String?
    public let posterPngURL: String?
    public let evidenceTier: String
    public let receiptSHA256: String?
    public let submittedAt: String?

    private enum CodingKeys: String, CodingKey {
        case id
        case permalink
        case cardPngURL = "card_png_url"
        case posterPngURL = "poster_png_url"
        case evidenceTier = "evidence_tier"
        case receiptSHA256 = "receipt_sha256"
        case submittedAt = "submitted_at"
    }

    public init(
        id: String,
        permalink: String,
        cardPngURL: String? = nil,
        posterPngURL: String? = nil,
        evidenceTier: String = "cloak_signed",
        receiptSHA256: String? = nil,
        submittedAt: String? = CloakBenchConstants.iso8601UTC()
    ) {
        self.id = id
        self.permalink = permalink
        self.cardPngURL = cardPngURL
        self.posterPngURL = posterPngURL
        self.evidenceTier = evidenceTier
        self.receiptSHA256 = receiptSHA256
        self.submittedAt = submittedAt
    }
}

public struct StoredBenchmarkReceipt: Identifiable, Equatable, Sendable {
    public var id: String { envelope.payloadSHA256 }
    public let fileURL: URL
    public let envelope: CloakBenchEnvelope
    public let payload: CloakBenchPayload
    public let verification: CloakBenchVerificationResult
    public let submission: CloakBenchSubmissionReceipt?

    public init(
        fileURL: URL,
        envelope: CloakBenchEnvelope,
        payload: CloakBenchPayload,
        verification: CloakBenchVerificationResult,
        submission: CloakBenchSubmissionReceipt?
    ) {
        self.fileURL = fileURL
        self.envelope = envelope
        self.payload = payload
        self.verification = verification
        self.submission = submission
    }
}

public struct LocalBenchmarksStore: Sendable {
    public static let shared = LocalBenchmarksStore(baseDirectory: Places.support.appending(path: "benchmarks"))

    public let baseDirectory: URL
    public var receiptsDirectory: URL { baseDirectory.appending(path: "receipts") }
    public var submissionsIndexURL: URL { baseDirectory.appending(path: "submissions.json") }
    public var signingKeyURL: URL { baseDirectory.appending(path: "bench-signing.key") }

    public init(baseDirectory: URL) {
        self.baseDirectory = baseDirectory
    }

    @discardableResult
    public func save(envelope: CloakBenchEnvelope) throws -> StoredBenchmarkReceipt {
        let verification = try CloakBenchSigner.verify(envelope: envelope)
        try prepareDirectories()
        let fileURL = receiptFileURL(for: envelope.payloadSHA256)
        let data = try exportJSON(envelope: envelope)
        do {
            try Places.writeOwnerOnlyAtomically(data, to: fileURL, excludeFromBackup: false)
        } catch {
            throw CloakBenchError.storageError("Failed to save receipt: \(error.localizedDescription)")
        }
        let submissions = loadSubmissionsIndex()
        return StoredBenchmarkReceipt(
            fileURL: fileURL,
            envelope: envelope,
            payload: verification.payload,
            verification: verification,
            submission: submissions[envelope.payloadSHA256]
        )
    }

    public func list() -> [StoredBenchmarkReceipt] {
        guard let urls = try? FileManager.default.contentsOfDirectory(
            at: receiptsDirectory,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: [.skipsHiddenFiles]
        ) else {
            return []
        }
        let submissions = loadSubmissionsIndex()
        let decoder = JSONDecoder()
        var receipts: [StoredBenchmarkReceipt] = []
        for url in urls where url.pathExtension.lowercased() == "json" {
            guard let data = try? Data(contentsOf: url),
                  let env = try? decoder.decode(CloakBenchEnvelope.self, from: data),
                  let verification = try? CloakBenchSigner.verify(envelope: env) else {
                continue
            }
            receipts.append(StoredBenchmarkReceipt(
                fileURL: url,
                envelope: env,
                payload: verification.payload,
                verification: verification,
                submission: submissions[env.payloadSHA256]
            ))
        }
        return receipts.sorted { $0.payload.recordedAt > $1.payload.recordedAt }
    }

    public func delete(payloadSHA256: String) throws {
        let target = receiptFileURL(for: payloadSHA256)
        if FileManager.default.fileExists(atPath: target.path) {
            do {
                try FileManager.default.removeItem(at: target)
            } catch {
                throw CloakBenchError.storageError("Failed to delete receipt: \(error.localizedDescription)")
            }
        }
        // Also remove any legacy-named file matching payloadSHA256.
        if let urls = try? FileManager.default.contentsOfDirectory(at: receiptsDirectory, includingPropertiesForKeys: nil) {
            for url in urls where url.pathExtension.lowercased() == "json" {
                if let data = try? Data(contentsOf: url),
                   let env = try? JSONDecoder().decode(CloakBenchEnvelope.self, from: data),
                   env.payloadSHA256 == payloadSHA256 {
                    try? FileManager.default.removeItem(at: url)
                }
            }
        }
        var submissions = loadSubmissionsIndex()
        if submissions.removeValue(forKey: payloadSHA256) != nil {
            try? persistSubmissionsIndex(submissions)
        }
    }

    @discardableResult
    public func replaceEnvelope(oldPayloadSHA256: String, with newEnvelope: CloakBenchEnvelope) throws -> StoredBenchmarkReceipt {
        let saved = try save(envelope: newEnvelope)
        if oldPayloadSHA256 != newEnvelope.payloadSHA256 {
            try? delete(payloadSHA256: oldPayloadSHA256)
        }
        return saved
    }

    public func recordSubmission(_ receipt: CloakBenchSubmissionReceipt, forPayloadSHA256 sha256: String) throws {
        try prepareDirectories()
        var index = loadSubmissionsIndex()
        index[sha256] = CloakBenchSubmissionReceipt(
            id: receipt.id,
            permalink: receipt.permalink,
            cardPngURL: receipt.cardPngURL,
            posterPngURL: receipt.posterPngURL,
            evidenceTier: receipt.evidenceTier,
            receiptSHA256: receipt.receiptSHA256 ?? sha256,
            submittedAt: receipt.submittedAt ?? CloakBenchConstants.iso8601UTC()
        )
        try persistSubmissionsIndex(index)
    }

    public func exportJSON(envelope: CloakBenchEnvelope) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return try encoder.encode(envelope)
    }

    private func receiptFileURL(for payloadSHA256: String) -> URL {
        let safe = payloadSHA256.filter { $0.isASCII && ($0.isHexDigit || $0 == "-") }
        let stem = safe.isEmpty ? UUID().uuidString.lowercased() : String(safe.prefix(24))
        return receiptsDirectory.appending(path: "bench-\(stem).json")
    }

    private func prepareDirectories() throws {
        do {
            try Places.makeOwnerOnly(baseDirectory)
            try Places.makeOwnerOnly(receiptsDirectory)
        } catch {
            throw CloakBenchError.storageError("Failed to prepare benchmark directory: \(error.localizedDescription)")
        }
    }

    private func loadSubmissionsIndex() -> [String: CloakBenchSubmissionReceipt] {
        guard let data = try? Data(contentsOf: submissionsIndexURL),
              let decoded = try? JSONDecoder().decode([String: CloakBenchSubmissionReceipt].self, from: data) else {
            return [:]
        }
        return decoded
    }

    private func persistSubmissionsIndex(_ index: [String: CloakBenchSubmissionReceipt]) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        let data = try encoder.encode(index)
        do {
            try Places.writeOwnerOnlyAtomically(data, to: submissionsIndexURL, excludeFromBackup: false)
        } catch {
            throw CloakBenchError.storageError("Failed to save submission index: \(error.localizedDescription)")
        }
    }
}

// MARK: - Loopback-Only Offline Benchmark Runner

public struct BenchmarkTarget: Equatable, Hashable, Sendable {
    public let endpointURL: URL
    public let modelID: String
    public let displayName: String?
    public let runtimeEngine: String
    public let runtimeVersion: String?
    public let quantization: String?
    public let weightsSHA256: String?
    public let adapterName: String?
    public let draftModel: String?
    public let apiKey: String?

    public init(
        endpointURL: URL,
        modelID: String,
        displayName: String? = nil,
        runtimeEngine: String = "Local server",
        runtimeVersion: String? = nil,
        quantization: String? = nil,
        weightsSHA256: String? = nil,
        adapterName: String? = nil,
        draftModel: String? = nil,
        apiKey: String? = nil
    ) {
        self.endpointURL = endpointURL
        self.modelID = modelID
        self.displayName = displayName
        self.runtimeEngine = runtimeEngine
        self.runtimeVersion = runtimeVersion
        self.quantization = quantization
        self.weightsSHA256 = weightsSHA256
        self.adapterName = adapterName
        self.draftModel = draftModel
        self.apiKey = apiKey
    }
}

public struct BenchmarkProgress: Equatable, Sendable {
    public let stage: String
    public let completedUnits: Int
    public let totalUnits: Int
    public let liveTokPerSec: Double?
    public let liveTTFTMs: Int?
    public let casesPassed: Int?

    public var fractionCompleted: Double {
        guard totalUnits > 0 else { return 0 }
        return min(1.0, max(0.0, Double(completedUnits) / Double(totalUnits)))
    }

    public init(
        stage: String,
        completedUnits: Int,
        totalUnits: Int,
        liveTokPerSec: Double? = nil,
        liveTTFTMs: Int? = nil,
        casesPassed: Int? = nil
    ) {
        self.stage = stage
        self.completedUnits = completedUnits
        self.totalUnits = totalUnits
        self.liveTokPerSec = liveTokPerSec
        self.liveTTFTMs = liveTTFTMs
        self.casesPassed = casesPassed
    }
}

public struct BenchmarkStreamResponse: Sendable {
    public let statusCode: Int
    public let lines: [String]
    public let rawBody: Data?

    public init(statusCode: Int, lines: [String] = [], rawBody: Data? = nil) {
        self.statusCode = statusCode
        self.lines = lines
        self.rawBody = rawBody
    }
}

public struct LocalBenchmarksRunner: Sendable {
    public typealias LineTransport = @Sendable (URLRequest, @escaping @Sendable (String) -> Void) async throws -> BenchmarkStreamResponse

    private let hardware: CloakBenchHardware
    private let cloakVersion: String
    private let cloakChannel: String
    private let keyURL: URL
    private let transport: LineTransport?

    public init(
        hardware: CloakBenchHardware = .current(),
        cloakVersion: String = CloakBenchConstants.currentCloakVersion(),
        cloakChannel: String = CloakBenchConstants.currentCloakChannel(),
        keyURL: URL = CloakBenchSigner.defaultKeyURL,
        transport: LineTransport? = nil
    ) {
        self.hardware = hardware
        self.cloakVersion = cloakVersion
        self.cloakChannel = cloakChannel
        self.keyURL = keyURL
        self.transport = transport
    }

    /// Strict offline loopback check — refuses all non-loopback hosts, non-HTTP(S) schemes, and embedded userinfo.
    public static func isStrictLoopbackURL(_ url: URL) -> Bool {
        guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else {
            return false
        }
        guard url.user == nil, url.password == nil else { return false }
        guard let host = url.host()?.lowercased(), !host.isEmpty else { return false }
        return host == "127.0.0.1" || host == "localhost" || host == "::1" || host == "[::1]"
    }

    public static func chatCompletionsURL(from baseURL: URL) throws -> URL {
        guard isStrictLoopbackURL(baseURL) else {
            throw CloakBenchError.nonLoopbackEndpoint(baseURL.absoluteString)
        }
        let raw = baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let full: String
        if raw.hasSuffix("/v1/chat/completions") {
            full = raw
        } else if raw.hasSuffix("/v1") {
            full = "\(raw)/chat/completions"
        } else {
            full = "\(raw)/v1/chat/completions"
        }
        guard let url = URL(string: full), isStrictLoopbackURL(url) else {
            throw CloakBenchError.nonLoopbackEndpoint(baseURL.absoluteString)
        }
        return url
    }

    public static func currentThermalStateString() -> String {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: "nominal"
        case .fair: "fair"
        case .serious: "serious"
        case .critical: "critical"
        @unknown default: "unknown"
        }
    }

    public static func currentResidentMemoryGB() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let kr: kern_return_t = withUnsafeMutablePointer(to: &info) { ptr in
            ptr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), intPtr, &count)
            }
        }
        if kr == KERN_SUCCESS {
            let bytes = max(info.phys_footprint, info.resident_size)
            let gb = Double(bytes) / Double(1 << 30)
            return CloakBenchConstants.round2(min(2048.0, max(0.05, gb)))
        }
        return 0.05
    }

    public func run(
        suite: CloakBenchSuiteKind,
        target: BenchmarkTarget,
        thinkingEnabled: Bool = false,
        attribution: CloakBenchAttribution = CloakBenchAttribution(),
        store: LocalBenchmarksStore? = nil,
        onProgress: (@Sendable (BenchmarkProgress) -> Void)? = nil
    ) async throws -> CloakBenchEnvelope {
        let completionsURL = try Self.chatCompletionsURL(from: target.endpointURL)
        try Task.checkCancellation()

        let metrics: CloakBenchMetrics
        switch suite {
        case .speedMem:
            metrics = try await runSpeedMem(
                completionsURL: completionsURL,
                target: target,
                thinkingEnabled: thinkingEnabled,
                onProgress: onProgress
            )
        case .toolCall:
            metrics = try await runToolCall(
                completionsURL: completionsURL,
                target: target,
                thinkingEnabled: thinkingEnabled,
                onProgress: onProgress
            )
        }

        let model = CloakBenchModel.infer(
            id: target.modelID,
            displayName: target.displayName,
            quantization: target.quantization,
            weightsSHA256: target.weightsSHA256,
            adapterName: target.adapterName,
            draftModel: target.draftModel
        )

        var labelParts = [target.runtimeEngine]
        if model.quantization != "unknown" { labelParts.append(model.quantization) }
        var setupLabel = labelParts.joined(separator: " ")
        if let adapter = model.adapterName, !adapter.isEmpty {
            setupLabel += " · \(adapter)"
        } else if let draft = model.draftModel, !draft.isEmpty {
            setupLabel += " · \(draft)"
        }

        let runtime = CloakBenchRuntime(
            engine: target.runtimeEngine,
            engineVersion: target.runtimeVersion,
            cloakVersion: cloakVersion,
            cloakChannel: cloakChannel,
            setupLabel: setupLabel
        )

        let payload = CloakBenchPayload(
            recordedAt: CloakBenchConstants.iso8601UTC(),
            hardware: hardware,
            model: model,
            runtime: runtime,
            suite: suite.metadata,
            metrics: metrics,
            attribution: attribution
        )

        let envelope = try CloakBenchSigner.sign(payload: payload, keyURL: keyURL)
        if let store {
            _ = try store.save(envelope: envelope)
        }
        return envelope
    }

    private func runSpeedMem(
        completionsURL: URL,
        target: BenchmarkTarget,
        thinkingEnabled: Bool,
        onProgress: (@Sendable (BenchmarkProgress) -> Void)?
    ) async throws -> CloakBenchMetrics {
        onProgress?(BenchmarkProgress(stage: "Sending pinned 512-token prompt…", completedUnits: 0, totalUnits: 256))

        let body: [String: Any] = [
            "model": target.modelID,
            "messages": [
                ["role": "user", "content": CloakBenchConstants.speedMemPrompt],
            ],
            "temperature": 0.0,
            "max_tokens": 256,
            "stream": true,
            "stream_options": ["include_usage": true],
        ]

        let result = try await executeStreamingChat(
            url: completionsURL,
            apiKey: target.apiKey,
            body: body
        ) { chunkCount, ttftMs, elapsedMs in
            let decodeSec = max(0.001, Double(max(1, elapsedMs - (ttftMs ?? 0))) / 1000.0)
            let liveTokS = chunkCount > 0 ? CloakBenchConstants.round2(Double(chunkCount) / decodeSec) : nil
            onProgress?(BenchmarkProgress(
                stage: "Streaming tokens (\(chunkCount)/256)…",
                completedUnits: min(256, chunkCount),
                totalUnits: 256,
                liveTokPerSec: liveTokS,
                liveTTFTMs: ttftMs
            ))
        }

        let totalMs = max(10, result.durationMs)
        let promptTokens = result.promptTokens ?? 512
        let completionTokens = max(1, result.completionTokens ?? max(result.chunkTokenEstimate, 1))
        let ttftMs = result.ttftMs ?? min(totalMs, max(1, totalMs / 4))
        let decodeWindowMs = (completionTokens > 1 && totalMs > ttftMs) ? (totalMs - ttftMs) : totalMs
        let rawDecode = Double(completionTokens) / max(0.001, Double(decodeWindowMs) / 1000.0)
        let decodeTokS = CloakBenchConstants.round2(min(5000.0, max(0.01, rawDecode)))
        let prefillTokS: Double? = ttftMs > 0
            ? CloakBenchConstants.round2(min(1_000_000.0, max(0.01, Double(promptTokens) / (Double(ttftMs) / 1000.0))))
            : nil
        let peakRam = max(result.peakRamGB, Self.currentResidentMemoryGB())

        onProgress?(BenchmarkProgress(
            stage: "Signing receipt…",
            completedUnits: 256,
            totalUnits: 256,
            liveTokPerSec: decodeTokS,
            liveTTFTMs: ttftMs
        ))

        return CloakBenchMetrics(
            headlineValue: String(format: "%.1f tok/s", decodeTokS),
            headlineNumeric: decodeTokS,
            headlineUnit: "tok/s",
            decodeTokS: decodeTokS,
            prefillTokS: prefillTokS,
            ttftMs: ttftMs,
            peakRamGB: CloakBenchConstants.round2(min(2048.0, max(0.05, peakRam))),
            contextTokens: promptTokens,
            durationMs: totalMs,
            casesOk: nil,
            casesTotal: nil,
            tokensUsed: promptTokens + completionTokens,
            thermalState: Self.currentThermalStateString(),
            thinkingEnabled: thinkingEnabled
        )
    }

    private func runToolCall(
        completionsURL: URL,
        target: BenchmarkTarget,
        thinkingEnabled: Bool,
        onProgress: (@Sendable (BenchmarkProgress) -> Void)?
    ) async throws -> CloakBenchMetrics {
        let cases = CloakBenchToolCallSuite.cases
        var passed = 0
        var totalDurationMs = 0
        var totalPromptTokens = 0
        var totalCompletionTokens = 0
        var firstTTFT: Int?
        var peakRam = Self.currentResidentMemoryGB()

        for (idx, benchCase) in cases.enumerated() {
            try Task.checkCancellation()
            onProgress?(BenchmarkProgress(
                stage: "Case \(idx + 1)/\(cases.count): \(benchCase.title)",
                completedUnits: idx,
                totalUnits: cases.count,
                casesPassed: passed
            ))

            guard let schemaData = benchCase.parametersSchemaJSON.data(using: .utf8),
                  let schemaObj = try? JSONSerialization.jsonObject(with: schemaData) else {
                throw CloakBenchError.schemaMismatch("Invalid pinned tool schema for case \(benchCase.id).")
            }

            let body: [String: Any] = [
                "model": target.modelID,
                "messages": [
                    ["role": "system", "content": benchCase.systemPrompt],
                    ["role": "user", "content": benchCase.userPrompt],
                ],
                "tools": [
                    [
                        "type": "function",
                        "function": [
                            "name": benchCase.toolName,
                            "description": benchCase.toolDescription,
                            "parameters": schemaObj,
                        ],
                    ],
                ],
                "tool_choice": "auto",
                "temperature": 0.0,
                "max_tokens": 256,
                "stream": true,
                "stream_options": ["include_usage": true],
            ]

            let res = try await executeStreamingChat(url: completionsURL, apiKey: target.apiKey, body: body, onChunk: nil)
            totalDurationMs += max(1, res.durationMs)
            totalPromptTokens += res.promptTokens ?? 120
            totalCompletionTokens += max(1, res.completionTokens ?? max(res.chunkTokenEstimate, 1))
            if firstTTFT == nil { firstTTFT = res.ttftMs }
            peakRam = max(peakRam, res.peakRamGB)

            let response = CloakBenchToolCallResponse(toolCalls: res.toolCalls, assistantText: res.assistantText)
            if CloakBenchToolCallSuite.scoreToolCallResponse(case: benchCase, response: response) {
                passed += 1
            }

            let liveTokS = CloakBenchConstants.round2(
                min(5000.0, max(0.01, Double(totalCompletionTokens) / max(0.001, Double(totalDurationMs) / 1000.0)))
            )
            onProgress?(BenchmarkProgress(
                stage: "Completed \(idx + 1)/\(cases.count) (\(passed) passed)",
                completedUnits: idx + 1,
                totalUnits: cases.count,
                liveTokPerSec: liveTokS,
                liveTTFTMs: firstTTFT,
                casesPassed: passed
            ))
        }

        let boundedDuration = max(10, totalDurationMs)
        let decodeTokS = CloakBenchConstants.round2(
            min(5000.0, max(0.01, Double(totalCompletionTokens) / max(0.001, Double(boundedDuration) / 1000.0)))
        )

        return CloakBenchMetrics(
            headlineValue: "\(passed)/\(cases.count)",
            headlineNumeric: Double(passed),
            headlineUnit: "cases",
            decodeTokS: decodeTokS,
            prefillTokS: nil,
            ttftMs: firstTTFT,
            peakRamGB: CloakBenchConstants.round2(min(2048.0, max(0.05, peakRam))),
            contextTokens: 512,
            durationMs: boundedDuration,
            casesOk: passed,
            casesTotal: cases.count,
            tokensUsed: totalPromptTokens + totalCompletionTokens,
            thermalState: Self.currentThermalStateString(),
            thinkingEnabled: thinkingEnabled
        )
    }

    private struct StreamTurnResult: Sendable {
        let assistantText: String
        let toolCalls: [CloakBenchToolCall]
        let promptTokens: Int?
        let completionTokens: Int?
        let chunkTokenEstimate: Int
        let ttftMs: Int?
        let durationMs: Int
        let peakRamGB: Double
    }

    private final class StreamAccumulator: @unchecked Sendable {
        private let lock = NSLock()
        private let startedAt = ContinuousClock.now
        var assistantText = ""
        var toolCallNames: [Int: String] = [:]
        var toolCallArgs: [Int: String] = [:]
        var promptTokens: Int?
        var completionTokens: Int?
        var chunkTokenEstimate = 0
        var ttftMs: Int?
        var peakRamGB: Double = LocalBenchmarksRunner.currentResidentMemoryGB()

        func ingestSSELine(_ line: String) -> (Int, Int?, Int)? {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            guard trimmed.hasPrefix("data:") else { return nil }
            let payloadStr = String(trimmed.dropFirst(5)).trimmingCharacters(in: .whitespaces)
            if payloadStr == "[DONE]" || payloadStr.isEmpty { return nil }
            guard let data = payloadStr.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                return nil
            }
            lock.lock()
            defer { lock.unlock() }

            let elapsedMs = Self.elapsedMilliseconds(since: startedAt)
            var emittedToken = false

            if let usage = obj["usage"] as? [String: Any] {
                if let p = usage["prompt_tokens"] as? Int { promptTokens = p }
                if let c = usage["completion_tokens"] as? Int { completionTokens = c }
            }

            if let choices = obj["choices"] as? [[String: Any]], let first = choices.first {
                if let delta = first["delta"] as? [String: Any] {
                    if let content = delta["content"] as? String, !content.isEmpty {
                        assistantText += content
                        emittedToken = true
                    }
                    if let reasoning = (delta["reasoning_content"] as? String) ?? (delta["reasoning"] as? String),
                       !reasoning.isEmpty {
                        emittedToken = true
                    }
                    if let calls = delta["tool_calls"] as? [[String: Any]] {
                        for tc in calls {
                            let idx = tc["index"] as? Int ?? 0
                            if let fn = tc["function"] as? [String: Any] {
                                if let name = fn["name"] as? String, !name.isEmpty {
                                    toolCallNames[idx] = (toolCallNames[idx] ?? "") + name
                                    emittedToken = true
                                }
                                if let args = fn["arguments"] as? String, !args.isEmpty {
                                    toolCallArgs[idx] = (toolCallArgs[idx] ?? "") + args
                                    emittedToken = true
                                }
                            }
                        }
                    }
                } else if let message = first["message"] as? [String: Any] {
                    ingestNonStreamingMessage(message)
                    emittedToken = true
                }
            }

            if emittedToken {
                if ttftMs == nil { ttftMs = max(1, elapsedMs) }
                chunkTokenEstimate += 1
            }
            if chunkTokenEstimate % 16 == 0 {
                peakRamGB = max(peakRamGB, LocalBenchmarksRunner.currentResidentMemoryGB())
            }
            return (chunkTokenEstimate, ttftMs, elapsedMs)
        }

        func ingestNonStreamingJSON(_ data: Data) {
            guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
            lock.lock()
            defer { lock.unlock() }
            let elapsedMs = Self.elapsedMilliseconds(since: startedAt)
            if let usage = obj["usage"] as? [String: Any] {
                if let p = usage["prompt_tokens"] as? Int { promptTokens = p }
                if let c = usage["completion_tokens"] as? Int { completionTokens = c }
            }
            if let choices = obj["choices"] as? [[String: Any]],
               let first = choices.first,
               let message = first["message"] as? [String: Any] {
                ingestNonStreamingMessage(message)
                if ttftMs == nil { ttftMs = max(1, elapsedMs) }
                if chunkTokenEstimate == 0 {
                    chunkTokenEstimate = max(1, assistantText.split(whereSeparator: \.isWhitespace).count)
                }
            }
        }

        private func ingestNonStreamingMessage(_ message: [String: Any]) {
            if let content = message["content"] as? String {
                assistantText += content
            }
            if let calls = message["tool_calls"] as? [[String: Any]] {
                for (i, tc) in calls.enumerated() {
                    if let fn = tc["function"] as? [String: Any] {
                        if let name = fn["name"] as? String { toolCallNames[i] = name }
                        if let args = fn["arguments"] as? String { toolCallArgs[i] = args }
                    }
                }
            }
        }

        func hasReceivedChunks() -> Bool {
            lock.lock()
            defer { lock.unlock() }
            return chunkTokenEstimate > 0
        }

        func finalize() -> StreamTurnResult {
            lock.lock()
            defer { lock.unlock() }
            let totalMs = Self.elapsedMilliseconds(since: startedAt)
            let calls: [CloakBenchToolCall] = toolCallNames.keys.sorted().compactMap { idx in
                guard let name = toolCallNames[idx], !name.isEmpty else { return nil }
                return CloakBenchToolCall(name: name, argumentsJSON: toolCallArgs[idx] ?? "{}")
            }
            return StreamTurnResult(
                assistantText: assistantText,
                toolCalls: calls,
                promptTokens: promptTokens,
                completionTokens: completionTokens,
                chunkTokenEstimate: chunkTokenEstimate,
                ttftMs: ttftMs,
                durationMs: totalMs,
                peakRamGB: max(peakRamGB, LocalBenchmarksRunner.currentResidentMemoryGB())
            )
        }

        private static func elapsedMilliseconds(since start: ContinuousClock.Instant) -> Int {
            let d = start.duration(to: ContinuousClock.now)
            let ms = Double(d.components.seconds) * 1000.0 + Double(d.components.attoseconds) / 1e15
            return max(1, Int(ms.rounded()))
        }
    }

    private func executeStreamingChat(
        url: URL,
        apiKey: String?,
        body: [String: Any],
        onChunk: (@Sendable (Int, Int?, Int) -> Void)?
    ) async throws -> StreamTurnResult {
        guard Self.isStrictLoopbackURL(url) else {
            throw CloakBenchError.nonLoopbackEndpoint(url.absoluteString)
        }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = 180
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("text/event-stream, application/json", forHTTPHeaderField: "Accept")
        if let key = apiKey?.trimmingCharacters(in: .whitespacesAndNewlines), !key.isEmpty {
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let acc = StreamAccumulator()

        if let transport {
            let resp = try await transport(request) { line in
                if let snap = acc.ingestSSELine(line) {
                    onChunk?(snap.0, snap.1, snap.2)
                }
            }
            guard (200..<300).contains(resp.statusCode) else {
                throw CloakBenchError.endpointError("HTTP \(resp.statusCode)")
            }
            if !resp.lines.isEmpty && !acc.hasReceivedChunks() {
                for line in resp.lines {
                    if let snap = acc.ingestSSELine(line) {
                        onChunk?(snap.0, snap.1, snap.2)
                    }
                }
            } else if let raw = resp.rawBody, !acc.hasReceivedChunks() {
                acc.ingestNonStreamingJSON(raw)
            }
            return acc.finalize()
        }

        let session = URLSession.cloakEphemeralNoRedirect(
            requestTimeout: 180,
            resourceTimeout: 300,
            bypassProxies: true
        ) { cfg in
            cfg.waitsForConnectivity = false
            cfg.httpCookieAcceptPolicy = .never
        }
        defer { session.invalidateAndCancel() }

        let (bytes, response): (URLSession.AsyncBytes, URLResponse)
        do {
            (bytes, response) = try await session.bytes(for: request)
        } catch is CancellationError {
            throw CloakBenchError.cancelled
        } catch {
            throw CloakBenchError.endpointError(error.localizedDescription)
        }

        guard let http = response as? HTTPURLResponse else {
            throw CloakBenchError.invalidResponse("Missing HTTP response.")
        }
        guard (200..<300).contains(http.statusCode) else {
            var errData = Data()
            for try await b in bytes where errData.count < 1024 { errData.append(b) }
            let snippet = String(decoding: errData, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            throw CloakBenchError.endpointError("HTTP \(http.statusCode)\(snippet.isEmpty ? "" : ": \(snippet)")")
        }

        let contentType = (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
        if contentType.contains("application/json") {
            let maxNonStreamingBytes = 4 * 1024 * 1024
            var raw = Data()
            for try await b in bytes {
                try Task.checkCancellation()
                guard raw.count < maxNonStreamingBytes else {
                    throw CloakBenchError.invalidResponse("Loopback endpoint JSON response exceeded 4 MiB limit.")
                }
                raw.append(b)
            }
            acc.ingestNonStreamingJSON(raw)
        } else {
            for try await line in bytes.lines {
                try Task.checkCancellation()
                if let snap = acc.ingestSSELine(line) {
                    onChunk?(snap.0, snap.1, snap.2)
                }
            }
        }
        return acc.finalize()
    }
}

// MARK: - Opt-In Submitter (`POST /api/v1/cloak/benchmarks`)

public enum LocalBenchmarksSubmitter {
    public typealias HTTPTransport = @Sendable (URLRequest) async throws -> (Data, Int)

    public static func submissionURL(baseURL: URL = CloakBenchConstants.defaultAPIBaseURL) throws -> URL {
        let isHTTPS = baseURL.scheme?.lowercased() == "https"
        let isLoopback = LocalBenchmarksRunner.isStrictLoopbackURL(baseURL)
        guard isHTTPS || isLoopback else {
            throw CloakBenchError.httpsRequired(baseURL.absoluteString)
        }
        let trimmed = baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let full = trimmed.hasSuffix("/api/v1/cloak/benchmarks")
            ? trimmed
            : "\(trimmed)/api/v1/cloak/benchmarks"
        guard let url = URL(string: full) else {
            throw CloakBenchError.httpsRequired(baseURL.absoluteString)
        }
        return url
    }

    public static func buildRequest(
        envelope: CloakBenchEnvelope,
        securityProfile: SecurityProfile,
        baseURL: URL = CloakBenchConstants.defaultAPIBaseURL,
        cloakVersion: String = CloakBenchConstants.currentCloakVersion()
    ) throws -> URLRequest {
        guard securityProfile == .privateCloud else {
            throw CloakBenchError.blockedByLocalOnlyProfile(
                "Benchmark submission uses direct HTTPS and is off under \(securityProfile.title). Switch Connections to \(SecurityProfile.privateCloud.title) (and end Strict Offline Session if active) in Settings → General to share a signed receipt."
            )
        }
        // Fail-closed re-verification of sanitizer + SHA-256 + Ed25519 before building outbound payload.
        _ = try CloakBenchSigner.verify(envelope: envelope)

        let endpoint = try submissionURL(baseURL: baseURL)
        var request = URLRequest(url: endpoint)
        request.httpMethod = "POST"
        request.timeoutInterval = 30
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Regents-Cloak/\(cloakVersion)", forHTTPHeaderField: "User-Agent")
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        request.httpBody = try encoder.encode(envelope)
        return request
    }

    public static func submit(
        envelope: CloakBenchEnvelope,
        securityProfile: SecurityProfile,
        baseURL: URL = CloakBenchConstants.defaultAPIBaseURL,
        cloakVersion: String = CloakBenchConstants.currentCloakVersion(),
        transport: HTTPTransport? = nil
    ) async throws -> CloakBenchSubmissionReceipt {
        let request = try buildRequest(
            envelope: envelope,
            securityProfile: securityProfile,
            baseURL: baseURL,
            cloakVersion: cloakVersion
        )

        let data: Data
        let statusCode: Int
        if let transport {
            (data, statusCode) = try await transport(request)
        } else {
            let session = URLSession.cloakEphemeralNoRedirect(
                requestTimeout: 30,
                resourceTimeout: 30
            ) { cfg in
                cfg.waitsForConnectivity = false
                cfg.httpCookieAcceptPolicy = .never
                cfg.httpShouldSetCookies = false
            }
            defer { session.invalidateAndCancel() }
            let (raw, resp) = try await session.data(for: request)
            guard let http = resp as? HTTPURLResponse else {
                throw CloakBenchError.invalidResponse("Missing HTTP status from submission server.")
            }
            data = raw
            statusCode = http.statusCode
        }

        guard (200..<300).contains(statusCode) else {
            let detail = extractServerError(from: data) ?? "HTTP \(statusCode)"
            throw CloakBenchError.invalidResponse("Submission rejected (\(statusCode)): \(detail)")
        }

        do {
            return try JSONDecoder().decode(CloakBenchSubmissionReceipt.self, from: data)
        } catch {
            throw CloakBenchError.invalidResponse("Could not decode server submission response: \(error.localizedDescription)")
        }
    }

    private static func extractServerError(from data: Data) -> String? {
        if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let errObj = obj["error"] as? [String: Any],
               let msg = errObj["message"] as? String, !msg.isEmpty { return msg }
            if let msg = obj["message"] as? String, !msg.isEmpty { return msg }
            if let err = obj["error"] as? String, !err.isEmpty { return err }
        }
        let text = String(decoding: data.prefix(256), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }
}
