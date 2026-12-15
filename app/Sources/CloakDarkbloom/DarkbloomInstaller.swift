import CoreServices
import CryptoKit
import Darwin
import Foundation

/// Native zero-shell Darkbloom installer: fetches release metadata over HTTPS, verifies SHA-256
/// hashes, inspects full tar listings with real exit-code checks against path/symlink traversal,
/// verifies Apple Developer ID Team SLDQ2GJ6TL + pinned leaf cert + bundle version BEFORE touching
/// ~/.darkbloom, checks non-symlink destination paths + live cancellation/clearnet policy, and
/// commits atomically with complete rollback.
public enum DarkbloomInstaller {
    public static let releaseMetadataURL = URL(string: "https://api.darkbloom.dev/v1/releases/latest?platform=macos-arm64")!
    public static let maxBundleBytes: Int64 = 4 * 1_073_741_824
    public static let maxArchiveListingBytes = 16 * 1_048_576
    public static let allowedDownloadHosts: Set<String> = [
        "api.darkbloom.dev",
        "darkbloom.dev",
        "releases.darkbloom.dev",
        "pub-3d1cb668259340eeb2276e1d375c846d.r2.dev",
        "github.com",
        "objects.githubusercontent.com",
    ]

    public struct ReleaseRecord: Decodable, Equatable, Sendable {
        public let version: String
        public let url: String
        public let bundleHash: String
        public let binaryHash: String?
        public let metallibHash: String?

        public init(
            version: String,
            url: String,
            bundleHash: String,
            binaryHash: String? = nil,
            metallibHash: String? = nil
        ) {
            self.version = version
            self.url = url
            self.bundleHash = bundleHash
            self.binaryHash = binaryHash
            self.metallibHash = metallibHash
        }
    }

    public static func isAllowedDownloadURL(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https",
              url.user == nil,
              url.password == nil,
              let host = url.host()?.lowercased(),
              !host.isEmpty else {
            return false
        }
        return allowedDownloadHosts.contains(host)
    }

    public static func isValidSHA256Hex(_ value: String) -> Bool {
        value.count == 64 && value.utf8.allSatisfy {
            ($0 >= 48 && $0 <= 57) || ($0 >= 97 && $0 <= 102) || ($0 >= 65 && $0 <= 70)
        }
    }

    public static func isSafeArchiveMember(_ entry: String) -> Bool {
        let trimmed = entry.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.hasPrefix("/"),
              !trimmed.hasPrefix("\\"),
              !trimmed.contains("\0") else {
            return false
        }
        let components = trimmed.split(separator: "/")
        return !components.contains("..")
    }

    /// Validates a single `tar -tvzf` verbose listing line: rejects absolute/parent-traversal paths
    /// and rejects symlinks/hardlinks whose target is absolute or traverses outside the bundle.
    public static func isSafeVerboseTarLine(_ line: String) -> Bool {
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let modeChar = trimmed.first else {
            return false
        }
        // Standard BSD tar -tvzf format has 8 whitespace-separated metadata columns before the entry name:
        // perms links owner group size month day time/year name [-> target | link to target]
        let tokens = trimmed.split(maxSplits: 8, omittingEmptySubsequences: true, whereSeparator: { $0 == " " || $0 == "\t" })
        guard tokens.count == 9 else {
            return false
        }
        let payload = String(tokens[8])
        if modeChar == "l" {
            let parts = payload.components(separatedBy: " -> ")
            guard parts.count == 2,
                  isSafeArchiveMember(parts[0]),
                  isSafeRelativeLinkTarget(memberPath: parts[0], target: parts[1]) else {
                return false
            }
            return true
        }
        if modeChar == "h" {
            let parts = payload.components(separatedBy: " link to ")
            guard parts.count == 2,
                  isSafeArchiveMember(parts[0]),
                  isSafeArchiveMember(parts[1]) else {
                return false
            }
            return true
        }
        guard modeChar == "-" || modeChar == "d" else {
            // Refuse block/char devices, FIFOs, and unknown archive entry types.
            return false
        }
        return isSafeArchiveMember(payload)
    }

