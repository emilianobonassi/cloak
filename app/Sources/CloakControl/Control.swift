import Foundation
import Synchronization

/// Control channel messages: one JSON line per request/response; commands only, never task text (INS03).
public enum Command: String, Codable, Sendable, CaseIterable {
    case status, start, pause, resume, stop, verify, doctor
}

public struct Request: Codable, Sendable, Equatable {
    public var version = StatusDocument.currentVersion
    public var command: Command
    public init(_ command: Command) { self.command = command }
}

public struct Response: Codable, Sendable, Equatable {
    public var version = StatusDocument.currentVersion
    public var refusal: Refusal?
    public var status: StatusDocument
    public var findings: [Finding]?
    public init(refusal: Refusal?, status: StatusDocument, findings: [Finding]? = nil) {
        self.refusal = refusal; self.status = status; self.findings = findings
    }
}

public enum Refusal: String, Codable, Sendable, CaseIterable {
    case busy
    case notPaused = "not_paused"
    case localOnly = "local_only"

    public var title: String {
        switch self {
        case .busy: "Cloak is busy. Try again in a moment."
        case .notPaused: "Cloak isn't paused."
        case .localOnly: "Cloak is set to Local only. Choose another profile in Settings → General → Connections to start."
        }
    }
}

public struct Finding: Codable, Sendable, Equatable {
    public var name: String
    public var passed: Bool
    public var detail: String
    public init(name: String, passed: Bool, detail: String) {
        self.name = name; self.passed = passed; self.detail = detail
    }
}

public enum ControlCoding {
    public static func encoder() -> JSONEncoder {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        e.dateEncodingStrategy = .iso8601
        e.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return e
    }
    public static func decoder() -> JSONDecoder {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        d.dateDecodingStrategy = .iso8601
        return d
    }
}

public extension Sequence where Element == UInt8 {
    /// Lowercase hexadecimal representation without per-byte `String(format:)` overhead.
    var cloakHexString: String {
        let digits: [UInt8] = Array("0123456789abcdef".utf8)
        var out: [UInt8] = []
        out.reserveCapacity(underestimatedCount * 2)
        for byte in self {
            out.append(digits[Int(byte >> 4)])
            out.append(digits[Int(byte & 0x0f)])
        }
        return String(decoding: out, as: UTF8.self)
    }
}

/// Strict `URLSessionTaskDelegate` that refuses all HTTP redirects (returns `nil`).
public final class CloakNoRedirectDelegate: NSObject, URLSessionTaskDelegate, Sendable {
    public static let shared = CloakNoRedirectDelegate()
    public func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) { completionHandler(nil) }
}

/// Strict `URLSessionTaskDelegate` that allows HTTP redirects only when the target URL uses HTTPS.
public final class CloakHTTPSOnlyRedirectDelegate: NSObject, URLSessionTaskDelegate, Sendable {
    public static let shared = CloakHTTPSOnlyRedirectDelegate()
    public static func shouldFollowRedirect(_ request: URLRequest) -> Bool {
        request.url?.scheme?.lowercased() == "https"
    }
    public func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        completionHandler(Self.shouldFollowRedirect(request) ? request : nil)
    }
}

public extension URLSession {
    /// Ephemeral, cookie-less, cache-less `URLSession` that strictly blocks HTTP redirects.
    static func cloakEphemeralNoRedirect(
        requestTimeout: TimeInterval = 30,
        resourceTimeout: TimeInterval = 60,
        bypassProxies: Bool = false,
        configure: ((URLSessionConfiguration) -> Void)? = nil
    ) -> URLSession {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.httpCookieStorage = nil
        cfg.httpShouldSetCookies = false
        cfg.urlCache = nil
        cfg.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        cfg.timeoutIntervalForRequest = requestTimeout
        cfg.timeoutIntervalForResource = resourceTimeout
        if bypassProxies { cfg.connectionProxyDictionary = [:] }
        configure?(cfg)
        return URLSession(configuration: cfg, delegate: CloakNoRedirectDelegate.shared, delegateQueue: nil)
    }

