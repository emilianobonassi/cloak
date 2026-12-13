import CloakControl
import CloakFFI
import Foundation
import Synchronization

public enum EvidenceSource: String, Codable, Equatable, Hashable, Sendable {
    case unknown, nameInferred, providerDeclared, qualified
}

public enum InputModality: String, Codable, Equatable, Hashable, Sendable { case text, image, audio }
public enum RequirementMode: String, Codable, Equatable, Hashable, Sendable { case none, optional, required }

public struct ExecutionRequirements: Codable, Equatable, Sendable {
    public var operation: String
    public var requiredInputModalities: [InputModality]
    public var toolMode, structuredOutputMode: RequirementMode
    public var requestedContextBudget: UInt32?
    public var minimumEvidence: EvidenceSource?
    public var strictCapabilityMatching: Bool
    public init(
        operation: String = "/v1/chat/completions", requiredInputModalities: [InputModality] = [.text],
        toolMode: RequirementMode = .none, structuredOutputMode: RequirementMode = .none,
        requestedContextBudget: UInt32? = nil, minimumEvidence: EvidenceSource? = nil, strictCapabilityMatching: Bool = true
    ) {
        self.operation = operation; self.requiredInputModalities = requiredInputModalities
        self.toolMode = toolMode; self.structuredOutputMode = structuredOutputMode
        self.requestedContextBudget = requestedContextBudget; self.minimumEvidence = minimumEvidence
        self.strictCapabilityMatching = strictCapabilityMatching
    }
}

public struct TargetEvidence: Codable, Equatable, Hashable, Sendable {
    public let providerId, endpointId: String
    public let runtimeInstanceId: String?
    public let exactModelId: String
    public let revisionOrArtifactId: String?
    public let advertisedCapabilities, qualifiedCapabilities: [String]
    public let servingContextLimit: UInt32?
    public let observedAtUnix: UInt64
    public let expiresAtUnix: UInt64?
    public let source: EvidenceSource
    public let explicitManualLegacy: Bool
    public init(
        providerId: String, endpointId: String, runtimeInstanceId: String? = nil, exactModelId: String,
        revisionOrArtifactId: String? = nil, advertisedCapabilities: [String], qualifiedCapabilities: [String] = [],
        servingContextLimit: UInt32? = nil, observedAtUnix: UInt64 = UInt64(Date().timeIntervalSince1970),
        expiresAtUnix: UInt64? = nil, source: EvidenceSource, explicitManualLegacy: Bool = false
    ) {
        self.providerId = providerId; self.endpointId = endpointId; self.runtimeInstanceId = runtimeInstanceId
        self.exactModelId = exactModelId; self.revisionOrArtifactId = revisionOrArtifactId
        self.advertisedCapabilities = advertisedCapabilities; self.qualifiedCapabilities = qualifiedCapabilities
        self.servingContextLimit = servingContextLimit; self.observedAtUnix = observedAtUnix
        self.expiresAtUnix = expiresAtUnix; self.source = source; self.explicitManualLegacy = explicitManualLegacy
    }
}

public struct TargetRejection: Codable, Equatable, Sendable { public let endpointId, exactModelId, reason: String }

public struct TargetSelectionDecision: Codable, Equatable, Sendable {
    public let selected: TargetEvidence?
    public let eligible: [TargetEvidence]
    public let rejected: [TargetRejection]
    public let shadowDiffersFromLegacy: Bool
    public let legacyChoiceEndpointId, legacyChoiceModelId: String?
}

public struct DiscoveredLocalModel: Identifiable, Equatable, Hashable, Sendable, Codable {
    public enum ServerKind: String, CaseIterable, Codable, Sendable {
        case splash = "Splash", tensorFold = "TensorFold", mlxServe = "mlx-serve"
        case lmStudio = "LM Studio", ollama = "Ollama", darkbloomLocal = "Darkbloom Local"
        case compatible = "Local server", llamaServer = "llama-server", jan = "Jan"
        case basalt = "Basalt", basaltCUDA = "Basalt CUDA", basaltMac = "Basalt Mac"