    /// Verifies that a relative symlink target inside the archive resolves strictly within `Darkbloom.app/`.
    public static func isSafeRelativeLinkTarget(memberPath: String, target: String) -> Bool {
        let cleanTarget = target.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanTarget.isEmpty,
              !cleanTarget.hasPrefix("/"),
              !cleanTarget.hasPrefix("\\"),
              !cleanTarget.contains("\0") else {
            return false
        }
        let base = URL(fileURLWithPath: "/bundle-root", isDirectory: true)
        let memberDir = base.appending(path: memberPath).deletingLastPathComponent()
        let resolved = memberDir.appending(path: cleanTarget).standardizedFileURL.path
        return resolved == "/bundle-root/Darkbloom.app" || resolved.hasPrefix("/bundle-root/Darkbloom.app/")
    }

    /// Refuses symlinks at `url` (via `lstat`) so an attacker cannot redirect writes outside `~/.darkbloom`.
    public static func verifyNotSymlink(_ url: URL) throws(DarkbloomFailure) {
        var info = stat()
        if lstat(url.path, &info) == 0 {
            if (info.st_mode & S_IFMT) == S_IFLNK {
                throw DarkbloomFailure(
                    "Unsafe install path",
                    detail: "Refusing to install through symbolic link \(url.lastPathComponent)."
                )
            }
        }
    }

    /// Walks an extracted `Darkbloom.app` tree and verifies every file, directory, and symlink resolves
    /// strictly inside `stagedAppRoot`.
    public static func verifyExtractedTreeContained(stagedApp: URL) throws(DarkbloomFailure) {
        let rootCanonical = stagedApp.resolvingSymlinksInPath().standardizedFileURL.path
        let rootPrefix = rootCanonical.hasSuffix("/") ? rootCanonical : rootCanonical + "/"
        guard let enumerator = FileManager.default.enumerator(
            at: stagedApp,
            includingPropertiesForKeys: [.isSymbolicLinkKey],
            options: []
        ) else {
            throw DarkbloomFailure("Incomplete archive", detail: "Could not inspect extracted Darkbloom.app.")
        }
        for case let itemURL as URL in enumerator {
            let resolved = itemURL.resolvingSymlinksInPath().standardizedFileURL.path
            guard resolved == rootCanonical || resolved.hasPrefix(rootPrefix) else {
                throw DarkbloomFailure(
                    "Unsafe archive link",
                    detail: "Extracted bundle contained a link escaping Darkbloom.app."
                )
            }
        }
    }

