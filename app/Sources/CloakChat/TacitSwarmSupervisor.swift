#if CLOAK_DEV_PRIVATE_FUNDS
import CryptoKit
import Darwin
import Foundation
import os

/// Verified upstream pins and network bounds for Tacit Swarm & Phase-1 Ceremony workers.
public enum TacitBinaryPins {
    public static let proverReleaseTag = "tacit-prover-v0.7.1"
    public static let proverDarwinArm64TarballSha256 =
        "aaede6d0c9fe3c3a6fb735047ff0f4d98f5caa40c269a8f4bdcc0dbaa284b33e"
    public static let ceremonyReleaseTag = "ceremony1-v1.1.0"
    public static let ceremonyDarwinArm64BinarySha256 =
        "773f9513be4d195e31d1ff07ced00a7c4e83d3142c5240469be1f26f956dc626"
    public static let proverLoopbackPort: UInt16 = 47815
    public static let ceremonyCoordinatorURL = "http://136.36.139.116:18518"
    public static let ceremonyCoordinatorPort: UInt16 = 18518
    public static let maxArchiveBytes = 1_048_576
    public static let maxBinaryBytes: Int64 = 256 * 1_048_576
}

public enum TacitManagedWorkerKind: String, Codable, CaseIterable, Identifiable, Sendable {
    case prover = "tacit-prover"
    case ceremony = "tacit-p1ceremony"

    public var id: Self { self }

    public var displayTitle: String {
        self == .prover ? "tacit-prover" : "BLS12-381 Phase-1 Ceremony"
    }
}

public struct TacitVerifiedBinary: Codable, Equatable, Sendable {
    public let kind: TacitManagedWorkerKind
    public let executablePath: String
    public let sha256Hex: String
    public let sizeBytes: Int64
    public let verifiedAgainstOfficialPin: Bool
}

public enum TacitBinaryError: LocalizedError, Equatable, Sendable {
    case symlinkRejected
    case notRegularFile
    case worldWritableRejected
    case fileTooLarge(Int64)
    case emptyFile
    case invalidExpectedPin
    case sha256Mismatch(expected: String, actual: String)
    case extractionFailed(String)
    case missingExtractedBinary(String)
    case ioFailed(String)

    public var errorDescription: String? {
        switch self {
        case .symlinkRejected:
            "Refused symbolic link; choose a direct local file."
        case .notRegularFile:
            "Expected a regular local file."
        case .worldWritableRejected:
            "Refused file with world-writable permissions or unsafe parent directory."
        case .fileTooLarge(let limit):
            "File exceeded Cloak's \(limit.formatted())-byte safety limit."
        case .emptyFile:
            "Selected file is empty."
        case .invalidExpectedPin:
            "Expected SHA-256 pin must be 64 lowercase hexadecimal characters."
        case .sha256Mismatch(let expected, let actual):
            "SHA-256 mismatch: expected \(expected.prefix(12))…, got \(actual.prefix(12))…."
        case .extractionFailed(let detail):
            "Failed to unpack verified archive: \(detail)"
        case .missingExtractedBinary(let name):
            "Archive did not contain expected executable '\(name)'."
        case .ioFailed(let detail):
            "File check failed: \(detail)"
        }
    }
}

/// Streaming SHA-256 verifier and owner-only stager for Tacit Swarm executables and archives.
public enum TacitBinaryVerifier {
    public static func isValidSha256Hex(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return trimmed.count == 64 && trimmed.utf8.allSatisfy { b in
            (48...57).contains(b) || (97...102).contains(b)
        }
    }