        public var defaultPort: UInt16? {
            switch self {
            case .splash: 8000; case .tensorFold: 8080; case .mlxServe: 11234
            case .lmStudio: 1234; case .ollama: 11434; case .darkbloomLocal, .compatible: nil
            case .jan: 1337
            case .llamaServer, .basalt, .basaltCUDA, .basaltMac: 8080
            }
        }
        static func fromFFI(_ raw: String) -> ServerKind {
            allCases.first { $0.rawValue.caseInsensitiveCompare(raw) == .orderedSame } ?? .compatible
        }
    }

    public enum ExecutionLocality: String, Codable, Sendable {
        case verifiedOnDevice
        case externalLoopbackUnverified
    }

    public let server: ServerKind
    public let baseURL: URL
    public let modelID: String
    public let createdAt: Date?
    public let qualityScore, recencyScore: Int
    public let capabilities: [String]
    public let executionLocality: ExecutionLocality
    public let evidenceSource: EvidenceSource
    public let servingContextLimit: UInt32?
    public let observedAt: Date?
    public let expiresAt: Date?

    public var id: String { "\(server.rawValue)::\(baseURL.absoluteString)::\(modelID)" }
    public func targetEvidence(explicitManualLegacy: Bool = false) -> TargetEvidence {
        TargetEvidence(
            providerId: server.rawValue, endpointId: baseURL.absoluteString, exactModelId: modelID,
            advertisedCapabilities: capabilities, servingContextLimit: servingContextLimit,
            observedAtUnix: UInt64((observedAt ?? .now).timeIntervalSince1970),
            expiresAtUnix: expiresAt.map { UInt64($0.timeIntervalSince1970) },
            source: evidenceSource, explicitManualLegacy: explicitManualLegacy
        )
    }
    public var supportsEmbeddings: Bool { capabilities.contains("embeddings") }
    public var supportsDecisions: Bool { capabilities.contains("decision") }
    public var localityDisclosure: String {
        switch server {
        case .lmStudio:
            "External loopback API — execution location is not verified by Cloak (LM Link or remote MCP tools may forward requests off-device)."
        default:
            "External loopback API — execution location is not verified by Cloak (remote plugins or proxies configured in this server may leave this device)."
        }
    }
    public var displayName: String {
        (modelID.split(separator: "/").last.map(String.init) ?? modelID)
            .replacingOccurrences(of: ".gguf", with: "", options: .caseInsensitive)
            .replacingOccurrences(of: "_", with: " ")
    }

    public init(
        server: ServerKind,
        baseURL: URL,
        modelID: String,
        createdAt: Date? = nil,
        capabilities: [String]? = nil,
        executionLocality: ExecutionLocality = .externalLoopbackUnverified,
        evidenceSource: EvidenceSource? = nil,
        servingContextLimit: UInt32? = nil,
        observedAt: Date? = nil,
        expiresAt: Date? = nil
    ) {
        self.server = server; self.baseURL = baseURL; self.modelID = modelID; self.createdAt = createdAt
        let rank = LocalModelRanking.score(identifier: modelID, createdAt: createdAt)
        qualityScore = rank.quality; recencyScore = rank.recency
        let resolvedCaps = capabilities ?? LocalServerDiscovery.inferCapabilities(for: modelID)
        self.capabilities = resolvedCaps
        self.executionLocality = executionLocality
        self.evidenceSource = evidenceSource ?? (resolvedCaps.isEmpty ? .unknown : .nameInferred)
        self.servingContextLimit = servingContextLimit
        self.observedAt = observedAt
        self.expiresAt = expiresAt
    }
}

public enum LocalModelRanking {
    public struct Score: Equatable, Sendable {
        public let recency, quality: Int
        public var combined: Int { recency * 10 + quality }
    }

