import CloakControl
import Foundation
import Network
import SwiftUI

typealias IMDConnection = WorkReadConnection

enum WorkReadConnection: Equatable, Sendable {
    case hidden
    case blocked(offline: Bool, disallowed: Bool, service: String)
    case needsTor
    case tor(String)
    case direct

    static func route(visible: Bool, offline: Bool, allowed: Bool, requireTor: Bool, socket: String?, service: String = "IMD") -> Self {
        if !visible { return .hidden }
        if offline || !allowed { return .blocked(offline: offline, disallowed: !allowed, service: service) }
        if !requireTor { return .direct }
        if let socket, !socket.isEmpty { return .tor(socket) }
        return .needsTor
    }

    var canRead: Bool {
        switch self { case .tor, .direct: true; case .hidden, .blocked, .needsTor: false }
    }

    @MainActor var statusPill: StatusPill {
        switch self {
        case .tor: StatusPill("Tor", .working)
        case .direct: StatusPill("Direct HTTPS", .working)
        default: StatusPill("Reads paused", .attention)
        }
    }

    var blockMessage: String? {
        guard case .blocked(let offline, let disallowed, let service) = self else { return nil }
        let parts = [
            disallowed ? "Public \(service) reads require All modes in Settings → General → Connections." : nil,
            offline ? "Strict Offline Session is on in Local → Models. Public \(service) reads are paused." : nil,
        ].compactMap { $0 }
        return parts.joined(separator: " ")
    }

    func session(_ configuration: URLSessionConfiguration) -> URLSession? {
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

struct WorkBlockedBanner: View {
    let offline: Bool
    let disallowed: Bool
    let message: String
    var compact: Bool = false

    var body: some View {
        let layout = compact ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 8))
        layout {
            Label(message, systemImage: "network.slash")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if !compact { Spacer(minLength: 8) }
            TMFlowLayout(spacing: 8) {
                if disallowed {
                    Button("Open Settings…") { AppDelegate.current?.showSettings(on: .general) }.controlSize(.small).fixedSize()
                }
                if offline {
                    Button("Open Local Models…") { AppDelegate.current?.openLocalModels() }.controlSize(.small).fixedSize()
                }
            }
        }
    }
}

/// IMD and POIDH choose their own routes and timeouts. Both disable redirects and URL loading system storage.
func publicWorkSession(_ configuration: URLSessionConfiguration) -> URLSession {
    configuration.httpCookieStorage = nil; configuration.urlCredentialStorage = nil; configuration.urlCache = nil
    return URLSession(configuration: configuration, delegate: CloakNoRedirectDelegate.shared, delegateQueue: nil)
}