    public static func inspectRegularFile(
        at url: URL,
        maxBytes: Int64,
        requireSafeParent: Bool
    ) throws(TacitBinaryError) -> Int64 {
        var st = stat()
        guard lstat(url.path, &st) == 0 else {
            throw .ioFailed(String(cString: strerror(errno)))
        }
        let fileType = st.st_mode & S_IFMT
        if fileType == S_IFLNK { throw .symlinkRejected }
        guard fileType == S_IFREG else { throw .notRegularFile }
        if (st.st_mode & S_IWOTH) != 0 { throw .worldWritableRejected }
        if requireSafeParent {
            var pst = stat()
            guard lstat(url.deletingLastPathComponent().path, &pst) == 0 else {
                throw .ioFailed("Cannot inspect parent directory.")
            }
            if (pst.st_mode & S_IWOTH) != 0 && (pst.st_mode & S_ISVTX) == 0 {
                throw .worldWritableRejected
            }
        }
        let size = Int64(st.st_size)
        if size <= 0 { throw .emptyFile }
        if size > maxBytes { throw .fileTooLarge(maxBytes) }
        return size
    }

    internal static func readRegularFileChunks(
        at url: URL,
        maxBytes: Int64,
        requireSafeParent: Bool,
        chunkSize: Int = 65_536,
        consume: (ArraySlice<UInt8>) -> Void
    ) throws(TacitBinaryError) -> Int64 {
        let expectedSize = try inspectRegularFile(
            at: url,
            maxBytes: maxBytes,
            requireSafeParent: requireSafeParent
        )
        let fd = open(url.path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else {
            throw errno == ELOOP ? .symlinkRejected : .ioFailed(String(cString: strerror(errno)))
        }
        defer { close(fd) }

        var totalRead: Int64 = 0
        var buffer = [UInt8](repeating: 0, count: chunkSize)
        while true {
            let n = buffer.withUnsafeMutableBytes { ptr in
                Darwin.read(fd, ptr.baseAddress, ptr.count)
            }
            if n < 0 {
                if errno == EINTR { continue }
                throw .ioFailed(String(cString: strerror(errno)))
            }
            if n == 0 { break }
            totalRead += Int64(n)
            if totalRead > maxBytes { throw .fileTooLarge(maxBytes) }
            consume(buffer.prefix(n))
        }
        guard totalRead > 0 else { throw .emptyFile }
        return max(expectedSize, totalRead)
    }

    public static func streamSHA256(
        at url: URL,
        maxBytes: Int64 = TacitBinaryPins.maxBinaryBytes,
        requireSafeParent: Bool = true
    ) throws(TacitBinaryError) -> (sha256: String, sizeBytes: Int64) {
        var hasher = SHA256()
        let size = try readRegularFileChunks(
            at: url,
            maxBytes: maxBytes,
            requireSafeParent: requireSafeParent
        ) { chunk in
            hasher.update(data: chunk)
        }
        let digest = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        return (digest, size)
    }

    public static func verifyDirectBinary(
        at url: URL,
        kind: TacitManagedWorkerKind,
        expectedSha256Hex: String,
        officialPin: Bool = true,
        requireSafeParent: Bool = true
    ) throws(TacitBinaryError) -> TacitVerifiedBinary {
        let expected = expectedSha256Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard isValidSha256Hex(expected) else { throw .invalidExpectedPin }
        let (actual, size) = try streamSHA256(
            at: url,
            maxBytes: TacitBinaryPins.maxBinaryBytes,
            requireSafeParent: requireSafeParent
        )
        guard actual == expected else {
            throw .sha256Mismatch(expected: expected, actual: actual)
        }
        return TacitVerifiedBinary(
            kind: kind,
            executablePath: url.standardizedFileURL.path,
            sha256Hex: actual,
            sizeBytes: size,
            verifiedAgainstOfficialPin: officialPin
        )
    }

    /// Verifies a pinned `.tar.gz` archive, extracts `memberName` into an owner-only (`0o700`)
    /// staging directory, and atomically installs it into `destinationDir`.
    public static func stageVerifiedTarGzBinary(
        tarballURL: URL,
        expectedTarballSha256: String,
        memberName: String,
        kind: TacitManagedWorkerKind,
        destinationDir: URL
    ) throws(TacitBinaryError) -> TacitVerifiedBinary {
        let expected = expectedTarballSha256
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard isValidSha256Hex(expected) else { throw .invalidExpectedPin }

        let fm = FileManager.default
        let stageDir = destinationDir.appending(path: ".stage-\(UUID().uuidString)")
        do {
            try fm.createDirectory(
                at: stageDir,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
            try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: destinationDir.path)
        } catch {
            throw .ioFailed("Cannot prepare owner-only staging directory.")
        }
        defer { try? fm.removeItem(at: stageDir) }

        // Single-pass copy into owner-only stageDir while computing SHA-256 to prevent TOCTOU.
        let stagedTarball = stageDir.appending(path: "source.tar.gz")
        let outFd = open(
            stagedTarball.path,
            O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW,
            mode_t(0o600)
        )
        guard outFd >= 0 else {
            throw .ioFailed(String(cString: strerror(errno)))
        }
        var writeErr: TacitBinaryError?
        var hasher = SHA256()
        do {
            _ = try readRegularFileChunks(
                at: tarballURL,
                maxBytes: TacitBinaryPins.maxBinaryBytes,
                requireSafeParent: false
            ) { chunk in
                guard writeErr == nil else { return }
                hasher.update(data: chunk)
                if let err = writeAll(fd: outFd, bytes: chunk) {
                    writeErr = err
                }
            }
        } catch {
            close(outFd)
            throw error
        }
        let closeOk = fsync(outFd) == 0 && close(outFd) == 0
        if let writeErr { throw writeErr }
        guard closeOk else {
            throw .ioFailed("Failed to flush staged archive to disk.")
        }
        let actualTarSha = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard actualTarSha == expected else {
            throw .sha256Mismatch(expected: expected, actual: actualTarSha)
        }

        let tar = Process()
        tar.executableURL = URL(filePath: "/usr/bin/tar")
        tar.arguments = [
            "-xzf", stagedTarball.path,
            "-C", stageDir.path,
            "--no-same-owner",
            "--no-same-permissions",
            memberName,
        ]
        tar.standardInput = FileHandle.nullDevice
        tar.standardOutput = FileHandle.nullDevice
        tar.standardError = FileHandle.nullDevice
        do {
            try tar.run()
            tar.waitUntilExit()
        } catch {
            throw .extractionFailed("Could not invoke /usr/bin/tar.")
        }
        guard tar.terminationStatus == 0 else {
            throw .extractionFailed("tar exited with status \(tar.terminationStatus).")
        }

        let extracted = stageDir.appending(path: memberName)
        guard fm.fileExists(atPath: extracted.path) else {
            throw .missingExtractedBinary(memberName)
        }
        let (binSha, binSize) = try streamSHA256(
            at: extracted,
            maxBytes: TacitBinaryPins.maxBinaryBytes,
            requireSafeParent: true
        )
        do {
            try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: extracted.path)
            let destBin = destinationDir.appending(path: memberName)
            guard Darwin.rename(extracted.path, destBin.path) == 0 else {
                throw TacitBinaryError.ioFailed(String(cString: strerror(errno)))
            }
            return TacitVerifiedBinary(
                kind: kind,
                executablePath: destBin.standardizedFileURL.path,
                sha256Hex: binSha,
                sizeBytes: binSize,
                verifiedAgainstOfficialPin: true
            )
        } catch let err as TacitBinaryError {
            throw err
        } catch {
            throw .ioFailed("Failed to install verified binary into owner-only directory.")
        }
    }