    private static let recencyTiers: [(Int, [String])] = [
        (99, ["inkling-2-small", "inkling 2 small", "inkling-small-2"]), (98, ["inkling-2", "inkling 2", "inkling-mini"]),
        (96, ["qwen3.8", "qwen 3.8", "qwen4"]), (95, ["qwen3.6", "qwen 3.6"]), (94, ["deepseek-v4", "deepseek v4"]),
        (92, ["bonsai-2", "bonsai 2"]), (90, ["gemma-4", "gemma 4"]), (86, ["qwen3.5", "qwen 3.5"]),
        (84, ["nemotron-3", "nemotron 3"]), (76, ["qwen3", "qwen 3", "llama-4"]), (64, ["deepseek-r1", "deepseek-v3", "llama-3.3"]),
    ]
    private static let qualityTiers: [(Int, [String])] = [
        (98, ["inkling-2-small", "inkling 2 small", "594b"]), (94, ["35b", "32b", "70b", "72b", "120b"]),
        (90, ["27b", "26b", "inkling-2", "inkling 2", "inkling-mini"]), (78, ["14b", "12b"]),
        (72, ["9b", "8b", "7b"]), (58, ["4b"]), (42, ["2b", "1.7b", "1.5b", "1b"]),
    ]

    public static func score(identifier: String, label: String = "", memoryBytes: UInt64 = 0, isMLX: Bool = false, createdAt: Date? = nil) -> Score {
        let text = "\(identifier) \(label)".lowercased()
        var recency = recencyTiers.first { $0.1.contains(where: text.contains) }?.0 ?? 40
        if let createdAt {
            let cal = Calendar(identifier: .gregorian), y = cal.component(.year, from: createdAt), m = cal.component(.month, from: createdAt)
            if y >= 2026 { recency = max(recency, min(99, 75 + m * 2)) } else if y == 2025 { recency = max(recency, 60 + m) }
        }
        var quality = qualityTiers.first { $0.1.contains(where: text.contains) }?.0 ?? 50
        if ["jangh2", "oq4", "oqe", "nvfp4", "full quality"].contains(where: text.contains) { quality = min(100, quality + 6) }
        else if ["oq2", "iq4", "q4_k_m", "mxfp8", "iq2_xxs-mix"].contains(where: text.contains) { quality = min(100, quality + 3) }
        if isMLX { quality = min(100, quality + 4) }
        if memoryBytes >= (14 << 30) { quality = min(100, quality + 2) }
        return Score(recency: recency, quality: quality)
    }

    public static func sorted(_ models: [DiscoveredLocalModel]) -> [DiscoveredLocalModel] {
        models.sorted {
            let lc = $0.recencyScore * 10 + $0.qualityScore, rc = $1.recencyScore * 10 + $1.qualityScore
            return lc != rc ? lc > rc : ($0.qualityScore != $1.qualityScore ? $0.qualityScore > $1.qualityScore : $0.displayName.localizedStandardCompare($1.displayName) == .orderedAscending)
        }
    }
}

public enum LocalServerDiscovery {
    public enum DiscoveryError: LocalizedError, Sendable {
        case nonLoopbackRejected, unreachable(String), invalidResponse(Int), clientError(Int, String)
        public var errorDescription: String? {
            switch self {
            case .nonLoopbackRejected: "Refused non-loopback local server address. External local servers must listen on 127.0.0.1 only."
            case .unreachable(let detail): "Local server unreachable: \(detail)"
            case .invalidResponse(let status): "Local server returned HTTP \(status)."
            case .clientError(let status, let detail): detail.isEmpty ? "Local server returned HTTP \(status)." : detail
            }
        }
    }

    public static func isLoopback(_ url: URL) -> Bool {
        struct Req: Encodable { let url: String }; struct Res: Decodable { let loopback: Bool }
        return (try? CloakFFI.invoke("local_server.is_loopback_url", params: Req(url: url.absoluteString)) as Res)?.loopback ?? false
    }

    static func inferCapabilities(for modelID: String) -> [String] {
        let low = modelID.lowercased(); var caps: [String] = []
        if low.contains("embed") || low.contains("bge-") || low.contains("nomic-embed") { caps.append("embeddings") }
        if low.contains("decision") || low.contains("systemone") || low.contains("jev") { caps.append("decision") }
        if !low.contains("embed") && !low.contains("rerank") { caps.append("chat") }
        return caps
    }