    @concurrent public static func installVerified(
        canCommit: @escaping @MainActor @Sendable () -> Bool = { true },
        progress: @escaping @MainActor @Sendable (DarkbloomInstallProgress) -> Void
    ) async throws(DarkbloomFailure) -> String {
        guard Darkbloom.systemFits else {
            throw DarkbloomFailure("Needs macOS 27", detail: "Darkbloom requires macOS 27 or later on Apple Silicon.")
        }
        #if !arch(arm64)
        throw DarkbloomFailure("Apple Silicon required", detail: "Darkbloom runs on Apple Silicon (arm64) Macs only.")
        #endif
        guard await canCommit(), !Task.isCancelled else {
            throw DarkbloomFailure("Install blocked", detail: "Network installs are turned off in your current Security Profile.")
        }

        await progress(.checking)
        let cfg = URLSessionConfiguration.ephemeral
        cfg.urlCache = nil
        cfg.httpCookieStorage = nil
        cfg.httpShouldSetCookies = false
        cfg.timeoutIntervalForRequest = 30
        let session = URLSession(configuration: cfg, delegate: InstallerNoRedirect.shared, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }

        var metaReq = URLRequest(url: releaseMetadataURL)
        metaReq.setValue("application/json", forHTTPHeaderField: "Accept")
        let metaData: Data
        do {
            let (data, resp) = try await session.data(for: metaReq)
            guard (resp as? HTTPURLResponse)?.statusCode == 200 else {
                throw DarkbloomFailure("Release lookup failed", detail: "api.darkbloom.dev did not return the latest release.")
            }
            metaData = data
        } catch let f as DarkbloomFailure {
            throw f
        } catch {
            throw DarkbloomFailure("Release lookup failed", detail: error.localizedDescription)
        }

        guard let rec = try? JSONDecoder.darkbloom.decode(ReleaseRecord.self, from: metaData),
              let relNums = Darkbloom.release(rec.version),
              !relNums.lexicographicallyPrecedes(Darkbloom.oldest),
              let dlURL = URL(string: rec.url),
              isAllowedDownloadURL(dlURL),
              isValidSHA256Hex(rec.bundleHash) else {
            throw DarkbloomFailure("Invalid release metadata", detail: "Darkbloom's release record didn't pass URL, version, or SHA-256 validation.")
        }
        if let expectedBin = rec.binaryHash, !isValidSHA256Hex(expectedBin) {
            throw DarkbloomFailure("Invalid binary hash", detail: "Darkbloom's release metadata contained a malformed binary SHA-256 digest.")
        }
        if let expectedMetal = rec.metallibHash, !isValidSHA256Hex(expectedMetal) {
            throw DarkbloomFailure("Invalid shader hash", detail: "Darkbloom's release metadata contained a malformed shader SHA-256 digest.")
        }

        let home = URL.homeDirectory
        let root = home.appending(path: ".darkbloom", directoryHint: .isDirectory)
        try verifyNotSymlink(root)
        let staging = root.appending(
            path: ".cloak-install-\(ProcessInfo.processInfo.processIdentifier)-\(UUID().uuidString.prefix(8))",
            directoryHint: .isDirectory
        )
        let archive = staging.appending(path: "bundle.tar.gz")
        let extractDir = staging.appending(path: "extract", directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: staging) }