    internal static func writeAll(fd: Int32, bytes: ArraySlice<UInt8>) -> TacitBinaryError? {
        bytes.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return nil }
            var written = 0
            while written < raw.count {
                let n = Darwin.write(fd, base.advanced(by: written), raw.count - written)
                if n < 0 {
                    if errno == EINTR { continue }
                    return .ioFailed(String(cString: strerror(errno)))
                }
                written += n
            }
            return nil
        }
    }
}

/// Strict macOS Seatbelt (`sandbox-exec -p`) profiles for Tacit Swarm workers.
public enum TacitSwarmSandboxPolicy {
    private static let base = "(version 1)(allow default)(deny network*)"
        + "(allow network-bind (local unix-socket))(allow network-inbound (local unix-socket))"

    public static func forProver(
        port: UInt16 = TacitBinaryPins.proverLoopbackPort,
        allowPoolHTTPS: Bool = false
    ) -> String {
        var policy = base
            + "(allow network-bind (local tcp \"localhost:\(port)\"))"
            + "(allow network-inbound (local tcp \"localhost:\(port)\"))"
            + "(allow network-outbound (remote tcp \"localhost:\(port)\"))"
        if allowPoolHTTPS {
            policy += "(allow network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))"
                + "(allow network-outbound (remote tcp \"*:443\"))"
        }
        return policy
    }

