import CloakControl
import Foundation
import Network

public enum WorkReadConnection: Equatable, Sendable {
    case hidden
    case blocked(offline: Bool, disallowed: Bool, service: String)
    case needsTor
    case tor(String)
    case direct

    public static func route(
        visible: Bool,
        offline: Bool,
        allowed: Bool,
        requireTor: Bool,
        socket: String?,
        service: String = "IMD"
    ) -> Self {
        if !visible { return .hidden }
        if offline || !allowed { return .blocked(offline: offline, disallowed: !allowed, service: service) }
        if !requireTor { return .direct }
        if let socket, !socket.isEmpty { return .tor(socket) }
        return .needsTor
    }

    public var canRead: Bool {
        switch self { case .tor, .direct: true; case .hidden, .blocked, .needsTor: false }
    }

    public var blockMessage: String? {
        guard case .blocked(let offline, let disallowed, let service) = self else { return nil }
        let parts = [
            disallowed ? "Public \(service) reads require All modes in Settings → General → Connections." : nil,
            offline ? "Strict Offline Session is on in Local → Models. Public \(service) reads are paused." : nil,
        ].compactMap { $0 }
        return parts.joined(separator: " ")
    }

    public func session(_ configuration: URLSessionConfiguration) -> URLSession? {
        guard canRead else { return nil }
        let cfg = (configuration.copy() as? URLSessionConfiguration) ?? configuration
        if case .tor(let socket) = self {
            var proxy = ProxyConfiguration(socksv5Proxy: .unix(path: socket))
            proxy.allowFailover = false
            proxy.applyCredential(username: UUID().uuidString, password: "cloak")
            cfg.proxyConfigurations = [proxy]
        } else { cfg.proxyConfigurations = [] }
        cfg.httpShouldSetCookies = false
        cfg.timeoutIntervalForRequest = 15
        cfg.timeoutIntervalForResource = 25
        return publicWorkSession(cfg)
    }
}

/// IMD and POIDH choose their own routes and timeouts. Both disable redirects and URL loading system storage.
public func publicWorkSession(_ configuration: URLSessionConfiguration) -> URLSession {
    configuration.httpCookieStorage = nil
    configuration.urlCredentialStorage = nil
    configuration.urlCache = nil
    return URLSession(configuration: configuration, delegate: CloakNoRedirectDelegate.shared, delegateQueue: nil)
}