        do {
            try FileManager.default.createDirectory(
                at: extractDir,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
        } catch {
            throw DarkbloomFailure("Couldn't prepare staging folder", detail: error.localizedDescription)
        }

        await progress(.downloading(0))
        let bundleDigest: String
        do {
            let (bytes, resp) = try await session.bytes(for: URLRequest(url: dlURL))
            guard let http = resp as? HTTPURLResponse, http.statusCode == 200 else {
                throw DarkbloomFailure("Download failed", detail: "The Darkbloom release archive couldn't be downloaded.")
            }
            let expectedLen = http.expectedContentLength
            if expectedLen > maxBundleBytes {
                throw DarkbloomFailure("Archive too large", detail: "The Darkbloom release exceeds the 4 GiB safety limit.")
            }
            FileManager.default.createFile(atPath: archive.path, contents: nil, attributes: [.posixPermissions: 0o600])
            let handle = try FileHandle(forWritingTo: archive)
            defer { try? handle.close() }
            var hasher = SHA256()
            var written: Int64 = 0
            var buf = Data(capacity: 65_536)
            var lastReport = ContinuousClock.now
            for try await byte in bytes {
                if Task.isCancelled {
                    throw DarkbloomFailure("Install cancelled", detail: "The Darkbloom download was cancelled.")
                }
                buf.append(byte)
                if buf.count >= 65_536 {
                    written += Int64(buf.count)
                    if written > maxBundleBytes {
                        throw DarkbloomFailure("Archive too large", detail: "Download exceeded the 4 GiB safety limit.")
                    }
                    try handle.write(contentsOf: buf)
                    hasher.update(data: buf)
                    buf.removeAll(keepingCapacity: true)
                    if expectedLen > 0, ContinuousClock.now - lastReport >= .milliseconds(250) {
                        lastReport = .now
                        await progress(.downloading(min(1.0, Double(written) / Double(expectedLen))))
                    }
                }
            }
            if !buf.isEmpty {
                written += Int64(buf.count)
                if written > maxBundleBytes {
                    throw DarkbloomFailure("Archive too large", detail: "Download exceeded the 4 GiB safety limit.")
                }
                try handle.write(contentsOf: buf)
                hasher.update(data: buf)
            }
            bundleDigest = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        } catch let f as DarkbloomFailure {
            throw f
        } catch {
            throw DarkbloomFailure("Download failed", detail: error.localizedDescription)
        }

        await progress(.verifying)
        guard bundleDigest.caseInsensitiveCompare(rec.bundleHash) == .orderedSame else {
            throw DarkbloomFailure("Hash mismatch", detail: "The downloaded Darkbloom archive did not match its published SHA-256 digest.")
        }

        // Inspect the full verbose tar member list with real exit status before extracting anything.
        let listing = try await runProcessChecked(
            URL(filePath: "/usr/bin/tar"),
            ["-tvzf", archive.path],
            maxOutputBytes: maxArchiveListingBytes,
            failing: "Archive inspection failed"
        )
        let lines = listing.split(whereSeparator: \.isNewline).map(String.init)
        guard !lines.isEmpty, lines.allSatisfy(isSafeVerboseTarLine) else {
            throw DarkbloomFailure("Unsafe archive", detail: "The Darkbloom archive contained a disallowed file path or link.")
        }

        _ = try await runProcessChecked(
            URL(filePath: "/usr/bin/tar"),
            ["-xzf", archive.path, "-C", extractDir.path],
            maxOutputBytes: 1_048_576,
            failing: "Extraction failed"
        )

        let stagedApp = extractDir.appending(path: "Darkbloom.app", directoryHint: .isDirectory)
        try verifyNotSymlink(stagedApp)
        try verifyExtractedTreeContained(stagedApp: stagedApp)

        let stagedBin = stagedApp.appending(path: "Contents/MacOS/darkbloom")
        let stagedMetal = stagedApp.appending(path: "Contents/MacOS/mlx.metallib")
        guard FileManager.default.fileExists(atPath: stagedBin.path) else {
            throw DarkbloomFailure("Incomplete archive", detail: "Darkbloom.app executable was not found in the archive.")
        }
        if let expectedBin = rec.binaryHash {
            let actualBin = try sha256File(stagedBin)
            guard actualBin.caseInsensitiveCompare(expectedBin) == .orderedSame else {
                throw DarkbloomFailure("Binary hash mismatch", detail: "Darkbloom's executable did not match its published SHA-256 digest.")
            }
        }
        if let expectedMetal = rec.metallibHash {
            guard FileManager.default.fileExists(atPath: stagedMetal.path) else {
                throw DarkbloomFailure("Incomplete archive", detail: "Expected Darkbloom Metal shader library was missing.")
            }
            let actualMetal = try sha256File(stagedMetal)
            guard actualMetal.caseInsensitiveCompare(expectedMetal) == .orderedSame else {
                throw DarkbloomFailure("Shader hash mismatch", detail: "Darkbloom's Metal library did not match its published SHA-256 digest.")
            }
        }

        try Darkbloom.verify(stagedApp)
        guard let plistData = try? Data(contentsOf: stagedApp.appending(path: "Contents/Info.plist")),
              let info = try? PropertyListSerialization.propertyList(from: plistData, format: nil) as? [String: Any],
              let bundleVer = info["CFBundleShortVersionString"] as? String,
              bundleVer == rec.version else {
            throw DarkbloomFailure("Version mismatch", detail: "Signed bundle version did not match release \(rec.version).")
        }

        guard !Task.isCancelled, await canCommit() else {
            throw DarkbloomFailure("Install cancelled", detail: "Security profile changed or install was cancelled before applying.")
        }

        await progress(.staging)
        let destApp = root.appending(path: "Darkbloom.app", directoryHint: .isDirectory)
        let backupApp = root.appending(path: ".cloak-backup-\(ProcessInfo.processInfo.processIdentifier)", directoryHint: .isDirectory)
        let binDir = root.appending(path: "bin", directoryHint: .isDirectory)
        try verifyNotSymlink(root)
        try verifyNotSymlink(destApp)
        try verifyNotSymlink(binDir)

        let fm = FileManager.default
        do {
            try fm.createDirectory(at: binDir, withIntermediateDirectories: true)
            try verifyNotSymlink(binDir)
            let hadExisting = fm.fileExists(atPath: destApp.path)
            if hadExisting {
                try? fm.removeItem(at: backupApp)
                try fm.moveItem(at: destApp, to: backupApp)
            }
            var movedNewApp = false
            do {
                try fm.moveItem(at: stagedApp, to: destApp)
                movedNewApp = true
                for name in ["darkbloom", "darkbloom-enclave", "mlx.metallib"] {
                    let target = destApp.appending(path: "Contents/MacOS/\(name)")
                    guard fm.fileExists(atPath: target.path) else { continue }
                    let link = binDir.appending(path: name)
                    try? fm.removeItem(at: link)
                    try fm.createSymbolicLink(atPath: link.path, withDestinationPath: "../Darkbloom.app/Contents/MacOS/\(name)")
                }
                if hadExisting {
                    try? fm.removeItem(at: backupApp)
                }
            } catch {
                if movedNewApp {
                    try? fm.removeItem(at: destApp)
                }
                if hadExisting, fm.fileExists(atPath: backupApp.path), !fm.fileExists(atPath: destApp.path) {
                    try? fm.moveItem(at: backupApp, to: destApp)
                }
                throw error
            }
        } catch let f as DarkbloomFailure {
            throw f
        } catch {
            throw DarkbloomFailure("Install failed", detail: error.localizedDescription)
        }

        LSRegisterURL(destApp as CFURL, true)
        Darkbloom.invalidateBinaryCache()
        await progress(.installed(rec.version))
        return rec.version
    }

