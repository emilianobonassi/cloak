import CryptoKit
import Darwin
import Foundation
import Security

// MARK: - Generic Work Host Lifecycle & Control Socket Primitives
// Reusable across Malibu, Antseed, Darkbloom, Yukon, and future P2P / Work host apps.

/// Shared operational phase model across Cloak Work hosts (Malibu, Antseed, Darkbloom, etc.).
public enum WorkHostRuntimeState: String, Codable, Equatable, Sendable {
    case notInstalled
    case installedIdle
    case starting
    case serving
    case paused
    case draining
    case switchingModel
    case degraded
    case needsAttention
    case blockedByPosture
}

/// Validates owner-only Unix domain control sockets (e.g., `$TMPDIR/macprovider-cli/ctl.sock`,
/// Antseed / Darkbloom local IPC sockets) AND their immediate parent directory before probing or connecting.
public enum WorkControlSocketPath {
    public static func isVerifiedOwnerSocket(
        at url: URL,
        expectedUID: uid_t = geteuid()
    ) -> Bool {
        let parentURL = url.deletingLastPathComponent()
        var parentStat = stat()
        guard lstat(parentURL.path, &parentStat) == 0 else { return false }
        guard (parentStat.st_mode & S_IFMT) == S_IFDIR else { return false }
        guard parentStat.st_uid == expectedUID else { return false }
        guard (parentStat.st_mode & 0o022) == 0 else { return false }

        var st = stat()
        guard lstat(url.path, &st) == 0 else { return false }
        guard (st.st_mode & S_IFMT) == S_IFSOCK else { return false }
        guard st.st_uid == expectedUID else { return false }
        guard (st.st_mode & 0o077) == 0 else { return false }
        return true
    }
}

// MARK: - Verified External Work Binary Resolver (Malibu / Antseed / Darkbloom / Yukon)

/// Artifact-specific verification boundary so native signed binaries (e.g. Malibu, Darkbloom)
/// and managed package-manager CLIs (e.g. Antseed npm symlinked scripts) share verification
/// infrastructure without misapplying native-only rules to interpreted packages.
public enum WorkBinaryTrustPolicy: Equatable, Sendable {
    /// Strict native Mach-O binary (`O_NOFOLLOW`, zero symlinks/hardlinks, Apple Developer ID team + identifier).
    case nativeSigned(DeveloperIDTrustPolicy)
    /// Managed package-manager CLI (resolves symlink to real package entry, validates package name & runtime boundary).
    case packageManager(expectedPackageName: String, allowManagedSymlink: Bool, minRuntimeMajor: Int)

    public var allowsSymlinkResolution: Bool {
        switch self {
        case .nativeSigned: false
        case .packageManager(_, let allowManagedSymlink, _): allowManagedSymlink
        }
    }
}

/// Candidate install path for a Work host CLI binary.
public struct WorkBinaryCandidate: Equatable, Sendable {
    public enum Location: Equatable, Sendable {
        case relativeToHome(String)
        case absolutePath(String)
    }

    public let location: Location
    public let requireOwnerPrivateChainUnderHome: Bool

    public init(
        location: Location,
        requireOwnerPrivateChainUnderHome: Bool
    ) {
        self.location = location
        self.requireOwnerPrivateChainUnderHome = requireOwnerPrivateChainUnderHome
    }

    public static func relativeToHome(
        _ relativePath: String,
        requireOwnerPrivateChainUnderHome: Bool = true
    ) -> Self {
        WorkBinaryCandidate(
            location: .relativeToHome(relativePath),
            requireOwnerPrivateChainUnderHome: requireOwnerPrivateChainUnderHome
        )
    }

    public static func absolutePath(_ path: String) -> Self {
        WorkBinaryCandidate(
            location: .absolutePath(path),
            requireOwnerPrivateChainUnderHome: false
        )
    }