    /// Executes a `URLSessionDataTask` backed by a custom delegate with structured cancellation safety.
    func cloakRunDataTask<Output: Sendable, Delegate: URLSessionDataDelegate & Sendable>(
        for request: URLRequest,
        makeDelegate: @escaping @Sendable (CheckedContinuation<Output, any Error>) -> Delegate,
        onCancelled: @escaping @Sendable (Delegate) -> Void
    ) async throws -> Output {
        let taskBox = Mutex<URLSessionDataTask?>(nil)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let delegate = makeDelegate(continuation)
                let task = dataTask(with: request)
                task.delegate = delegate
                taskBox.withLock { $0 = task }
                if Task.isCancelled {
                    task.cancel()
                    onCancelled(delegate)
                    return
                }
                task.resume()
            }
        } onCancel: {
            taskBox.withLock { $0 }?.cancel()
        }
    }

    /// Reads a bounded HTTP response without following redirects, validating headers before streaming bytes.
    func cloakBoundedData(
        for request: URLRequest,
        maxBytes: Int,
        validateResponse: (@Sendable (HTTPURLResponse) throws -> Void)? = nil
    ) async throws -> (Data, HTTPURLResponse) {
        try await cloakRunDataTask(
            for: request,
            makeDelegate: { cont in
                CloakBoundedDataDelegate(
                    maxBytes: maxBytes,
                    validateResponse: validateResponse,
                    continuation: cont
                )
            },
            onCancelled: { $0.finish(.failure(CancellationError())) }
        )
    }
}

private final class CloakBoundedDataDelegate: NSObject, URLSessionDataDelegate, Sendable {
    private struct State {
        var http: HTTPURLResponse?
        var data = Data()
        var continuation: CheckedContinuation<(Data, HTTPURLResponse), any Error>?
    }

    private let maxBytes: Int
    private let validateResponse: (@Sendable (HTTPURLResponse) throws -> Void)?
    private let state: Mutex<State>

    init(
        maxBytes: Int,
        validateResponse: (@Sendable (HTTPURLResponse) throws -> Void)?,
        continuation: CheckedContinuation<(Data, HTTPURLResponse), any Error>
    ) {
        self.maxBytes = maxBytes
        self.validateResponse = validateResponse
        self.state = Mutex(State(continuation: continuation))
    }

    func finish(_ result: Result<(Data, HTTPURLResponse), any Error>) {
        let cont = state.withLock { s -> CheckedContinuation<(Data, HTTPURLResponse), any Error>? in
            defer { s.continuation = nil; s.data = Data(); s.http = nil }
            return s.continuation
        }
        cont?.resume(with: result)
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) { completionHandler(nil) }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
    ) {
        guard let http = response as? HTTPURLResponse else {
            finish(.failure(URLError(.badServerResponse)))
            completionHandler(.cancel)
            return
        }
        if let validateResponse {
            do { try validateResponse(http) } catch {
                finish(.failure(error))
                completionHandler(.cancel)
                return
            }
        }
        if response.expectedContentLength > Int64(maxBytes) {
            finish(.failure(URLError(.dataLengthExceedsMaximum)))
            completionHandler(.cancel)
            return
        }
        let active = state.withLock { s -> Bool in
            guard s.continuation != nil else { return false }
            s.http = http
            return true
        }
        completionHandler(active ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive chunk: Data) {
        let exceeded = state.withLock { s -> Bool in
            guard s.continuation != nil else { return false }
            if s.data.count + chunk.count > maxBytes { return true }
            s.data.append(chunk)
            return false
        }
        if exceeded {
            dataTask.cancel()
            finish(.failure(URLError(.dataLengthExceedsMaximum)))
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        if let error {
            finish(.failure((error as? URLError)?.code == .cancelled ? CancellationError() : error))
            return
        }
        let done = state.withLock { s -> (Data, HTTPURLResponse?, CheckedContinuation<(Data, HTTPURLResponse), any Error>?) in
            defer { s.continuation = nil; s.data = Data(); s.http = nil }
            return (s.data, s.http, s.continuation)
        }
        if let http = done.1 {
            done.2?.resume(returning: (done.0, http))
        } else {
            done.2?.resume(throwing: URLError(.badServerResponse))
        }
    }
}

/// Shared strict 3-part ASCII numeric semver parser (e.g. `"0.10.16"` -> `[0, 10, 16]`).
public enum CloakSemver {
    public static func release(_ text: String) -> [Int]? {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        let nums = parts.compactMap { $0.allSatisfy { $0.isASCII && $0.isNumber } ? Int($0) : nil }
        return parts.count == 3 && nums.count == 3 ? nums : nil
    }
}

/// Shared ISO-8601 formatting and tolerant internet-date parsing.
public enum CloakISO8601 {
    public static func string(from date: Date = .now, fractionalSeconds: Bool = false) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = fractionalSeconds ? [.withInternetDateTime, .withFractionalSeconds] : [.withInternetDateTime]
        return f.string(from: date)
    }

    public static func parse(_ raw: String) -> Date? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        for opts: ISO8601DateFormatter.Options in [[.withInternetDateTime, .withFractionalSeconds], [.withInternetDateTime]] {
            let f = ISO8601DateFormatter()
            f.formatOptions = opts
            if let date = f.date(from: trimmed) { return date }
        }
        return nil
    }
}