    public static func discover(
        darkbloomLocalFile: URL? = FileManager.default.homeDirectoryForCurrentUser.appending(path: ".darkbloom/local.json"),
        timeout: TimeInterval = 1.2,
        includeAuxiliary: Bool = false
    ) async -> [DiscoveredLocalModel] {
        struct Req: Encodable { let timeoutMs: UInt64 }
        struct FFIServer: Decodable {
            let kind, baseUrl: String; let models: [String]; let modelCapabilities: [String: [String]]?
            let targetEvidence: [TargetEvidence]?
        }
        let ms = UInt64(max(100, min(5000, Int(timeout * 1000))))
        let ffiServers: [FFIServer] = await Task.detached(priority: .utility) {
            (try? CloakFFI.invoke("local_server.discover", params: Req(timeoutMs: ms))) ?? []
        }.value
        var collected: [DiscoveredLocalModel] = []
        for s in ffiServers {
            guard let url = URL(string: s.baseUrl), isLoopback(url) else { continue }
            let kind = DiscoveredLocalModel.ServerKind.fromFFI(s.kind)
            let byModel = Dictionary((s.targetEvidence ?? []).map { ($0.exactModelId, $0) }, uniquingKeysWith: { first, _ in first })
            var seen = Set<String>()
            for id in s.models where seen.insert(id).inserted {
                let ev = byModel[id]
                let caps = ev?.advertisedCapabilities ?? s.modelCapabilities?[id] ?? inferCapabilities(for: id)
                if !includeAuxiliary && !caps.contains("chat") { continue }
                collected.append(DiscoveredLocalModel(
                    server: kind, baseURL: url, modelID: id, capabilities: caps,
                    evidenceSource: ev?.source, servingContextLimit: ev?.servingContextLimit,
                    observedAt: ev.map { Date(timeIntervalSince1970: TimeInterval($0.observedAtUnix)) },
                    expiresAt: ev?.expiresAtUnix.map { Date(timeIntervalSince1970: TimeInterval($0)) }
                ))
            }
        }
        var extra: [(DiscoveredLocalModel.ServerKind, URL)] = [(.mlxServe, URL(string: "http://127.0.0.1:11234")!)]
        if let db = readDarkbloomLocalBaseURL(from: darkbloomLocalFile), isLoopback(db) { extra.append((.darkbloomLocal, db)) }
        let session = loopbackSession(timeout: timeout); defer { session.invalidateAndCancel() }
        for (kind, baseURL) in extra {
            var req = URLRequest(url: baseURL.appending(path: "v1/models")); req.httpMethod = "GET"
            if let (data, resp) = try? await session.data(for: req), (resp as? HTTPURLResponse)?.statusCode == 200 {
                collected.append(contentsOf: parseModels(data: data, kind: kind, baseURL: baseURL, includeAuxiliary: includeAuxiliary))
            }
        }
        return LocalModelRanking.sorted(collected)
    }

    public static func complete(
        baseURL: URL, modelID: String, body: Data, bearerToken: String? = nil, timeout: TimeInterval = 180,
        textOnly: Bool = true, onPartial: (@Sendable (String) -> Void)? = nil
    ) async throws -> Data {
        guard var root = try JSONSerialization.jsonObject(with: body) as? [String: Any],
              !modelID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { throw CocoaError(.coderInvalidValue) }
        let streaming = textOnly && onPartial != nil
        root["model"] = modelID
        root["stream"] = streaming
        let outbound = try JSONSerialization.data(withJSONObject: root, options: [.withoutEscapingSlashes])
        let reply = try await postLoopback(
            baseURL: baseURL, path: "v1/chat/completions", body: outbound,
            bearerToken: bearerToken, timeout: timeout,
            streamModel: streaming ? modelID : nil, onPartial: streaming ? onPartial : nil
        )
        try Task.checkCancellation()
        struct Check: Encodable { let completionBase64, model: String; let textOnly: Bool }
        try CloakFFI.invokeVoid("local_server.validate_completion", params: Check(
            completionBase64: reply.base64EncodedString(), model: modelID, textOnly: textOnly))
        return reply
    }

    public static func embeddings(baseURL: URL, modelID: String? = nil, body: Data, bearerToken: String? = nil, timeout: TimeInterval = 60) async throws -> Data {
        var outbound = body
        if let modelID, !modelID.isEmpty, var root = try? JSONSerialization.jsonObject(with: body) as? [String: Any] {
            if (root["model"] as? String)?.isEmpty ?? true { root["model"] = modelID }
            if let encoded = try? JSONSerialization.data(withJSONObject: root, options: [.withoutEscapingSlashes]) { outbound = encoded }
        }
        return try await postLoopback(baseURL: baseURL, path: "v1/embeddings", body: outbound, bearerToken: bearerToken, timeout: timeout)
    }

