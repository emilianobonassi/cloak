import CloakControl
import Foundation

/// IMD and POIDH choose their own routes and timeouts. Both disable redirects and URL loading system storage.
func publicWorkSession(_ configuration: URLSessionConfiguration) -> URLSession {
    configuration.httpCookieStorage = nil; configuration.urlCredentialStorage = nil; configuration.urlCache = nil
    return URLSession(configuration: configuration, delegate: CloakNoRedirectDelegate.shared, delegateQueue: nil)
}
