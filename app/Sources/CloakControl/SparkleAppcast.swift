import Foundation

/// Parses and fetches the latest default-channel (Stable) release version from a Sparkle 2 appcast feed.
public enum SparkleAppcast {
    public static let maxAppcastBytes = 1_048_576
    private static let sparkleNamespace = "http://www.andymatuschak.org/xml-namespaces/sparkle"

    public struct ReleaseVersion: Equatable, Sendable {
        public let shortVersion: String
        public let build: String
        public init(shortVersion: String, build: String) { self.shortVersion = shortVersion; self.build = build }
        public var displayString: String { shortVersion == build ? shortVersion : "\(shortVersion) (\(build))" }
    }

    public static func latestStableVersion(in data: Data) -> ReleaseVersion? {
        guard let doc = try? XMLDocument(data: data, options: .nodeLoadExternalEntitiesNever),
              let items = try? doc.nodes(forXPath: "/rss/channel/item") as? [XMLElement]
        else { return nil }
        var best: ReleaseVersion?
        for item in items {
            if let channel = sparkleChild("channel", of: item), !channel.isEmpty { continue }
            let enclosure = item.elements(forName: "enclosure").first
            if let os = sparkleAttr("os", of: enclosure), os.lowercased() != "macos" { continue }
            guard let build = sparkleChild("version", of: item) ?? sparkleAttr("version", of: enclosure) else { continue }
            let title = item.elements(forName: "title").first?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            let short = sparkleChild("shortVersionString", of: item)
                ?? sparkleAttr("shortVersionString", of: enclosure)
                ?? (title?.isEmpty == false ? title : nil)
                ?? build
            let candidate = ReleaseVersion(shortVersion: short, build: build)
            if let current = best {
                if candidate.build.compare(current.build, options: .numeric) == .orderedDescending { best = candidate }
            } else {
                best = candidate
            }
        }
        return best
    }

    public static func fetchLatestStableVersion(
        from url: URL,
        fetch: SparklePQVerifier.FetchHandler = { try await SparklePQVerifier.defaultFetch($0, maxBytes: maxAppcastBytes) }
    ) async throws -> ReleaseVersion? {
        guard url.scheme?.lowercased() == "https",
              let host = url.host?.lowercased(),
              SparklePQVerifier.allowedRedirectHosts.contains(host)
        else { throw SparklePQVerifier.VerificationError.untrustedUpdateURL(url.absoluteString) }
        return latestStableVersion(in: try await fetch(url))
    }

    public static func versionSummaryLine(
        installed: String,
        isBetaChannel: Bool,
        latestStable: String?,
        isCheckingStable: Bool,
        stableCheckFailed: Bool
    ) -> String {
        let base = "Installed: \(installed)"
        guard isBetaChannel else { return base }
        let stableText: String
        if let latestStable = latestStable?.trimmingCharacters(in: .whitespacesAndNewlines), !latestStable.isEmpty {
            stableText = latestStable
        } else if isCheckingStable {
            stableText = "checking…"
        } else if stableCheckFailed {
            stableText = "unavailable"
        } else {
            stableText = "not checked"
        }
        return "\(base) · Current Stable: \(stableText)"
    }

    private static func sparkleChild(_ local: String, of item: XMLElement) -> String? {
        for case let el as XMLElement in item.children ?? [] {
            guard el.name == "sparkle:\(local)" || (el.localName == local && el.uri == sparkleNamespace) else { continue }
            if let text = el.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty { return text }
        }
        return nil
    }

    private static func sparkleAttr(_ local: String, of enclosure: XMLElement?) -> String? {
        for attr in enclosure?.attributes ?? [] {
            guard attr.name == "sparkle:\(local)" || (attr.localName == local && attr.uri == sparkleNamespace) else { continue }
            if let text = attr.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty { return text }
        }
        return nil
    }
}