    public func resolvedURL(homeDirectory: URL) -> URL {
        switch location {
        case .relativeToHome(let rel):
            homeDirectory.appendingPathComponent(rel).standardizedFileURL
        case .absolutePath(let path):
            URL(fileURLWithPath: path).standardizedFileURL
        }
    }
}

/// Strict Apple Developer ID + Hardened Runtime verification policy using native `Security.framework`.
public struct DeveloperIDTrustPolicy: Equatable, Sendable {
    public let teamIdentifier: String
    public let signingIdentifier: String
    public let requireHardenedRuntime: Bool

    public init(
        teamIdentifier: String,
        signingIdentifier: String,
        requireHardenedRuntime: Bool = true
    ) {
        self.teamIdentifier = teamIdentifier
        self.signingIdentifier = signingIdentifier
        self.requireHardenedRuntime = requireHardenedRuntime
    }

    private static let csRuntimeFlag: UInt32 = 0x0001_0000
    private static let csGetTaskAllowFlag: UInt32 = 0x0000_0004
    private static let forbiddenEntitlements: [String] = [
        "com.apple.security.get-task-allow",
        "com.apple.security.cs.allow-dyld-environment-variables",
        "com.apple.security.cs.disable-library-validation",
    ]

    public static func isSafePolicyIdentifier(_ value: String) -> Bool {
        guard !value.isEmpty, value.count <= 128 else { return false }
        return value.unicodeScalars.allSatisfy { s in
            (s.value >= 48 && s.value <= 57) // 0-9
                || (s.value >= 65 && s.value <= 90) // A-Z
                || (s.value >= 97 && s.value <= 122) // a-z
                || s == "." || s == "-" || s == "_"
        }
    }

    /// Strict Developer ID + Hardened Runtime + all-architectures verification without spawning `codesign`.
    public func validateBinary(at url: URL) -> Bool {
        guard Self.isSafePolicyIdentifier(teamIdentifier),
              Self.isSafePolicyIdentifier(signingIdentifier)
        else { return false }

        var staticCode: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, [], &staticCode) == errSecSuccess,
              let code = staticCode
        else { return false }

        let requirementString =
            "anchor apple generic and identifier \"\(signingIdentifier)\" "
            + "and certificate 1[field.1.2.840.113635.100.6.2.6] exists "
            + "and certificate leaf[field.1.2.840.113635.100.6.1.13] exists "
            + "and certificate leaf[subject.OU] = \"\(teamIdentifier)\""
        var requirement: SecRequirement?
        guard SecRequirementCreateWithString(requirementString as CFString, [], &requirement) == errSecSuccess,
              let req = requirement
        else { return false }

        let validationFlags = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures)
        guard SecStaticCodeCheckValidity(code, validationFlags, req) == errSecSuccess else {
            return false
        }

        var infoRef: CFDictionary?
        let infoFlags = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard SecCodeCopySigningInformation(code, infoFlags, &infoRef) == errSecSuccess,
              let info = infoRef as? [String: Any],
              let flagsNum = info[kSecCodeInfoFlags as String] as? NSNumber
        else { return false }

        let flags = flagsNum.uint32Value
        if requireHardenedRuntime && (flags & Self.csRuntimeFlag) == 0 {
            return false
        }
        guard (flags & Self.csGetTaskAllowFlag) == 0 else {
            return false
        }
        if let entitlements = info[kSecCodeInfoEntitlementsDict as String] as? [String: Any] {
            for key in Self.forbiddenEntitlements {
                if let enabled = entitlements[key] as? Bool, enabled {
                    return false
                }
            }
        }
        return true
    }
}

public enum WorkBinaryCodesignRequirement: Equatable, Sendable {
    /// Filesystem integrity checks only (`S_IFREG`, non-symlink, single-link, non-writable, owner-private chain).
    /// Suitable for open-source / npm / locally compiled CLIs (e.g. Antseed, Darkbloom).
    case none
    /// Strictly requires a matching Apple Developer ID + Hardened Runtime signature.
    /// Rejects unsigned or foreign-signed binaries fail-closed (e.g. Malibu `macprovider-cli`).
    case developerID(DeveloperIDTrustPolicy)
}

