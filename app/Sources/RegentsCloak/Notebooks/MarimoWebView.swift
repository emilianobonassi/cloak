import AppKit
import SwiftUI
import WebKit

/// Tightly controlled loopback-only WKWebView hosting upstream marimo's web editor.
/// Enforces:
/// 1. Strict `127.0.0.1:<port>` origin pinning with ephemeral auth token.
/// 2. Zero native `WKScriptMessageHandler` bridges so untrusted notebook outputs never acquire host Cloak privileges.
/// 3. SM-14: Tracks full `lastLoadedURL` so ephemeral token rotation on the same port reloads cleanly.
struct MarimoWebView: NSViewRepresentable {
    let url: URL
    let allowedPort: UInt16
    let onExternalURL: @MainActor (URL) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(allowedPort: allowedPort, onExternalURL: onExternalURL)
    }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        // Intentionally register ZERO native script message handlers so output HTML cannot reach Cloak host APIs.
        let webView = WKWebView(frame: .zero, configuration: config)
        webView.navigationDelegate = context.coordinator
        webView.allowsBackForwardNavigationGestures = false
        context.coordinator.lastLoadedURL = url
        webView.load(URLRequest(url: url))
        return webView
    }

    func updateNSView(_ webView: WKWebView, context: Context) {
        context.coordinator.allowedPort = allowedPort
        context.coordinator.onExternalURL = onExternalURL
        if context.coordinator.lastLoadedURL != url {
            context.coordinator.lastLoadedURL = url
            webView.load(URLRequest(url: url))
        }
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        var allowedPort: UInt16
        var onExternalURL: @MainActor (URL) -> Void
        var lastLoadedURL: URL?
        init(allowedPort: UInt16, onExternalURL: @escaping @MainActor (URL) -> Void) {
            self.allowedPort = allowedPort
            self.onExternalURL = onExternalURL
        }

        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void
        ) {
            guard let target = navigationAction.request.url else {
                decisionHandler(.cancel)
                return
            }
            let isPinnedLoopback = target.scheme == "http"
                && target.host == "127.0.0.1"
                && target.port == Int(allowedPort)
            if isPinnedLoopback {
                decisionHandler(.allow)
                return
            }
            if navigationAction.navigationType == .linkActivated, target.scheme == "https" {
                onExternalURL(target)
            }
            decisionHandler(.cancel)
        }
    }
}
