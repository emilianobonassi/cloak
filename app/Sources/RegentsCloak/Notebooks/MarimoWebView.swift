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
    var onLoadFailure: (@MainActor (String) -> Void)? = nil

    func makeCoordinator() -> Coordinator {
        Coordinator(allowedPort: allowedPort, onExternalURL: onExternalURL, onLoadFailure: onLoadFailure)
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
        context.coordinator.onLoadFailure = onLoadFailure
        if context.coordinator.lastLoadedURL != url {
            context.coordinator.lastLoadedURL = url
            context.coordinator.didRecoverTermination = false
            webView.load(URLRequest(url: url))
        }
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        var allowedPort: UInt16
        var onExternalURL: @MainActor (URL) -> Void
        var onLoadFailure: (@MainActor (String) -> Void)?
        var lastLoadedURL: URL?
        var didRecoverTermination = false
        init(
            allowedPort: UInt16,
            onExternalURL: @escaping @MainActor (URL) -> Void,
            onLoadFailure: (@MainActor (String) -> Void)?
        ) {
            self.allowedPort = allowedPort
            self.onExternalURL = onExternalURL
            self.onLoadFailure = onLoadFailure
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

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            let nsErr = error as NSError
            if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled { return }
            if nsErr.domain == "WebKitErrorDomain" && nsErr.code == 102 { return }
            onLoadFailure?("Could not connect to local notebook server (\(error.localizedDescription)). Click Run to restart.")
        }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            if !didRecoverTermination, let url = lastLoadedURL {
                didRecoverTermination = true
                webView.load(URLRequest(url: url))
            } else {
                onLoadFailure?("Notebook web view stopped unexpectedly. Click Run to reopen your saved file.")
            }
        }
    }
}