    private static func postLoopback(
        baseURL: URL, path: String, body: Data, bearerToken: String?, timeout: TimeInterval,
        streamModel: String? = nil, onPartial: (@Sendable (String) -> Void)? = nil
    ) async throws -> Data {
        guard isLoopback(baseURL) else { throw DiscoveryError.nonLoopbackRejected }
        var request = URLRequest(url: baseURL.appending(path: path))
        request.httpMethod = "POST"; request.timeoutInterval = timeout; request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let bearerToken, !bearerToken.isEmpty { request.setValue("Bearer \(bearerToken)", forHTTPHeaderField: "Authorization") }
        let session = loopbackSession(timeout: timeout); defer { session.invalidateAndCancel() }
        let (data, response): (Data, URLResponse)
        if let streamModel {
            // Some engines answer a streaming request with a single JSON object.
            // Stream or buffer chunks from that same response once; retrying can duplicate work.
            let outcome = try await streamOrBufferLoopback(session: session, request: request, model: streamModel, onPartial: onPartial)
            try Task.checkCancellation()
            switch outcome {
            case .sseComplete(let json): return json
            case .buffered(let raw, let http): (data, response) = (raw, http)
            }
        } else {
            do { (data, response) = try await session.data(for: request) } catch is CancellationError {
                throw CancellationError()
            } catch let urlErr as URLError where urlErr.code == .cancelled {
                throw CancellationError()
            } catch {
                throw DiscoveryError.unreachable(error.localizedDescription)
            }
        }
        guard let http = response as? HTTPURLResponse else { throw DiscoveryError.invalidResponse(0) }
        if (400...499).contains(http.statusCode) {
            let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            let detail = ((root?["error"] as? [String: Any])?["message"] as? String) ?? (root?["error"] as? String) ?? (root?["message"] as? String)
                ?? String(String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines).prefix(400))
            throw DiscoveryError.clientError(http.statusCode, detail.isEmpty ? "Local server returned HTTP \(http.statusCode)." : detail)
        }
        guard (200...299).contains(http.statusCode) else { throw DiscoveryError.invalidResponse(http.statusCode) }
        return data
    }

    private static func streamOrBufferLoopback(
        session: URLSession, request: URLRequest, model: String, onPartial: (@Sendable (String) -> Void)?
    ) async throws -> LoopbackStreamDelegate.Outcome {
        let taskBox = Mutex<URLSessionDataTask?>(nil)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let delegate = LoopbackStreamDelegate(model: model, onPartial: onPartial, continuation: continuation)
                let task = session.dataTask(with: request)
                task.delegate = delegate
                taskBox.withLock { $0 = task }
                if Task.isCancelled {
                    task.cancel()
                    delegate.finish(.failure(CancellationError()))
                    return
                }
                task.resume()
            }
        } onCancel: {
            taskBox.withLock { $0 }?.cancel()
        }
    }

    /// Evaluates candidate targets against exact `ExecutionRequirements` via Rust `local_server.evaluate_targets`.
    public static func evaluateTargets(
        candidates: [TargetEvidence], requirements: ExecutionRequirements, nowUnix: UInt64? = nil
    ) -> TargetSelectionDecision? {
        struct Req: Encodable { let candidates: [TargetEvidence]; let requirements: ExecutionRequirements; let nowUnix: UInt64? }
        return try? CloakFFI.invoke("local_server.evaluate_targets", params: Req(candidates: candidates, requirements: requirements, nowUnix: nowUnix))
    }

    public static func parseModels(data: Data, kind: DiscoveredLocalModel.ServerKind, baseURL: URL, includeAuxiliary: Bool = false) -> [DiscoveredLocalModel] {
        guard isLoopback(baseURL), let items = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["data"] as? [[String: Any]] else { return [] }
        let now = Date()
        return LocalModelRanking.sorted(items.compactMap { item in
            guard let id = item["id"] as? String, !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
            let declaredCaps = (item["capabilities"] as? [String])?.map { $0.lowercased() }
            let ctx = ["serving_context_limit", "context_length", "max_model_len", "max_context_length", "n_ctx"]
                .compactMap { (item[$0] as? Int).flatMap { $0 > 0 ? UInt32($0) : nil } }.first
            let hasDeclared = (declaredCaps != nil) || (ctx != nil)
            let caps = declaredCaps.map { $0.isEmpty ? ["chat"] : $0 } ?? inferCapabilities(for: id)
            if !includeAuxiliary && !caps.contains("chat") { return nil }
            let ts = (item["created"] as? Double) ?? (item["created"] as? Int).map(Double.init)
            return DiscoveredLocalModel(
                server: kind, baseURL: baseURL, modelID: id,
                createdAt: ts.flatMap { $0 > 1_500_000_000 ? Date(timeIntervalSince1970: $0) : nil },
                capabilities: caps, evidenceSource: hasDeclared ? .providerDeclared : (caps.isEmpty ? .unknown : .nameInferred),
                servingContextLimit: ctx, observedAt: now, expiresAt: now.addingTimeInterval(300)
            )
        })
    }

    public static func readDarkbloomLocalBaseURL(from file: URL? = FileManager.default.homeDirectoryForCurrentUser.appending(path: ".darkbloom/local.json")) -> URL? {
        guard let file, let data = try? Data(contentsOf: file), let host = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["host"] as? String else { return nil }
        guard var url = URL(string: (host.hasPrefix("http://") || host.hasPrefix("https://")) ? host : "http://\(host)") else { return nil }
        if url.path == "/v1" { url.deleteLastPathComponent() }
        return url
    }

    private static func loopbackSession(timeout: TimeInterval) -> URLSession {
        URLSession.cloakEphemeralNoRedirect(requestTimeout: timeout, resourceTimeout: timeout, bypassProxies: true)
    }
}

