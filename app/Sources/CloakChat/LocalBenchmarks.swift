import CloakControl
import CloakFFI
import CryptoKit
import Darwin
import Foundation
import Metal
import Synchronization

// MARK: - Internal FFI Wire Helpers

private struct BenchContractWire: Decodable, Sendable {
    let schema, defaultApiBaseUrl, trustBoundariesUrl, benchmarksHubUrl: String
    let speedMemSuite, toolCallSuite: CloakBenchSuite
    let toolCallCases: [CloakBenchToolCallCase]
}

private struct StoredReceiptWire: Decodable, Sendable {
    let path: String
    let envelope: CloakBenchEnvelope
    let verification: CloakBenchVerificationResult
    let submission: CloakBenchSubmissionReceipt?

    func toStored() -> StoredBenchmarkReceipt {
        StoredBenchmarkReceipt(
            fileURL: URL(fileURLWithPath: path),
            envelope: envelope,
            payload: verification.payload,
            verification: verification,
            submission: submission
        )
    }
}

private struct BenchRunConfigWire: Encodable, Sendable {
    let suite, endpoint, modelId, runtimeEngine, cloakVersion, cloakChannel, thermalState, keyPath: String
    let displayName, quantization, weightsSha256, runtimeVersion, adapterName, draftModel, apiKey, saveBenchDir: String?
    let thinkingEnabled: Bool
    let hardwareOverride: CloakBenchHardware
    let attribution: CloakBenchAttribution
}

private struct BenchRunPollWire: Decodable, Sendable {
    let taskId, status: String
    let progress: BenchmarkProgress?
    let envelope: CloakBenchEnvelope?
    let errorCode, errorMessage: String?
}

private struct EmptyWire: Decodable, Sendable {}
private struct PayloadParam: Encodable { let payload: CloakBenchPayload }
private struct EnvelopeParam: Encodable { let envelope: CloakBenchEnvelope }
private struct JSONOut: Decodable { let json: String }
private struct TaskIDWire: Codable, Sendable { let taskId: String }

private struct BenchSubmitWire: Encodable, Sendable {
    let envelope: CloakBenchEnvelope
    let securityProfile: SecurityProfile
    let offlineSessionEnforced: Bool
    let baseUrl, cloakVersion: String
}

private func benchInvoke<P: Encodable, R: Decodable>(_ op: String, params: P) throws -> R {
    do { return try CloakFFI.invoke(op, params: params) }
    catch { throw CloakBenchError.fromFFI(error) }
}

private func benchInvokeDetached<P: Encodable & Sendable, R: Decodable & Sendable>(_ op: String, params: P) async throws -> R {
    do { return try await CloakFFI.invokeDetached(op, params: params) }
    catch { throw CloakBenchError.fromFFI(error) }
}

private func extractServerError(_ data: Data?, fallback: String) -> String {
    guard let data, !data.isEmpty else { return fallback }
    struct ErrP: Encodable { let bodyBase64: String }
    struct ErrO: Decodable { let detail: String? }
    return (try? CloakFFI.invoke("benchmarks.extract_server_error", params: ErrP(bodyBase64: data.base64EncodedString())) as ErrO)?.detail ?? fallback
}

// MARK: - Constants & Shared Contract (`cloak-bench/1`)

public enum CloakBenchConstants {
    fileprivate static let contract: BenchContractWire = {
        do { return try CloakFFI.invoke("benchmarks.constants") }
        catch { preconditionFailure("cloak-ffi benchmarks.constants unavailable: \(error)") }
    }()