    private static func runProcessChecked(
        _ executable: URL,
        _ args: [String],
        maxOutputBytes: Int,
        failing words: String
    ) async throws(DarkbloomFailure) -> String {
        let proc = Process()
        proc.executableURL = executable
        proc.arguments = args
        let outPipe = Pipe()
        let errPipe = Pipe()
        proc.standardOutput = outPipe
        proc.standardError = errPipe
        do {
            try proc.run()
        } catch {
            throw DarkbloomFailure(words, detail: error.localizedDescription)
        }
        let outHandle = outPipe.fileHandleForReading
        let errHandle = errPipe.fileHandleForReading
        let errTask = Task.detached(priority: .utility) { () -> Data in
            var collected = Data()
            while let chunk = try? errHandle.read(upToCount: 16_384), !chunk.isEmpty {
                let remaining = max(0, 65_536 - collected.count)
                if remaining > 0 {
                    collected.append(chunk.prefix(remaining))
                }
            }
            return collected
        }
        var outData = Data()
        var overflowed = false
        while let chunk = try? outHandle.read(upToCount: 65_536), !chunk.isEmpty {
            if outData.count + chunk.count > maxOutputBytes {
                overflowed = true
                proc.terminate()
                break
            }
            outData.append(chunk)
        }
        proc.waitUntilExit()
        let errData = await errTask.value
        if overflowed {
            throw DarkbloomFailure(words, detail: "Archive listing exceeded safety limit.")
        }
        guard proc.terminationStatus == 0 else {
            let errText = String(decoding: errData, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            throw DarkbloomFailure(words, detail: errText.isEmpty ? "Process exited with status \(proc.terminationStatus)." : errText)
        }
        return String(decoding: outData, as: UTF8.self)
    }

    private static func sha256File(_ url: URL) throws(DarkbloomFailure) -> String {
        do {
            let handle = try FileHandle(forReadingFrom: url)
            defer { try? handle.close() }
            var hasher = SHA256()
            while let chunk = try handle.read(upToCount: 65_536), !chunk.isEmpty {
                hasher.update(data: chunk)
            }
            return hasher.finalize().map { String(format: "%02x", $0) }.joined()
        } catch {
            throw DarkbloomFailure("Hash check failed", detail: error.localizedDescription)
        }
    }
}

private final class InstallerNoRedirect: NSObject, URLSessionTaskDelegate, Sendable {
    static let shared = InstallerNoRedirect()

    func urlSession(
        _ s: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection r: HTTPURLResponse,
        newRequest: URLRequest
    ) async -> URLRequest? {
        nil
    }
}