private final class LoopbackStreamDelegate: NSObject, URLSessionDataDelegate, Sendable {
    enum Outcome: Sendable {
        case sseComplete(Data)
        case buffered(Data, HTTPURLResponse)
    }
    private struct Delta: Decodable { let text, thinking, finish: String? }
    private enum Mode {
        case undecided
        case buffered(HTTPURLResponse, Data)
        case sse(parser: CloakFFIHandle, event: Data, text: String, thinking: String, emptyLine: Bool)
    }
    private struct State {
        var mode: Mode = .undecided
        var continuation: CheckedContinuation<Outcome, any Error>?
    }

    private static let maxBufferedBytes = 16 * 1024 * 1024
    private static let maxSSEEventBytes = 4 * 1024 * 1024

    private let model: String
    private let onPartial: (@Sendable (String) -> Void)?
    private let state: Mutex<State>

    init(model: String, onPartial: (@Sendable (String) -> Void)?, continuation: CheckedContinuation<Outcome, any Error>) {
        self.model = model
        self.onPartial = onPartial
        self.state = Mutex(State(continuation: continuation))
    }

    func finish(_ result: Result<Outcome, any Error>) {
        let cont = state.withLock { s -> CheckedContinuation<Outcome, any Error>? in
            defer { s.continuation = nil; s.mode = .undecided }
            return s.continuation
        }
        cont?.resume(with: result)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void) {
        guard let http = response as? HTTPURLResponse else {
            finish(.failure(LocalServerDiscovery.DiscoveryError.invalidResponse(0)))
            completionHandler(.cancel)
            return
        }
        if (200...299).contains(http.statusCode), http.mimeType?.lowercased() == "text/event-stream" {
            do {
                let parser = try CloakFFIHandle(kind: "local_text_stream", config: ["model": model])
                let active = state.withLock { s -> Bool in
                    guard s.continuation != nil else { return false }
                    s.mode = .sse(parser: parser, event: Data(), text: "", thinking: "", emptyLine: true)
                    return true
                }
                completionHandler(active ? .allow : .cancel)
            } catch {
                finish(.failure(error))
                completionHandler(.cancel)
            }
            return
        }
        if response.expectedContentLength > Int64(Self.maxBufferedBytes) {
            finish(.failure(URLError(.dataLengthExceedsMaximum)))
            completionHandler(.cancel)
            return
        }
        let active = state.withLock { s -> Bool in
            guard s.continuation != nil else { return false }
            s.mode = .buffered(http, Data())
            return true
        }
        completionHandler(active ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive chunk: Data) {
        let action: (partial: String?, outcome: Result<Outcome, any Error>?) = state.withLock { s in
            guard s.continuation != nil else { return (nil, nil) }
            let current = s.mode
            s.mode = .undecided
            switch current {
            case .undecided:
                return (nil, nil)
            case .buffered(let http, var data):
                if data.count + chunk.count > Self.maxBufferedBytes {
                    return (nil, .failure(URLError(.dataLengthExceedsMaximum)))
                }
                data.append(chunk)
                s.mode = .buffered(http, data)
                return (nil, nil)
            case .sse(let parser, var event, var text, var thinking, var emptyLine):
                var latestPartial: String?
                for byte in chunk {
                    event.append(byte)
                    if event.count > Self.maxSSEEventBytes {
                        return (latestPartial, .failure(URLError(.dataLengthExceedsMaximum)))
                    }
                    if byte == 13 { continue }
                    if byte != 10 { emptyLine = false; continue }
                    if !emptyLine { emptyLine = true; continue }
                    do {
                        let delta: Delta = try parser.call("push", params: ["chunkBase64": event.base64EncodedString()])
                        event.removeAll(keepingCapacity: true)
                        if let reason = delta.thinking { thinking += reason }
                        if let piece = delta.text { text += piece; latestPartial = text }
                        if let finish = delta.finish {
                            let payload = try Self.makeCompletion(text: text, thinking: thinking, finish: finish)
                            return (latestPartial, .success(.sseComplete(payload)))
                        }
                    } catch {
                        return (latestPartial, .failure(error))
                    }
                }
                s.mode = .sse(parser: parser, event: event, text: text, thinking: thinking, emptyLine: emptyLine)
                return (latestPartial, nil)
            }
        }
        if let partial = action.partial { onPartial?(partial) }
        if let outcome = action.outcome {
            finish(outcome)
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        if let error {
            finish(.failure((error as? URLError)?.code == .cancelled ? CancellationError() : error))
            return
        }
        let result: (partial: String?, outcome: Result<Outcome, any Error>) = state.withLock { s in
            let current = s.mode
            s.mode = .undecided
            switch current {
            case .buffered(let http, let data):
                return (nil, .success(.buffered(data, http)))
            case .sse(let parser, var event, var text, var thinking, _):
                if !event.isEmpty {
                    let suffix: [UInt8] = event.last == 10 ? [10] : [10, 10]
                    if event.count + suffix.count > Self.maxSSEEventBytes {
                        return (nil, .failure(URLError(.dataLengthExceedsMaximum)))
                    }
                    event.append(contentsOf: suffix)
                    do {
                        let delta: Delta = try parser.call("push", params: ["chunkBase64": event.base64EncodedString()])
                        var partial: String?
                        if let reason = delta.thinking { thinking += reason }
                        if let piece = delta.text { text += piece; partial = text }
                        if let finish = delta.finish {
                            let payload = try Self.makeCompletion(text: text, thinking: thinking, finish: finish)
                            return (partial, .success(.sseComplete(payload)))
                        }
                        return (partial, .failure(URLError(.networkConnectionLost)))
                    } catch {
                        return (nil, .failure(error))
                    }
                }
                return (nil, .failure(URLError(.networkConnectionLost)))
            case .undecided:
                return (nil, .failure(URLError(.networkConnectionLost)))
            }
        }
        if let partial = result.partial { onPartial?(partial) }
        finish(result.outcome)
    }

    private static func makeCompletion(text: String, thinking: String, finish: String) throws -> Data {
        var message = ["role": "assistant", "content": text]
        if !thinking.isEmpty { message["reasoning_content"] = thinking }
        let choice: [String: Any] = ["index": 0, "message": message, "finish_reason": finish]
        return try JSONSerialization.data(withJSONObject: ["choices": [choice]])
    }
}