public enum WorkBinaryCodesignStatus: Equatable, Sendable {
    case verified(teamID: String, signingIdentifier: String)
    case notRequired
    case rejected(candidatePath: String, reason: String)
    case notFound

    public var shortLabel: String {
        switch self {
        case .verified: "Verified (Developer ID)"
        case .notRequired: "Installed"
        case .rejected: "Rejected (Unverified)"
        case .notFound: "Not found"
        }
    }
}

public struct WorkBinaryProbeResult: Equatable, Sendable {
    public let verifiedURL: URL?
    public let matchedCandidate: WorkBinaryCandidate?
    public let codesignStatus: WorkBinaryCodesignStatus
    public let rejectedCandidates: [String]

    public init(
        verifiedURL: URL?,
        matchedCandidate: WorkBinaryCandidate?,
        codesignStatus: WorkBinaryCodesignStatus,
        rejectedCandidates: [String]
    ) {
        self.verifiedURL = verifiedURL
        self.matchedCandidate = matchedCandidate
        self.codesignStatus = codesignStatus
        self.rejectedCandidates = rejectedCandidates
    }

    public static let notFound = WorkBinaryProbeResult(
        verifiedURL: nil,
        matchedCandidate: nil,
        codesignStatus: .notFound,
        rejectedCandidates: []
    )
}

/// Generic fail-closed binary resolver enforcing non-symlink regular files, no hardlink aliases,
/// non-group/world-writable permissions, owner-private home directory chains, and optional Developer ID codesign.
public enum VerifiedBinaryResolver {
    public typealias CodesignValidator = @Sendable (URL, DeveloperIDTrustPolicy) -> Bool

    public static func resolve(
        candidates: [WorkBinaryCandidate],
        codesign: WorkBinaryCodesignRequirement,
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        expectedUID: uid_t = geteuid(),
        codesignValidator: CodesignValidator = { url, policy in policy.validateBinary(at: url) }
    ) -> WorkBinaryProbeResult {
        let stdHome = homeDirectory.standardizedFileURL
        var rejected: [String] = []
        var firstRejection: (path: String, reason: String)?

        func recordRejection(path: String, reason: String) {
            if firstRejection == nil { firstRejection = (path, reason) }
            if rejected.count < 8 {
                rejected.append("\(path): \(reason)")
            }
        }

        for candidate in candidates {
            let url = candidate.resolvedURL(homeDirectory: stdHome)
            if candidate.requireOwnerPrivateChainUnderHome {
                guard isPath(url.path, strictlyUnderDirectory: stdHome.path) else {
                    recordRejection(path: url.path, reason: "path escapes home directory")
                    continue
                }
            }

            var st = stat()
            guard lstat(url.path, &st) == 0 else { continue }

            guard (st.st_mode & S_IFMT) == S_IFREG else {
                recordRejection(path: url.path, reason: "not a regular file (symlink or special node rejected)")
                continue
            }
            guard st.st_nlink == 1 else {
                recordRejection(path: url.path, reason: "hardlink alias rejected (nlink=\(st.st_nlink))")
                continue
            }
            guard (st.st_mode & 0o022) == 0 else {
                recordRejection(path: url.path, reason: "binary is group- or world-writable")
                continue
            }
            guard access(url.path, X_OK) == 0 else {
                recordRejection(path: url.path, reason: "file is not executable")
                continue
            }

            if candidate.requireOwnerPrivateChainUnderHome {
                guard st.st_uid == expectedUID else {
                    recordRejection(path: url.path, reason: "binary is not owned by current user")
                    continue
                }
                guard isOwnerPrivateDirectoryChain(
                    directory: url.deletingLastPathComponent(),
                    underHome: stdHome,
                    expectedUID: expectedUID
                ) else {
                    recordRejection(path: url.path, reason: "parent directory chain failed owner-private non-symlink check")
                    continue
                }
            }

            switch codesign {
            case .none:
                return WorkBinaryProbeResult(
                    verifiedURL: url,
                    matchedCandidate: candidate,
                    codesignStatus: .notRequired,
                    rejectedCandidates: rejected
                )
            case .developerID(let policy):
                if codesignValidator(url, policy) {
                    return WorkBinaryProbeResult(
                        verifiedURL: url,
                        matchedCandidate: candidate,
                        codesignStatus: .verified(
                            teamID: policy.teamIdentifier,
                            signingIdentifier: policy.signingIdentifier
                        ),
                        rejectedCandidates: rejected
                    )
                }
                recordRejection(
                    path: url.path,
                    reason: "failed Developer ID signature verification (\(policy.signingIdentifier), team \(policy.teamIdentifier))"
                )
            }
        }

        if let firstRejection {
            return WorkBinaryProbeResult(
                verifiedURL: nil,
                matchedCandidate: nil,
                codesignStatus: .rejected(candidatePath: firstRejection.path, reason: firstRejection.reason),
                rejectedCandidates: rejected
            )
        }
        return .notFound
    }

