import CloakControl
import CloakFFI
import CryptoKit
import Darwin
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

    @concurrent public static func inspect(_ root: URL, arm: Bool) async throws -> Self {
        let checkout = try ApprovedCollectionDirectory(root)
        let folder = arm ? "solution-arm" : "solution"
        let source = root.appending(path: folder, directoryHint: .isDirectory)
        let manifest = try checkout.read(root.appending(path: "benchmark.json"), limit: 65_536)
        let hash = SHA256.hash(data: manifest).cloakHexString
        guard hash == supportedManifest else { throw CocoaError(.fileReadCorruptFile) }
        let solution = try ApprovedCollectionDirectory(source)
        var files: [Entry] = []
        var scanInputs: [PreflightInput] = []
        var remaining = 16 * 1024 * 1024
        var readFailed = false
        guard let entries = FileManager.default.enumerator(
            at: source,
            includingPropertiesForKeys: nil,
            errorHandler: { _, _ in
                readFailed = true
                return false
            }
        ) else {
            throw CocoaError(.fileReadNoPermission)
        }
        for (index, entry) in entries.enumerated() {
            try Task.checkCancellation()
            try solution.check()
            guard index < 4096, let file = entry as? URL else { throw CocoaError(.fileReadNoPermission) }
            let name = file.lastPathComponent.lowercased()
            var info = stat()
            guard !name.hasPrefix(".env"), name != ".git", !name.contains(where: \.isNewline),
                  lstat(file.path, &info) == 0 else {
                throw CocoaError(.fileReadNoPermission)
            }
            if info.st_mode & S_IFMT == S_IFDIR { continue }
            guard info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1 else {
                throw CocoaError(.fileReadNoPermission)
            }
            let (data, executable) = try solution.readEntry(file, limit: remaining, requireSingleLink: true)
            remaining -= data.count
            let relPath = try checkout.relativePath(of: file)
            let isBinary = data.contains(0) || !isValidUTF8(data)
            if !isBinary, let text = String(data: data, encoding: .utf8) {
                scanInputs.append(PreflightInput(path: relPath, content: text))
            }
            files.append(Entry(
                id: relPath, digest: SHA256.hash(data: data).cloakHexString,
                bytes: data.count, binary: isBinary, executable: executable
            ))
        }
        if readFailed { throw CocoaError(.fileReadNoPermission) }
        try solution.check()
        try checkout.check()
        guard !files.isEmpty else { throw CocoaError(.fileReadUnknown) }
        // Run offline PrivacyShield scan in memory before discarding source bytes.
        let findings: [YukonPreflightFinding]? = (try? CloakFFI.invoke(
            "yukon.preflight_scan", params: PreflightPayload(files: scanInputs)
        ) as YukonPreflightReply)?.findings
        return Self(
            date: .now, files: files.sorted { $0.id < $1.id },
            manifest: hash, folder: folder, reviewedAt: nil, preflightFindings: findings, manifestVerified: true
        )
    }

    /// Hardened read-only unpinned pre-flight inspection over track-declared `editablePaths`
    /// via `cloak-core::yukon::inspect_checkout`. Never verifies manifest or authorizes review/publication.
    @concurrent public static func inspectUnpinned(_ root: URL, editablePaths: [String]) async throws -> Self {
        struct InspectReq: Encodable, Sendable {
            let rootDir: String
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
            params: InspectReq(rootDir: root.path, editablePaths: editablePaths)
        )
        return Self(
            date: .now, files: reply.files.sorted { $0.id < $1.id },
            manifest: reply.manifestSha256 ?? "unpinned", folder: reply.scopeLabel,
            reviewedAt: nil, preflightFindings: reply.preflightFindings, manifestVerified: reply.manifestVerified
        )
    }

    private struct PreflightInput: Encodable, Sendable { let path, content: String }
    private struct PreflightPayload: Encodable, Sendable { let files: [PreflightInput] }

    private static func isValidUTF8(_ data: Data) -> Bool {
        var decoder = UTF8()
        var iterator = data.makeIterator()
        while true {
            switch decoder.decode(&iterator) {
            case .scalarValue: continue
            case .emptyInput: return true
            case .error: return false
            }
        }
    }
}