    /// Confines the BLS12-381 Phase-1 ceremony worker strictly to outbound TCP port 18518.
    public static func forCeremony(
        port: UInt16 = TacitBinaryPins.ceremonyCoordinatorPort
    ) -> String {
        base + "(allow network-outbound (remote tcp \"*:\(port)\"))"
    }
}

/// Bounded sanitized output ring buffer for sandboxed Swarm worker logs.
public struct TacitProcessLogRing: Equatable, Sendable {
    public static let defaultMaxLines = 80
    public static let defaultMaxLineLength = 240

    public private(set) var lines: [String] = []
    public let maxLines: Int
    public let maxLineLength: Int

    public init(maxLines: Int = defaultMaxLines, maxLineLength: Int = defaultMaxLineLength) {
        self.maxLines = max(1, maxLines)
        self.maxLineLength = max(16, maxLineLength)
    }

    public mutating func append(_ rawLine: String) {
        let clean = Self.sanitizeLine(rawLine, maxLength: maxLineLength)
        guard !clean.isEmpty else { return }
        lines.append(clean)
        if lines.count > maxLines {
            lines.removeFirst(lines.count - maxLines)
        }
    }

    public mutating func clear() {
        lines.removeAll()
    }

    public static func sanitizeLine(_ raw: String, maxLength: Int = defaultMaxLineLength) -> String {
        var withoutAnsi = ""
        withoutAnsi.reserveCapacity(min(raw.count, maxLength))
        var idx = raw.startIndex
        while idx < raw.endIndex {
            if raw[idx] == "\u{1B}" {
                let next = raw.index(after: idx)
                if next < raw.endIndex, raw[next] == "[" {
                    var scan = raw.index(after: next)
                    while scan < raw.endIndex {
                        let byte = raw[scan].asciiValue ?? 0
                        scan = raw.index(after: scan)
                        if (0x40...0x7E).contains(byte) { break }
                    }
                    idx = scan
                    continue
                }
            }
            withoutAnsi.append(raw[idx])
            idx = raw.index(after: idx)
        }
        let filtered = withoutAnsi.unicodeScalars.filter { scalar in
            let v = scalar.value
            return !((0x202A...0x202E).contains(v)
                || (0x2066...0x2069).contains(v)
                || (v < 0x20 && v != 0x09)
                || v == 0x7F)
        }
        let collapsed = String(String.UnicodeScalarView(filtered))
            .components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
        return collapsed.count <= maxLength ? collapsed : String(collapsed.prefix(maxLength - 1)) + "…"
    }
}

public struct TacitExportableMove: Codable, Equatable, Sendable {
    public let block: Int
    public let position: Int
    public let bookmark: String
    public let destination: String
    public let item: String
    public let totals: [String: String]

    public init(
        block: Int,
        position: Int,
        bookmark: String,
        destination: String,
        item: String,
        totals: [String: String]
    ) {
        self.block = block
        self.position = position
        self.bookmark = bookmark
        self.destination = destination
        self.item = item
        self.totals = totals
    }
}

public enum TacitBookmarkExportFormat: String, CaseIterable, Sendable {
    case markdown = "md"
    case json = "json"
}