    public static func isOwnerPrivateDirectoryChain(
        directory: URL,
        underHome homeDirectory: URL,
        expectedUID: uid_t = geteuid()
    ) -> Bool {
        let stdHome = homeDirectory.standardizedFileURL.path
        var current = directory.standardizedFileURL
        guard isPath(current.path, equalOrUnderDirectory: stdHome) else { return false }

        while true {
            var st = stat()
            guard lstat(current.path, &st) == 0 else { return false }
            guard (st.st_mode & S_IFMT) == S_IFDIR else { return false }
            guard st.st_uid == expectedUID else { return false }
            guard (st.st_mode & 0o022) == 0 else { return false }
            if current.path == stdHome { return true }
            let parent = current.deletingLastPathComponent().standardizedFileURL
            if parent.path == current.path { return false }
            current = parent
        }
    }

    private static func isPath(_ path: String, strictlyUnderDirectory dir: String) -> Bool {
        let prefix = dir.hasSuffix("/") ? dir : dir + "/"
        return path.hasPrefix(prefix) && path.count > prefix.count
    }

    private static func isPath(_ path: String, equalOrUnderDirectory dir: String) -> Bool {
        path == dir || isPath(path, strictlyUnderDirectory: dir)
    }
}

// MARK: - Verified Script Envelope & Ephemeral 0600 Secret File Handoff (Zero `curl | bash`)

public struct VerifiedScriptOriginPolicy: Equatable, Sendable {
    public let allowedHosts: Set<String>
    public let allowedPaths: Set<String>
    public let maxBytes: Int

    public init(
        allowedHosts: Set<String>,
        allowedPaths: Set<String>,
        maxBytes: Int = 512 * 1024
    ) {
        self.allowedHosts = Set(allowedHosts.map { $0.lowercased() })
        self.allowedPaths = allowedPaths
        self.maxBytes = maxBytes
    }

    public func validate(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https",
              url.user == nil,
              url.password == nil,
              url.query == nil,
              url.fragment == nil,
              let host = url.host()?.lowercased(),
              allowedHosts.contains(host)
        else { return false }
        return allowedPaths.contains(url.path)
    }
}

public enum VerifiedScriptEnvelope {
    public static let defaultMaxBytes = 512 * 1024
    private static let forbiddenEnvKeys: Set<String> = [
        "BASH_ENV", "ENV", "IFS", "LD_PRELOAD", "LD_LIBRARY_PATH",
    ]

