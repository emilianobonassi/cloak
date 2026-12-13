import Foundation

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
}