/// Safe symlink-rejecting local archive reader and owner-only bookmark exporter.
public enum TacitSafeFileIO {
    public static func readArchiveFile(
        at url: URL,
        maxBytes: Int = TacitBinaryPins.maxArchiveBytes
    ) throws(TacitBinaryError) -> String {
        var collected = Data()
        _ = try TacitBinaryVerifier.readRegularFileChunks(
            at: url,
            maxBytes: Int64(maxBytes),
            requireSafeParent: false,
            chunkSize: 16_384
        ) { chunk in
            collected.append(contentsOf: chunk)
        }
        guard let text = String(data: collected, encoding: .utf8) else {
            throw .ioFailed("Archive file is not valid UTF-8.")
        }
        let hasForbidden = text.unicodeScalars.contains { scalar in
            let v = scalar.value
            return (0x202A...0x202E).contains(v)
                || (0x2066...0x2069).contains(v)
                || (v < 0x20 && v != 0x09 && v != 0x0A && v != 0x0D)
                || v == 0x7F
        }
        guard !hasForbidden else {
            throw .ioFailed("Archive file contains hidden control or bidirectional override characters.")
        }
        return text
    }

    public static func renderBookmarks(
        chainId: UInt64,
        blockCount: Int,
        example: Bool,
        moves: [TacitExportableMove],
        format: TacitBookmarkExportFormat
    ) throws -> String {
        if format == .json {
            struct Payload: Encodable {
                let scope: String
                let chainId: UInt64
                let blockCount: Int
                let zkProofsVerifiedOffline: Bool
                let moves: [TacitExportableMove]
            }
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            let data = try encoder.encode(
                Payload(
                    scope: example ? "example" : "mainnet",
                    chainId: chainId,
                    blockCount: blockCount,
                    zkProofsVerifiedOffline: false,
                    moves: moves
                )
            )
            return String(decoding: data, as: UTF8.self) + "\n"
        }
        var out: [String] = [
            "# STARFISH V2 Verified Migration Bookmarks",
            "",
            "- Scope: \(example ? "Example / Local Test Chain" : "Ethereum Mainnet") (chainId \(chainId))",
            "- Blocks verified offline: \(blockCount) · Moves: \(moves.count)",
            "- Caveat: Verified SHA-256 `tacit-v2-list`, state chain, and `u128` totals offline. SP1/Ziren ZK proofs were NOT verified offline.",
            "",
        ]
        for move in moves {
            let totals = move.totals.sorted { $0.key < $1.key }
                .map { "\($0.key): \($0.value) units" }
                .joined(separator: ", ")
            out.append("## Block \(move.block) · Move #\(move.position)")
            out.append("- Bookmark: `\(move.bookmark)`")
            out.append("- Successor: `\(move.destination)`")
            out.append("- Item: `\(move.item)`")
            if !totals.isEmpty { out.append("- Totals: \(totals)") }
            out.append("")
        }
        return out.joined(separator: "\n")
    }

    public static func writeOwnerOnlyFile(data: Data, to url: URL) throws(TacitBinaryError) {
        var st = stat()
        if lstat(url.path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFLNK {
            throw .symlinkRejected
        }
        let parent = url.deletingLastPathComponent()
        let tmpURL = parent.appending(path: ".cloak-export-\(UUID().uuidString).tmp")
        let fd = open(tmpURL.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode_t(0o600))
        guard fd >= 0 else {
            throw .ioFailed(String(cString: strerror(errno)))
        }
        let bytes = Array(data)
        let writeErr = TacitBinaryVerifier.writeAll(fd: fd, bytes: bytes[...])
        let synced = writeErr == nil && fsync(fd) == 0
        let closed = close(fd) == 0
        if let writeErr {
            _ = unlink(tmpURL.path)
            throw writeErr
        }
        guard synced, closed, Darwin.rename(tmpURL.path, url.path) == 0 else {
            _ = unlink(tmpURL.path)
            throw .ioFailed("Could not save owner-only export file.")
        }
    }
}

/// Manages a single `sandbox-exec`-confined Tacit Swarm worker subprocess with bounded
/// sanitized output streaming and guaranteed `SIGTERM` -> `SIGKILL` teardown.
public final class TacitSandboxedWorkerProcess: @unchecked Sendable {
    private struct LifecycleState: Sendable {
        var stopped = false
        var exited = false
    }