    public static func sha256Hex(of data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    /// Ensures `dirURL` is a real non-symlink owner-only `0700` directory owned by `expectedUID`.
    /// Uses `open(..., O_RDONLY | O_DIRECTORY | O_NOFOLLOW)` + `fstat` + `fchmod` to eliminate
    /// path-based TOCTOU and fail closed on foreign-owned, symlink, or un-chmodable directories.
    public static func ensureOwnerOnlyDirectory(
        _ dirURL: URL,
        expectedUID: uid_t = geteuid()
    ) throws {
        var preStat = stat()
        if lstat(dirURL.path, &preStat) != 0 {
            guard errno == ENOENT else {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EACCES)
            }
            try FileManager.default.createDirectory(
                at: dirURL,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
        } else if (preStat.st_mode & S_IFMT) != S_IFDIR {
            throw NSError(
                domain: "VerifiedScriptEnvelope",
                code: 3,
                userInfo: [NSLocalizedDescriptionKey: "Refused non-directory or symlink staging directory."]
            )
        }

        let fd = open(dirURL.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EACCES)
        }
        defer { close(fd) }

        var st = stat()
        guard fstat(fd, &st) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        guard (st.st_mode & S_IFMT) == S_IFDIR else {
            throw NSError(
                domain: "VerifiedScriptEnvelope",
                code: 3,
                userInfo: [NSLocalizedDescriptionKey: "Staging directory failed directory type check."]
            )
        }
        guard st.st_uid == expectedUID else {
            throw NSError(
                domain: "VerifiedScriptEnvelope",
                code: 4,
                userInfo: [NSLocalizedDescriptionKey: "Refused staging directory not owned by current user."]
            )
        }
        guard fchmod(fd, 0o700) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EPERM)
        }
    }

    /// Atomically stages verified script bytes with mode `0600` (`O_CREAT | O_EXCL | O_NOFOLLOW`)
    /// inside an owner-only `0700` non-symlink directory, eliminating any `0644 -> 0600` window.
    public static func writeOwnerOnlyAtomic(
        data: Data,
        toDirectory dirURL: URL,
        filename: String,
        maxBytes: Int = defaultMaxBytes
    ) throws -> URL {
        guard !data.isEmpty, data.count <= maxBytes else {
            throw NSError(
                domain: "VerifiedScriptEnvelope",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Script byte size out of bounds."]
            )
        }
        guard !filename.isEmpty, !filename.contains("/"), !filename.contains("..") else {
            throw NSError(
                domain: "VerifiedScriptEnvelope",
                code: 2,
                userInfo: [NSLocalizedDescriptionKey: "Invalid staged filename."]
            )
        }
        try ensureOwnerOnlyDirectory(dirURL)

        let tmpURL = dirURL.appendingPathComponent(".\(filename).\(UUID().uuidString).tmp")
        let fd = open(tmpURL.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode_t(0o600))
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EACCES)
        }
        var closed = false
        defer {
            if !closed { close(fd) }
        }
        do {
            try writeAllBytes(data, toFD: fd)
            _ = fsync(fd)
            close(fd)
            closed = true

            let targetURL = dirURL.appendingPathComponent(filename)
            if rename(tmpURL.path, targetURL.path) != 0 {
                let err = POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                unlink(tmpURL.path)
                throw err
            }
            return targetURL
        } catch {
            if !closed { close(fd); closed = true }
            unlink(tmpURL.path)
            throw error
        }
    }

    /// Reads and verifies exact staged bytes into memory via `O_RDONLY | O_NOFOLLOW` + `fstat`
    /// (`S_IFREG`, `st_nlink == 1`, exact byte count, exact SHA-256) so callers pipe verified bytes
    /// directly to `/bin/bash -s` on `standardInput` without verify->close->exec path TOCTOU.
    public static func readVerifiedStagedBytes(
        path: String,
        expectedSHA256Hex: String,
        maxBytes: Int = defaultMaxBytes
    ) -> Data? {
        let fd = open(path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_nlink == 1,
              st.st_size > 0,
              st.st_size <= maxBytes
        else { return nil }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: false)
        guard let data = try? handle.read(upToCount: maxBytes),
              data.count == Int(st.st_size)
        else { return nil }
        return sha256Hex(of: data) == expectedSHA256Hex ? data : nil
    }

    public static func boundedPreview(of data: Data, maxLines: Int = 40, maxChars: Int = 4000) -> String {
        let text = String(decoding: data, as: UTF8.self)
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false).prefix(maxLines)
        let joined = lines.joined(separator: "\n")
        if joined.count > maxChars {
            return String(joined.prefix(maxChars)) + "\n… (truncated preview)"
        }
        return joined
    }

    /// Builds a stripped, non-inherited environment for verified installers — never forwarding
    /// parent tokens, `DYLD_*`, `LD_*`, or shell startup hooks (`BASH_ENV`, `ENV`, `IFS`).
    /// Uses the per-user Darwin temporary directory (`0700`) rather than world-writable `/tmp`.
    public static func cleanInstallerEnvironment(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        temporaryDirectory: URL = FileManager.default.temporaryDirectory,
        extra: [String: String] = [:]
    ) -> [String: String] {
        var env: [String: String] = [
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "HOME": homeDirectory.path,
            "TMPDIR": temporaryDirectory.path,
            "LC_ALL": "C",
        ]
        for (key, value) in extra {
            let upper = key.uppercased()
            if upper.hasPrefix("DYLD_") || upper.hasPrefix("LD_") || forbiddenEnvKeys.contains(upper) {
                continue
            }
            env[key] = value
        }
        return env
    }

    fileprivate static func writeAllBytes(_ data: Data, toFD fd: Int32) throws {
        try data.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return }
            var written = 0
            while written < rawBuf.count {
                let n = write(fd, base.advanced(by: written), rawBuf.count - written)
                if n <= 0 {
                    if errno == EINTR { continue }
                    throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                }
                written += n
            }
        }
    }
}