    public static var schema: String { contract.schema }
    public static var defaultAPIBaseURL: URL { URL(string: contract.defaultApiBaseUrl)! }
    public static var trustBoundariesURL: URL { URL(string: contract.trustBoundariesUrl)! }
    public static var benchmarksHubURL: URL { URL(string: contract.benchmarksHubUrl)! }
    public static var speedMemDigestSHA256: String { contract.speedMemSuite.digestSHA256 }
    public static var toolCallDigestSHA256: String { contract.toolCallSuite.digestSHA256 }

    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public static func base64URLEncodeNoPad(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    public static func base64URLDecodeNoPad(_ string: String) -> Data? {
        guard !string.isEmpty, !string.contains("="), !string.contains("+"), !string.contains("/") else { return nil }
        let standard = string.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        let rem = standard.count % 4
        if rem == 1 { return nil }
        return Data(base64Encoded: rem == 0 ? standard : standard + String(repeating: "=", count: 4 - rem))
    }

    public static func currentCloakVersion() -> String {
        if let short = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String,
           !short.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return short.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return "0.11.0"
    }

    public static func currentCloakChannel() -> String { Places.isDev ? "macos-dev" : "macos" }

    private static let utcISO8601Style = Date.ISO8601FormatStyle(timeZone: TimeZone(secondsFromGMT: 0)!)
    public static func iso8601UTC(_ date: Date = .now) -> String { utcISO8601Style.format(date) }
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
        case .nonLoopbackEndpoint(let m), .blockedByLocalOnlyProfile(let m), .httpsRequired(let m),
             .privacyViolation(let m), .invalidBounds(let m), .schemaMismatch(let m),
             .invalidSignature(let m), .signingKeyError(let m), .endpointError(let m),
             .invalidResponse(let m), .storageError(let m):
            m
        case .unknownPayloadFields(let fields):
            "Unexpected fields rejected by strict schema check: \(fields.joined(separator: ", "))"
        case .payloadTooLarge(let bytes):
            "Canonical benchmark payload exceeds 32,768 bytes (\(bytes) bytes)."
        case .sha256Mismatch:
            "Receipt payload SHA-256 digest does not match payload_canonical_json."
        case .cancelled:
            "Benchmark cancelled."
        }
    }

    static func fromFFI(_ error: Error) -> CloakBenchError {
        if let benchErr = error as? CloakBenchError { return benchErr }
        if let ffi = error as? CloakFFIError { return fromCode(ffi.code, message: ffi.message) }
        if error is EncodingError { return .invalidBounds(error.localizedDescription) }
        return .invalidResponse(error.localizedDescription)
    }

    static func fromCode(_ code: String, message: String) -> CloakBenchError {
        switch code {
        case "non_loopback_endpoint": .nonLoopbackEndpoint(message)
        case "blocked_by_local_only_profile": .blockedByLocalOnlyProfile(message)
        case "https_required": .httpsRequired(message)
        case "privacy_violation": .privacyViolation(message)
        case "invalid_bounds", "invalid_argument": .invalidBounds(message)
        case "schema_mismatch": .schemaMismatch(message)
        case "unknown_payload_fields":
            .unknownPayloadFields(message.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty })
        case "payload_too_large": .payloadTooLarge(Int(message) ?? 0)
        case "sha256_mismatch": .sha256Mismatch
        case "invalid_signature": .invalidSignature(message)
        case "signing_key_error": .signingKeyError(message)
        case "endpoint_error": .endpointError(message)
        case "storage_error": .storageError(message)
        case "cancelled": .cancelled
        default: .invalidResponse(message)
        }
    }
}

// MARK: - Wire Schema (`cloak-bench/1`)

public struct CloakBenchSignature: Codable, Equatable, Hashable, Sendable {
    public let algorithm, publicKeyB64, signatureB64: String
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
    public let schema, payloadCanonicalJSON, payloadSHA256: String
    public let signature: CloakBenchSignature?
    private enum CodingKeys: String, CodingKey {
        case schema, signature
        case payloadCanonicalJSON = "payload_canonical_json"
        case payloadSHA256 = "payload_sha256"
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

    public func decodedPayload() throws -> CloakBenchPayload {
        guard let data = payloadCanonicalJSON.data(using: .utf8) else {
            throw CloakBenchError.schemaMismatch("payload_canonical_json is not valid UTF-8")
        }
        return try JSONDecoder().decode(CloakBenchPayload.self, from: data)
    }
}

public struct CloakBenchHardware: Codable, Equatable, Hashable, Sendable {
    public let chip, chipFamily, os, osVersion, arch: String
    public let ramGiB: Int
    public let gpuVramGiB: Int?
    public let formFactor: String?
    private enum CodingKeys: String, CodingKey {
        case chip, os, arch
        case chipFamily = "chip_family"
        case ramGiB = "ram_gib"
        case gpuVramGiB = "gpu_vram_gib"
        case osVersion = "os_version"
        case formFactor = "form_factor"
    }