    public let kind: TacitManagedWorkerKind
    public let pid: pid_t
    private let process: Process
    private let outputPipe: Pipe
    private let lifecycle = OSAllocatedUnfairLock(initialState: LifecycleState())

    private init(kind: TacitManagedWorkerKind, process: Process, outputPipe: Pipe) {
        self.kind = kind
        self.pid = process.processIdentifier
        self.process = process
        self.outputPipe = outputPipe
    }

    public var isRunning: Bool {
        lifecycle.withLock { !$0.stopped && !$0.exited } && process.isRunning
    }

    public static func launch(
        binary: TacitVerifiedBinary,
        arguments: [String],
        workDirectory: URL,
        sandboxPolicy: String,
        environment: [String: String],
        onLines: @escaping @Sendable ([String]) -> Void,
        onExit: @escaping @Sendable (Int32) -> Void
    ) throws -> TacitSandboxedWorkerProcess {
        let fm = FileManager.default
        try fm.createDirectory(
            at: workDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        try? fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: workDirectory.path)

        let pipe = Pipe()
        let proc = Process()
        proc.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
        proc.arguments = ["-p", sandboxPolicy, binary.executablePath] + arguments
        proc.currentDirectoryURL = workDirectory
        proc.environment = environment
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = pipe
        proc.standardError = pipe

        let lineBuffer = OSAllocatedUnfairLock(initialState: Data())
        pipe.fileHandleForReading.readabilityHandler = { handle in
            let chunk = handle.availableData
            if chunk.isEmpty {
                handle.readabilityHandler = nil
                return
            }
            let ready: [String] = lineBuffer.withLock { buf in
                buf.append(chunk)
                var emitted: [String] = []
                while let nl = buf.firstIndex(of: 0x0A) {
                    emitted.append(String(decoding: buf[..<nl], as: UTF8.self))
                    buf.removeSubrange(...nl)
                }
                if buf.count > 4_096 {
                    emitted.append(String(decoding: buf, as: UTF8.self))
                    buf.removeAll(keepingCapacity: true)
                }
                return emitted
            }
            if !ready.isEmpty { onLines(ready) }
        }

        let worker = TacitSandboxedWorkerProcess(kind: binary.kind, process: proc, outputPipe: pipe)
        let stateLock = worker.lifecycle
        proc.terminationHandler = { finished in
            stateLock.withLock { $0.exited = true }
            pipe.fileHandleForReading.readabilityHandler = nil
            let tail: [String] = lineBuffer.withLock { buf in
                guard !buf.isEmpty else { return [] }
                let str = String(decoding: buf, as: UTF8.self)
                buf.removeAll()
                return [str]
            }
            if !tail.isEmpty { onLines(tail) }
            try? pipe.fileHandleForReading.close()
            onExit(finished.terminationStatus)
        }

        do {
            try proc.run()
            try? pipe.fileHandleForWriting.close()
        } catch {
            pipe.fileHandleForReading.readabilityHandler = nil
            try? pipe.fileHandleForReading.close()
            try? pipe.fileHandleForWriting.close()
            if proc.isRunning { proc.terminate() }
            throw error
        }
        return worker
    }

    public func stop() {
        let shouldStop = lifecycle.withLock { state -> Bool in
            if state.stopped { return false }
            state.stopped = true
            return !state.exited
        }
        outputPipe.fileHandleForReading.readabilityHandler = nil
        guard shouldStop else {
            try? outputPipe.fileHandleForReading.close()
            return
        }
        let proc = process
        let childPid = pid
        let stateLock = lifecycle
        if proc.isRunning {
            proc.terminate()
            DispatchQueue.global(qos: .utility).async {
                let deadline = Date.now.addingTimeInterval(2.0)
                while proc.isRunning, !stateLock.withLock({ $0.exited }), Date.now < deadline {
                    Thread.sleep(forTimeInterval: 0.05)
                }
                let stillLive = stateLock.withLock { !$0.exited } && proc.isRunning
                if stillLive { kill(childPid, SIGKILL) }
            }
        } else {
            try? outputPipe.fileHandleForReading.close()
        }
    }
}
#endif