/// Owner-only `0600` (`O_CREAT | O_EXCL | O_NOFOLLOW`) temporary secret file for passing credentials
/// (e.g., Malibu `MACPROVIDER_REFERRAL_CODE_FILE`, Antseed/Darkbloom join tokens) to a verified child
/// process without exposing secrets in `argv`, shell history, or `ps`, with explicit zeroize-and-unlink.
public struct EphemeralSecretFile: Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public let url: URL

    public var description: String { "[EPHEMERAL_SECRET_FILE]" }
    public var debugDescription: String { "[EPHEMERAL_SECRET_FILE]" }

    public static func create(
        secret: String,
        inDirectory dirURL: URL,
        prefix: String = "work-secret"
    ) throws -> EphemeralSecretFile {
        let trimmed = secret.trimmingCharacters(in: .whitespacesAndNewlines)
        let bytes = Data(trimmed.utf8)
        guard !bytes.isEmpty, bytes.count <= 4096 else {
            throw NSError(
                domain: "EphemeralSecretFile",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Secret length out of bounds."]
            )
        }
        guard !trimmed.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else {
            throw NSError(
                domain: "EphemeralSecretFile",
                code: 2,
                userInfo: [NSLocalizedDescriptionKey: "Secret contains control characters."]
            )
        }
        try VerifiedScriptEnvelope.ensureOwnerOnlyDirectory(dirURL)

        let safePrefix = prefix.unicodeScalars.filter {
            ($0.value >= 48 && $0.value <= 57)
                || ($0.value >= 65 && $0.value <= 90)
                || ($0.value >= 97 && $0.value <= 122)
                || $0 == "-" || $0 == "_"
        }
        let name = ".\(String(safePrefix)).\(UUID().uuidString).secret"
        let fileURL = dirURL.appendingPathComponent(name)
        let fd = open(fileURL.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode_t(0o600))
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EACCES)
        }
        var closed = false
        defer {
            if !closed { close(fd) }
        }
        do {
            try VerifiedScriptEnvelope.writeAllBytes(bytes, toFD: fd)
            _ = fsync(fd)
            close(fd)
            closed = true
            return EphemeralSecretFile(url: fileURL)
        } catch {
            if !closed { close(fd); closed = true }
            unlink(fileURL.path)
            throw error
        }
    }

    /// Overwrites the secret file with zero bytes (`O_NOFOLLOW`, owner + single-link verified),
    /// fsyncs, and unlinks it.
    public func zeroizeAndRemove(expectedUID: uid_t = geteuid()) {
        let fd = open(url.path, O_WRONLY | O_NOFOLLOW)
        if fd >= 0 {
            var st = stat()
            if fstat(fd, &st) == 0,
               (st.st_mode & S_IFMT) == S_IFREG,
               st.st_uid == expectedUID,
               st.st_nlink == 1,
               st.st_size > 0,
               st.st_size <= 65_536
            {
                let zeros = Data(repeating: 0, count: Int(st.st_size))
                try? VerifiedScriptEnvelope.writeAllBytes(zeros, toFD: fd)
                _ = fsync(fd)
            }
            close(fd)
        }
        unlink(url.path)
    }
}

