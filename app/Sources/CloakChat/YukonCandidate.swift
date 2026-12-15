import CloakFFI
import Foundation

/// A read-only inventory of local bytes, never an executable checkout or an approved upload.
public struct YukonCandidate: Codable, Sendable, Equatable {
    public struct Entry: Codable, Sendable, Identifiable, Equatable {
        public let id, digest: String
        public let bytes: Int
        public let binary: Bool
        public let executable: Bool?
    }

    public struct DiffSummary: Equatable, Sendable {
        public let added: Int
        public let changed: Int
        public let removed: Int
        public let byteDelta: Int
    }

    public let date: Date
    public let files: [Entry]
    public let manifest, folder: String
    public var reviewedAt: Date?
    public let preflightFindings: [YukonPreflightFinding]?
    public let manifestVerified: Bool?

    public static let supportedManifest = "626ddcd8618c9b691a783655fd26c6a99abe8d63ea79d318229ad2627d7c900a"

    public var isManifestVerified: Bool { manifestVerified ?? (manifest == Self.supportedManifest) }

    public var totalBytes: Int {
        files.reduce(0) { $0 + $1.bytes }
    }

    public func matches(arm: Bool) -> Bool {
        isManifestVerified && folder == (arm ? "solution-arm" : "solution") && manifest == Self.supportedManifest
            && !files.isEmpty && files.allSatisfy { $0.id.hasPrefix(folder + "/") }
    }

    public static func diffSummary(current: YukonCandidate, previous: YukonCandidate) -> DiffSummary {
        let old = Dictionary(previous.files.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let added = current.files.filter { old[$0.id] == nil }.count
        let changed = current.files.filter { if let prev = old[$0.id] { return prev != $0 } else { return false } }.count
        let removed = Set(old.keys).subtracting(current.files.map(\.id)).count
        return DiffSummary(added: added, changed: changed, removed: removed, byteDelta: current.totalBytes - previous.totalBytes)
    }

    /// Hardened read-only pinned `labinius.fast` inspection via shared `cloak-core::yukon::inspect_checkout`.
    @concurrent public static func inspect(_ root: URL, arm: Bool) async throws -> Self {
        try await invokeInspect(root: root, arm: arm, editablePaths: [])
    }

    /// Hardened read-only unpinned pre-flight inspection over track-declared `editablePaths`
    /// via shared `cloak-core::yukon::inspect_checkout`. Never verifies manifest or authorizes review/publication.
    @concurrent public static func inspectUnpinned(_ root: URL, editablePaths: [String]) async throws -> Self {
        try await invokeInspect(root: root, arm: nil, editablePaths: editablePaths)
    }

    private static func invokeInspect(root: URL, arm: Bool?, editablePaths: [String]) async throws -> Self {
        try Task.checkCancellation()
        struct InspectReq: Encodable, Sendable {
            let rootDir: String
            let arm: Bool?
            let editablePaths: [String]
        }
        struct InspectReply: Decodable, Sendable {
            let scopeLabel: String
            let manifestSha256: String?
            let manifestVerified: Bool
            let files: [Entry]
            let preflightFindings: [YukonPreflightFinding]
        }
        let reply: InspectReply = try CloakFFI.invoke(
            "yukon.inspect_checkout",
            params: InspectReq(rootDir: root.path, arm: arm, editablePaths: editablePaths)
        )
        return Self(
            date: .now, files: reply.files.sorted { $0.id < $1.id },
            manifest: reply.manifestSha256 ?? "unpinned", folder: reply.scopeLabel,
            reviewedAt: nil, preflightFindings: reply.preflightFindings, manifestVerified: reply.manifestVerified
        )
    }
}