    public init(
        chip: String, chipFamily: String, ramGiB: Int, gpuVramGiB: Int? = nil,
        os: String = "macOS", osVersion: String, arch: String = "arm64", formFactor: String? = nil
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

    public var summaryLabel: String { "\(chip) · \(ramGiB) GB" }

    public static func current(
        brandString: String? = nil,
        memoryBytes: UInt64? = nil,
        graphicsLimitBytes: UInt64? = nil
    ) -> CloakBenchHardware {
        let chip = (brandString ?? readSysctlString("machdep.cpu.brand_string") ?? "Apple Silicon")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let family = chip.lowercased().hasPrefix("apple ")
            ? String(chip.dropFirst(6)).trimmingCharacters(in: .whitespacesAndNewlines)
            : (chip.isEmpty ? "Apple Silicon" : chip)
        let ramGiB = max(4, min(2048, Int((Double(memoryBytes ?? ProcessInfo.processInfo.physicalMemory) / Double(1 << 30)).rounded())))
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
        return CloakBenchHardware(
            chip: chip, chipFamily: family, ramGiB: ramGiB, gpuVramGiB: vramGiB,
            os: "macOS", osVersion: osVersion, arch: arch,
            formFactor: generalizedFormFactor(hwModel: readSysctlString("hw.model"))
        )
    }

    private static func generalizedFormFactor(hwModel: String?) -> String? {
        guard let lower = hwModel?.lowercased() else { return "Mac" }
        let table = [
            ("macbookpro", "MacBook Pro"), ("macbookair", "MacBook Air"), ("macmini", "Mac mini"),
            ("macstudio", "Mac Studio"), ("macpro", "Mac Pro"), ("imac", "iMac"),
        ]
        return table.first { lower.contains($0.0) }?.1 ?? (lower.hasPrefix("mac") ? "Mac" : nil)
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
    public let id, displayName, quantization: String
    public let maker, weightsSHA256, adapterName, draftModel: String?
    private enum CodingKeys: String, CodingKey {
        case id, maker, quantization
        case displayName = "display_name"
        case weightsSHA256 = "weights_sha256"
        case adapterName = "adapter_name"
        case draftModel = "draft_model"
    }

    public init(
        id: String, displayName: String, maker: String? = nil, quantization: String = "unknown",
        weightsSHA256: String? = nil, adapterName: String? = nil, draftModel: String? = nil
    ) {
        self.id = id
        self.displayName = displayName
        self.maker = maker
        self.quantization = quantization
        self.weightsSHA256 = weightsSHA256
        self.adapterName = adapterName
        self.draftModel = draftModel
    }
}

public struct CloakBenchRuntime: Codable, Equatable, Hashable, Sendable {
    public let engine, cloakVersion, cloakChannel, setupLabel: String
    public let engineVersion: String?
    private enum CodingKeys: String, CodingKey {
        case engine
        case engineVersion = "engine_version"
        case cloakVersion = "cloak_version"
        case cloakChannel = "cloak_channel"
        case setupLabel = "setup_label"
    }

    public init(
        engine: String, engineVersion: String? = nil,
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
}

public struct CloakBenchSuite: Codable, Equatable, Hashable, Sendable {
    public let id, version, digestSHA256, category, usedFor: String
    private enum CodingKeys: String, CodingKey {
        case id, version, category
        case digestSHA256 = "digest_sha256"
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
        self == .speedMem ? "Speed & Memory (speed-mem-v1)" : "Tool-Calling 12-Case Pack (tool-call-v1)"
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
        self == .speedMem ? CloakBenchConstants.contract.speedMemSuite : CloakBenchConstants.contract.toolCallSuite
    }
}

public struct CloakBenchMetrics: Codable, Equatable, Hashable, Sendable {
    public let headlineValue, headlineUnit, thermalState: String
    public let headlineNumeric, peakRamGB: Double
    public let decodeTokS, prefillTokS: Double?
    public let ttftMs, casesOk, casesTotal: Int?
    public let contextTokens, durationMs, tokensUsed: Int
    public let thinkingEnabled: Bool

    private enum CodingKeys: String, CodingKey {
        case headlineValue = "headline_value", headlineNumeric = "headline_numeric", headlineUnit = "headline_unit"
        case decodeTokS = "decode_tok_s", prefillTokS = "prefill_tok_s", ttftMs = "ttft_ms"
        case peakRamGB = "peak_ram_gb", contextTokens = "context_tokens", durationMs = "duration_ms"
        case casesOk = "cases_ok", casesTotal = "cases_total", tokensUsed = "tokens_used"
        case thermalState = "thermal_state", thinkingEnabled = "thinking_enabled"
    }

    public init(
        headlineValue: String, headlineNumeric: Double, headlineUnit: String,
        decodeTokS: Double?, prefillTokS: Double?, ttftMs: Int?,
        peakRamGB: Double, contextTokens: Int, durationMs: Int,
        casesOk: Int? = nil, casesTotal: Int? = nil, tokensUsed: Int,
        thermalState: String, thinkingEnabled: Bool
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
}

public struct CloakBenchAttribution: Codable, Equatable, Hashable, Sendable {
    public var anonymous: Bool
    public var handle, xHandle, sourceURL: String?
    private enum CodingKeys: String, CodingKey {
        case anonymous, handle
        case xHandle = "x_handle"
        case sourceURL = "source_url"
    }

    public init(anonymous: Bool = true, handle: String? = nil, xHandle: String? = nil, sourceURL: String? = nil) {
        self.anonymous = anonymous
        if anonymous {
            self.handle = nil
            self.xHandle = nil
            self.sourceURL = nil
        } else {
            let clean: (String?) -> String? = {
                guard let s = $0?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty else { return nil }
                return s
            }
            self.handle = clean(handle)
            self.xHandle = clean(xHandle).flatMap { clean($0.trimmingCharacters(in: CharacterSet(charactersIn: "@"))) }
            self.sourceURL = clean(sourceURL)
        }
    }
}

public struct CloakBenchPayload: Codable, Equatable, Hashable, Sendable {
    public let recordedAt, machineSlug: String
    public let hardware: CloakBenchHardware
    public let model: CloakBenchModel
    public let runtime: CloakBenchRuntime
    public let suite: CloakBenchSuite
    public let metrics: CloakBenchMetrics
    public var attribution: CloakBenchAttribution
    private enum CodingKeys: String, CodingKey {
        case hardware, model, runtime, suite, metrics, attribution
        case recordedAt = "recorded_at"
        case machineSlug = "machine_slug"
    }

    public init(
        recordedAt: String = CloakBenchConstants.iso8601UTC(),
        machineSlug: String? = nil,
        hardware: CloakBenchHardware, model: CloakBenchModel, runtime: CloakBenchRuntime,
        suite: CloakBenchSuite, metrics: CloakBenchMetrics,
        attribution: CloakBenchAttribution = CloakBenchAttribution()
    ) {
        self.recordedAt = recordedAt
        self.machineSlug = machineSlug ?? "\(hardware.chip.lowercased().replacingOccurrences(of: " ", with: "-"))-\(hardware.ramGiB)gb"
        self.hardware = hardware
        self.model = model
        self.runtime = runtime
        self.suite = suite
        self.metrics = metrics
        self.attribution = attribution
    }
}

// MARK: - Fail-Closed Privacy Sanitizer (Backed by Rust `cloak-core::benchmarks`)

public enum CloakBenchSanitizer {
    public static func validate(payload: CloakBenchPayload) throws {
        let _: EmptyWire = try benchInvoke("benchmarks.validate_payload", params: PayloadParam(payload: payload))
    }

    public static func validateStrictJSONObject(_ canonicalJSON: String) throws {
        struct P: Encodable { let canonicalJson: String }
        let _: EmptyWire = try benchInvoke("benchmarks.validate_strict_json", params: P(canonicalJson: canonicalJSON))
    }
}

// MARK: - Ed25519 Receipt Signer & Verifier (Backed by Rust `cloak-core::benchmarks`)

public struct CloakBenchVerificationResult: Codable, Equatable, Sendable {
    public let payload: CloakBenchPayload
    public let payloadSHA256, evidenceTier: String
    public let signerKeyID: String?
    private enum CodingKeys: String, CodingKey {
        case payload
        case payloadSHA256 = "payload_sha256"
        case evidenceTier = "evidence_tier"
        case signerKeyID = "signer_key_id"
    }
}

public enum CloakBenchSigner {
    public static var defaultKeyURL: URL { Places.support.appending(path: "benchmarks/bench-signing.key") }

    public static func canonicalJSON(for payload: CloakBenchPayload) throws -> String {
        struct O: Decodable { let canonicalJson: String }
        return try (benchInvoke("benchmarks.canonical_json", params: PayloadParam(payload: payload)) as O).canonicalJson
    }

    public static func loadOrCreatePrivateKey(at keyURL: URL = defaultKeyURL) throws -> Curve25519.Signing.PrivateKey {
        struct P: Encodable { let keyPath: String }
        let _: EmptyWire = try benchInvoke("benchmarks.ensure_signing_key", params: P(keyPath: keyURL.path))
        let fd = Darwin.open(keyURL.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { throw CloakBenchError.signingKeyError("Failed to open signing key (errno \(errno)).") }
        defer { Darwin.close(fd) }
        var st = stat()
        guard Darwin.fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG, st.st_size == 32 else {
            throw CloakBenchError.signingKeyError("Benchmark signing key path must be a 32-byte regular file.")
        }
        _ = Darwin.fchmod(fd, 0o600)
        var buf = [UInt8](repeating: 0, count: 32)
        defer { buf.withUnsafeMutableBytes { if let b = $0.baseAddress { _ = Darwin.memset_s(b, $0.count, 0, $0.count) } } }
        let n = buf.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress!, $0.count) }
        guard n == 32 else { throw CloakBenchError.signingKeyError("Existing signing key has invalid length (\(n) bytes).") }
        var raw = Data(buf)
        defer { Places.zeroize(&raw) }
        do { return try Curve25519.Signing.PrivateKey(rawRepresentation: raw) }
        catch { throw CloakBenchError.signingKeyError("Failed to decode signing key: \(error.localizedDescription)") }
    }

    public static func sign(payload: CloakBenchPayload, keyURL: URL = defaultKeyURL) throws -> CloakBenchEnvelope {
        struct P: Encodable { let payload: CloakBenchPayload; let keyPath: String }
        return try benchInvoke("benchmarks.sign", params: P(payload: payload, keyPath: keyURL.path))
    }

    public static func verify(envelope: CloakBenchEnvelope) throws -> CloakBenchVerificationResult {
        try benchInvoke("benchmarks.verify", params: EnvelopeParam(envelope: envelope))
    }

    public static func prettyPrintedEnvelopeJSON(_ envelope: CloakBenchEnvelope) throws -> String {
        try (benchInvoke("benchmarks.pretty_envelope", params: EnvelopeParam(envelope: envelope)) as JSONOut).json
    }

    public static func prettyPrintedPayloadJSON(_ payload: CloakBenchPayload) throws -> String {
        try (benchInvoke("benchmarks.pretty_payload", params: PayloadParam(payload: payload)) as JSONOut).json
    }
}

// MARK: - Deterministic 12-Case Tool-Calling Suite (`tool-call-v1`)

public struct CloakBenchToolCall: Codable, Equatable, Hashable, Sendable {
    public let name, argumentsJSON: String
    private enum CodingKeys: String, CodingKey { case name; case argumentsJSON = "arguments_json" }
    public init(name: String, argumentsJSON: String) { self.name = name; self.argumentsJSON = argumentsJSON }
}

public struct CloakBenchToolCallResponse: Codable, Equatable, Sendable {
    public let toolCalls: [CloakBenchToolCall]
    public let assistantText: String
    private enum CodingKeys: String, CodingKey {
        case toolCalls = "tool_calls"
        case assistantText = "assistant_text"
    }
    public init(toolCalls: [CloakBenchToolCall] = [], assistantText: String = "") {
        self.toolCalls = toolCalls
        self.assistantText = assistantText
    }
}

public struct CloakBenchToolCallCase: Codable, Identifiable, Sendable {
    public let id, title, systemPrompt, userPrompt, toolName, toolDescription, parametersSchemaJSON: String
    public let expectRefusal: Bool
    private enum CodingKeys: String, CodingKey {
        case id, title
        case systemPrompt = "system_prompt", userPrompt = "user_prompt"
        case toolName = "tool_name", toolDescription = "tool_description"
        case parametersSchemaJSON = "parameters_schema_json", expectRefusal = "expect_refusal"
    }
}

public enum CloakBenchToolCallSuite {
    public static var cases: [CloakBenchToolCallCase] { CloakBenchConstants.contract.toolCallCases }

    public static func scoreToolCallResponse(
        case benchCase: CloakBenchToolCallCase,
        response: CloakBenchToolCallResponse
    ) -> Bool {
        struct P: Encodable { let caseId: String; let response: CloakBenchToolCallResponse }
        struct O: Decodable { let passed: Bool }
        return (try? CloakFFI.invoke("benchmarks.score_tool_call", params: P(caseId: benchCase.id, response: response)) as O)?.passed ?? false
    }
}

// MARK: - Submission Metadata & Local Receipt Store

public struct CloakBenchSubmissionReceipt: Codable, Equatable, Hashable, Sendable {
    public let id, permalink, evidenceTier: String
    public let cardPngURL, posterPngURL, receiptSHA256, submittedAt: String?
    private enum CodingKeys: String, CodingKey {
        case id, permalink
        case cardPngURL = "card_png_url", posterPngURL = "poster_png_url"
        case evidenceTier = "evidence_tier", receiptSHA256 = "receipt_sha256", submittedAt = "submitted_at"
    }
}

public struct StoredBenchmarkReceipt: Identifiable, Equatable, Sendable {
    public var id: String { envelope.payloadSHA256 }
    public let fileURL: URL
    public let envelope: CloakBenchEnvelope
    public let payload: CloakBenchPayload
    public let verification: CloakBenchVerificationResult
    public let submission: CloakBenchSubmissionReceipt?
}

public struct LocalBenchmarksStore: Sendable {
    public static let shared = LocalBenchmarksStore(baseDirectory: Places.support.appending(path: "benchmarks"))
    public let baseDirectory: URL
    public var signingKeyURL: URL { baseDirectory.appending(path: "bench-signing.key") }

    public init(baseDirectory: URL) { self.baseDirectory = baseDirectory }

    @discardableResult
    public func save(envelope: CloakBenchEnvelope) throws -> StoredBenchmarkReceipt {
        struct P: Encodable { let benchDir: String; let envelope: CloakBenchEnvelope }
        return try (benchInvoke("benchmarks.store_save", params: P(benchDir: baseDirectory.path, envelope: envelope)) as StoredReceiptWire).toStored()
    }

    public func list() -> [StoredBenchmarkReceipt] {
        struct P: Encodable { let benchDir: String }
        return ((try? CloakFFI.invoke("benchmarks.store_list", params: P(benchDir: baseDirectory.path)) as [StoredReceiptWire]) ?? []).map { $0.toStored() }
    }

    public func delete(payloadSHA256: String) throws {
        struct P: Encodable { let benchDir, payloadSha256: String }
        let _: EmptyWire = try benchInvoke("benchmarks.store_delete", params: P(benchDir: baseDirectory.path, payloadSha256: payloadSHA256))
    }

    @discardableResult
    public func replaceEnvelope(oldPayloadSHA256: String, with newEnvelope: CloakBenchEnvelope) throws -> StoredBenchmarkReceipt {
        struct P: Encodable { let benchDir, oldPayloadSha256: String; let newEnvelope: CloakBenchEnvelope }
        return try (benchInvoke(
            "benchmarks.store_replace",
            params: P(benchDir: baseDirectory.path, oldPayloadSha256: oldPayloadSHA256, newEnvelope: newEnvelope)
        ) as StoredReceiptWire).toStored()
    }

    public func recordSubmission(_ receipt: CloakBenchSubmissionReceipt, forPayloadSHA256 sha256: String) throws {
        struct P: Encodable { let benchDir, payloadSha256: String; let receipt: CloakBenchSubmissionReceipt }
        let _: EmptyWire = try benchInvoke(
            "benchmarks.store_record_submission",
            params: P(benchDir: baseDirectory.path, payloadSha256: sha256, receipt: receipt)
        )
    }

    public func exportJSON(envelope: CloakBenchEnvelope) throws -> Data {
        Data(try CloakBenchSigner.prettyPrintedEnvelopeJSON(envelope).utf8)
    }
}

// MARK: - Loopback-Only Offline Benchmark Runner (Backed by Rust `cloak-core::benchmarks`)

public struct BenchmarkTarget: Equatable, Hashable, Sendable {
    public let endpointURL: URL
    public let modelID, runtimeEngine: String
    public let displayName, runtimeVersion, quantization, weightsSHA256, adapterName, draftModel, apiKey: String?

    public init(
        endpointURL: URL, modelID: String, displayName: String? = nil,
        runtimeEngine: String = "Local server", runtimeVersion: String? = nil,
        quantization: String? = nil, weightsSHA256: String? = nil,
        adapterName: String? = nil, draftModel: String? = nil, apiKey: String? = nil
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

public struct BenchmarkProgress: Codable, Equatable, Sendable {
    public let stage: String
    public let completedUnits, totalUnits: Int
    public let liveTokPerSec: Double?
    public let liveTTFTMs, casesPassed: Int?
    private enum CodingKeys: String, CodingKey {
        case stage, completedUnits, totalUnits, liveTokPerSec, casesPassed
        case liveTTFTMs = "liveTtftMs"
    }

    public var fractionCompleted: Double {
        totalUnits > 0 ? min(1.0, max(0.0, Double(completedUnits) / Double(totalUnits))) : 0
    }

    public init(
        stage: String, completedUnits: Int, totalUnits: Int,
        liveTokPerSec: Double? = nil, liveTTFTMs: Int? = nil, casesPassed: Int? = nil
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
    private let cloakVersion, cloakChannel: String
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

    public static func isStrictLoopbackURL(_ url: URL) -> Bool {
        struct P: Encodable { let url: String }
        struct O: Decodable { let loopback: Bool }
        return (try? CloakFFI.invoke("benchmarks.is_loopback_url", params: P(url: url.absoluteString)) as O)?.loopback ?? false
    }

    private static func thermalStateString() -> String {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: "nominal"
        case .fair: "fair"
        case .serious: "serious"
        case .critical: "critical"
        @unknown default: "unknown"
        }
    }

    public func run(
        suite: CloakBenchSuiteKind,
        target: BenchmarkTarget,
        thinkingEnabled: Bool = false,
        attribution: CloakBenchAttribution = CloakBenchAttribution(),
        store: LocalBenchmarksStore? = nil,
        onProgress: (@Sendable (BenchmarkProgress) -> Void)? = nil
    ) async throws -> CloakBenchEnvelope {
        try Task.checkCancellation()

        let cfg = BenchRunConfigWire(
            suite: suite.rawValue,
            endpoint: target.endpointURL.absoluteString,
            modelId: target.modelID,
            runtimeEngine: target.runtimeEngine,
            cloakVersion: cloakVersion,
            cloakChannel: cloakChannel,
            thermalState: Self.thermalStateString(),
            keyPath: keyURL.path,
            displayName: target.displayName,
            quantization: target.quantization,
            weightsSha256: target.weightsSHA256,
            runtimeVersion: target.runtimeVersion,
            adapterName: target.adapterName,
            draftModel: target.draftModel,
            apiKey: target.apiKey,
            saveBenchDir: store?.baseDirectory.path,
            thinkingEnabled: thinkingEnabled,
            hardwareOverride: hardware,
            attribution: attribution
        )

        if let transport {
            return try await runWithCustomTransport(suite: suite, target: target, config: cfg, transport: transport)
        }

        let taskID = (try benchInvoke("benchmarks.run_start", params: cfg) as TaskIDWire).taskId
        do {
            return try await withTaskCancellationHandler {
                var lastProgress: BenchmarkProgress?
                while true {
                    try Task.checkCancellation()
                    let snap: BenchRunPollWire = try await benchInvokeDetached("benchmarks.run_poll", params: TaskIDWire(taskId: taskID))
                    if let prog = snap.progress, prog != lastProgress {
                        lastProgress = prog
                        onProgress?(prog)
                    }
                    switch snap.status {
                    case "running":
                        try await Task.sleep(for: .milliseconds(80))
                    case "completed":
                        guard let env = snap.envelope else { throw CloakBenchError.invalidResponse("Benchmark completed without envelope.") }
                        return env
                    case "cancelled":
                        throw CloakBenchError.cancelled
                    default:
                        throw CloakBenchError.fromCode(snap.errorCode ?? "endpoint_error", message: snap.errorMessage ?? "Benchmark failed.")
                    }
                }
            } onCancel: {
                let _: EmptyWire? = try? CloakFFI.invoke("benchmarks.run_cancel", params: TaskIDWire(taskId: taskID))
            }
        } catch is CancellationError {
            throw CloakBenchError.cancelled
        }
    }

    private func runWithCustomTransport(
        suite: CloakBenchSuiteKind,
        target: BenchmarkTarget,
        config: BenchRunConfigWire,
        transport: LineTransport
    ) async throws -> CloakBenchEnvelope {
        struct SuiteReqParams: Encodable { let suite, endpoint, modelId: String }
        struct SuiteReqOut: Decodable { let url: String; let bodies: [String] }
        struct RawTurnWire: Encodable { let lines: [String]; let rawBodyBase64: String?; let durationMs: UInt64 }
        struct FinalizeParams: Encodable { let config: BenchRunConfigWire; let turns: [RawTurnWire] }

        let plan: SuiteReqOut = try benchInvoke(
            "benchmarks.suite_requests",
            params: SuiteReqParams(suite: suite.rawValue, endpoint: target.endpointURL.absoluteString, modelId: target.modelID)
        )
        guard let completionsURL = URL(string: plan.url) else {
            throw CloakBenchError.nonLoopbackEndpoint(target.endpointURL.absoluteString)
        }

        var turns: [RawTurnWire] = []
        for bodyJSON in plan.bodies {
            try Task.checkCancellation()
            var request = URLRequest(url: completionsURL)
            request.httpMethod = "POST"
            request.timeoutInterval = 180
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.setValue("text/event-stream, application/json", forHTTPHeaderField: "Accept")
            if let key = target.apiKey?.trimmingCharacters(in: .whitespacesAndNewlines), !key.isEmpty {
                request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = Data(bodyJSON.utf8)

            let started = ContinuousClock.now
            let streamed = Mutex<[String]>([])
            let resp = try await transport(request) { line in streamed.withLock { $0.append(line) } }
            guard (200..<300).contains(resp.statusCode) else {
                throw CloakBenchError.endpointError(extractServerError(resp.rawBody, fallback: "HTTP \(resp.statusCode)"))
            }
            let d = started.duration(to: ContinuousClock.now)
            let ms = max(1, UInt64((Double(d.components.seconds) * 1000.0 + Double(d.components.attoseconds) / 1e15).rounded()))
            let captured = streamed.withLock { $0 }
            turns.append(RawTurnWire(lines: captured.isEmpty ? resp.lines : captured, rawBodyBase64: resp.rawBody?.base64EncodedString(), durationMs: ms))
        }
        return try benchInvoke("benchmarks.finalize_mock_run", params: FinalizeParams(config: config, turns: turns))
    }
}

// MARK: - Opt-In Submitter (`POST /api/v1/cloak/benchmarks`, Backed by Rust `cloak-core::benchmarks`)

public enum LocalBenchmarksSubmitter {
    public typealias HTTPTransport = @Sendable (URLRequest) async throws -> (Data, Int)

    public static func buildRequest(
        envelope: CloakBenchEnvelope,
        securityProfile: SecurityProfile,
        baseURL: URL = CloakBenchConstants.defaultAPIBaseURL,
        cloakVersion: String = CloakBenchConstants.currentCloakVersion()
    ) throws -> URLRequest {
        struct O: Decodable { let url, bodyUtf8, userAgent: String }
        let params = BenchSubmitWire(
            envelope: envelope, securityProfile: securityProfile, offlineSessionEnforced: false,
            baseUrl: baseURL.absoluteString, cloakVersion: cloakVersion
        )
        let out: O = try benchInvoke("benchmarks.prepare_submit", params: params)
        guard let endpoint = URL(string: out.url) else { throw CloakBenchError.httpsRequired(baseURL.absoluteString) }
        var request = URLRequest(url: endpoint)
        request.httpMethod = "POST"
        request.timeoutInterval = 30
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue(out.userAgent, forHTTPHeaderField: "User-Agent")
        request.httpBody = Data(out.bodyUtf8.utf8)
        return request
    }

    public static func submit(
        envelope: CloakBenchEnvelope,
        securityProfile: SecurityProfile,
        baseURL: URL = CloakBenchConstants.defaultAPIBaseURL,
        cloakVersion: String = CloakBenchConstants.currentCloakVersion(),
        transport: HTTPTransport? = nil
    ) async throws -> CloakBenchSubmissionReceipt {
        if let transport {
            let request = try buildRequest(envelope: envelope, securityProfile: securityProfile, baseURL: baseURL, cloakVersion: cloakVersion)
            let (data, statusCode) = try await transport(request)
            guard data.count <= 4 * 1024 * 1024 else {
                throw CloakBenchError.invalidResponse("Submission server response exceeded 4 MiB limit.")
            }
            guard (200..<300).contains(statusCode) else {
                let detail = extractServerError(data, fallback: "HTTP \(statusCode)")
                throw CloakBenchError.invalidResponse("Submission rejected (\(statusCode)): \(detail)")
            }
            do { return try JSONDecoder().decode(CloakBenchSubmissionReceipt.self, from: data) }
            catch { throw CloakBenchError.invalidResponse("Could not decode server submission response: \(error.localizedDescription)") }
        }
        return try await benchInvokeDetached(
            "benchmarks.submit",
            params: BenchSubmitWire(
                envelope: envelope, securityProfile: securityProfile, offlineSessionEnforced: false,
                baseUrl: baseURL.absoluteString, cloakVersion: cloakVersion
            )
        )
    }
}