/// Generic structured classification for Work host installer exit codes.
public struct WorkInstallExitClassification: Equatable, Sendable {
    public let exitCode: Int32
    public let category: String
    public let retryable: Bool
    public let userMessage: String
    public let nextAction: String?

    public init(
        exitCode: Int32,
        category: String,
        retryable: Bool,
        userMessage: String,
        nextAction: String? = nil
    ) {
        self.exitCode = exitCode
        self.category = category
        self.retryable = retryable
        self.userMessage = userMessage
        self.nextAction = nextAction
    }
}

// MARK: - Generic Protocol & Dual-Axis Economics Disclosures (Primitive S4)

public struct WorkTrustBoundaryDisclosure: Equatable, Sendable {
    public let weightIntegrityStatus: String
    public let computeIntegrityStatus: String
    public let plaintextBoundaryStatus: String
    public let attestationBoundaryNote: String?
    public let isHardwareTEEVerified: Bool

    public init(
        weightIntegrityStatus: String,
        computeIntegrityStatus: String,
        plaintextBoundaryStatus: String,
        attestationBoundaryNote: String? = nil,
        isHardwareTEEVerified: Bool = false
    ) {
        self.weightIntegrityStatus = weightIntegrityStatus
        self.computeIntegrityStatus = computeIntegrityStatus
        self.plaintextBoundaryStatus = plaintextBoundaryStatus
        self.attestationBoundaryNote = attestationBoundaryNote
        self.isHardwareTEEVerified = isHardwareTEEVerified
    }
}

/// Separates recorded currency earnings (e.g. Base Mainnet USDC) from beta points / non-withdrawable
/// reward units so no Work UI conflates points with cashout or invents ROI projections.
public struct WorkDualAxisEconomics: Equatable, Sendable {
    public let currencyAxisLabel: String
    public let currencyAxisNotice: String
    public let pointsAxisLabel: String?
    public let pointsAxisNotice: String?

    public init(
        currencyAxisLabel: String,
        currencyAxisNotice: String,
        pointsAxisLabel: String? = nil,
        pointsAxisNotice: String? = nil
    ) {
        self.currencyAxisLabel = currencyAxisLabel
        self.currencyAxisNotice = currencyAxisNotice
        self.pointsAxisLabel = pointsAxisLabel
        self.pointsAxisNotice = pointsAxisNotice
    }
}

public struct WorkHostDisclosureContract: Equatable, Sendable {
    public let networkId: String
    public let trustBoundary: WorkTrustBoundaryDisclosure
    public let economics: WorkDualAxisEconomics

    public init(
        networkId: String,
        trustBoundary: WorkTrustBoundaryDisclosure,
        economics: WorkDualAxisEconomics
    ) {
        self.networkId = networkId
        self.trustBoundary = trustBoundary
        self.economics = economics
    }
}
