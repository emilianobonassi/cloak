import CloakControl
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

    public let date: Date
    public let files: [Entry]
    public let manifest, folder: String
    public var reviewedAt: Date?

    public static let supportedManifest = "626ddcd8618c9b691a783655fd26c6a99abe8d63ea79d318229ad2627d7c900a"

    public func matches(arm: Bool) -> Bool {
        folder == (arm ? "solution-arm" : "solution") && manifest == Self.supportedManifest
            && !files.isEmpty && files.allSatisfy { $0.id.hasPrefix(folder + "/") }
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
            files.append(Entry(
                id: try checkout.relativePath(of: file),
                digest: SHA256.hash(data: data).cloakHexString,
                bytes: data.count,
                binary: data.contains(0) || !isValidUTF8(data),
                executable: executable
            ))
        }
        if readFailed { throw CocoaError(.fileReadNoPermission) }
        try solution.check()
        try checkout.check()
        guard !files.isEmpty else { throw CocoaError(.fileReadUnknown) }
        return Self(date: .now, files: files.sorted { $0.id < $1.id }, manifest: hash, folder: folder)
    }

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
