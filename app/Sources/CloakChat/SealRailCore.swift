#if CLOAK_DEV_PRIVATE_FUNDS
import CloakFFI
import Darwin
import Foundation
import Network
import os

public struct SealPositionDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let token: String
    public let symbol: String
    public let mode: String
    public let decimals: UInt8

    public var isAaveEarn: Bool { mode == "aave" }

    public var cliSpec: String {
        symbol == "ETH" && mode == "idle" ? "eth" : "\(token):\(mode)"
    }
}

public struct SealProverMemoryDTO: Codable, Equatable, Sendable {
    public let requiredHeadroomBytes: UInt64
    public let usableBudgetBytes: UInt64
    public let activeGovernorBytes: UInt64
    public let availableHeadroomBytes: UInt64
    public let sufficient: Bool
    public let recommendUnloadLocalModels: Bool
}

public struct SealRegistryDTO: Codable, Equatable, Sendable {
    public let deploymentId: String
    public let chainName: String
    public let pool: String
    public let aavePool: String
    public let intentAdapter: String
    public let rfqAdapter: String
    public let convertAdapter: String
    public let defaultRpcUrl: String
    public let relayerUrl: String
    public let securityDisclosure: String
    public let backupWarning: String
    public let chainId: UInt64
    public let deploymentBlock: UInt64
    public let proverMinHeadroomBytes: UInt64
    public let mainnetAudited: Bool
    public let pinnedCodeHashCount: Int
    public let positions: [SealPositionDTO]
    public let proverMemory: SealProverMemoryDTO
}

public struct SealAddressSummaryDTO: Codable, Equatable, Sendable {
    public let suite: UInt8
    public let pkHex: String
    public let fingerprint: String
    public let length: Int
}

public struct SealBalanceRowDTO: Codable, Equatable, Identifiable, Sendable {
    public let positionId: String
    public let token: String
    public let symbol: String
    public let mode: String
    public let shares: String
    public let assets: String
    public let decimals: UInt8

    public var id: String { "\(positionId):\(mode)" }
}

public struct SealPendingPaymentDTO: Codable, Equatable, Identifiable, Sendable {
    public let direction: String
    public let status: String
    public let commitment: String
    public let position: String
    public let shares: String
    public let source: String

    public var id: String { "\(direction):\(commitment)" }
}

public struct SealBalanceSnapshotDTO: Codable, Equatable, Sendable {
    public let block: String
    public let blockHash: String
    public let idleBalances: [SealBalanceRowDTO]
    public let aaveEarnBalances: [SealBalanceRowDTO]
    public let noteCount: Int
    public let reservedNoteCount: Int
    public let payments: [SealPendingPaymentDTO]
}

public struct SealCliInvocationDTO: Codable, Equatable, Sendable {
    public let argv: [String]
    public let torProxyEnv: String
    public let seatbeltProfile: String
    public let requiresTouchId: Bool
    public let executesOnChain: Bool
    public let proverMemory: SealProverMemoryDTO
    public let disclosures: [String]
}

public struct SealBackupReceiptDTO: Codable, Equatable, Sendable {
    public let path: String
    public let sha256Hex: String
    public let modeOctal: String
    public let format: String
    public let stack: String
    public let bytes: Int
}

/// Opaque marker type for decoding arbitrary JSON objects returned in `seal.parse_envelope`.
public struct SealOpaqueEnvelopeDTO: Decodable, Equatable, Sendable {
    public init() {}
    public init(from decoder: any Decoder) throws {
        _ = try decoder.singleValueContainer()
    }
}

public enum SealPaymentKind: String, CaseIterable, Identifiable, Codable, Sendable {
    case reclaimable7Day = "Reclaimable (7 days)"
    case finalDirect = "Final (no reclaim)"

    public var id: Self { self }
    public var isDirectFinal: Bool { self == .finalDirect }

    public var disclosure: String {
        if isDirectFinal {
            return "Final on arrival: recipient receives immediately and you cannot reclaim it."
        }
        return "Default safe mode: recipient claims privately, or you can reclaim after 7 days."
    }
}

public struct SealRfqQuoteSummary: Codable, Equatable, Sendable {
    public static let pinnedSepoliaAdapter = "0x6CB08b1073CabEBFfE12304979f18526a064e846"
    public static let makerVisibilityNote =
        "Contacted quote makers see the trading pair, rounded size, and your accepted proof/nullifiers. Export an encrypted backup after private swaps."

    public let sellPosition: String
    public let buyPosition: String
    public let shares: String
    public let toPrecommitment: String
    public let tradeHash: String
    public let adapter: String
    public let deadline: UInt64

    public var isAdapterPinned: Bool {
        adapter
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .caseInsensitiveCompare(Self.pinnedSepoliaAdapter) == .orderedSame
    }

    public func isExpired(nowUnix: UInt64 = UInt64(Date.now.timeIntervalSince1970)) -> Bool {
        deadline <= nowUnix
    }

    public init(
        sellPosition: String,
        buyPosition: String,
        shares: String,
        toPrecommitment: String,
        tradeHash: String,
        adapter: String = Self.pinnedSepoliaAdapter,
        deadline: UInt64
    ) {
        self.sellPosition = sellPosition
        self.buyPosition = buyPosition
        self.shares = shares
        self.toPrecommitment = toPrecommitment
        self.tradeHash = tradeHash
        self.adapter = adapter
        self.deadline = deadline
    }
}

public enum SealBackupState: Equatable, Sendable {
    case requiredBeforeDeposits
    case verified(path: String, sha256Prefix: String, exportedAt: Date)
    case staleAfterActivity(reason: String)

    public static let mandatoryWarning =
        "Your 24 recovery words alone do NOT recover private swap quotes, peer payment memos, or pending outgoing payments. Save an encrypted backup file after activity."

    public var needsExport: Bool {
        if case .verified = self { return false }
        return true
    }

    public var statusTitle: String {
        switch self {
        case .requiredBeforeDeposits:
            return "Encrypted backup recommended"
        case .verified(_, let prefix, _):
            return "Backup verified (\(prefix)…)"
        case .staleAfterActivity(let reason):
            return "Updated backup needed · \(reason)"
        }
    }
}

public struct SealDepositBridgeIntent: Equatable, Sendable {
    public static let sepoliaChainId: UInt64 = 11_155_111

    public let chainId: UInt64
    public let poolAddress: String
    public let fundingAddress: String
    public let positionSpec: String
    public let symbol: String
    public let amountAtomic: String
    public let requiresErc20Approve: Bool
    public let disclosures: [String]

    public static func build(
        position: SealPositionDTO,
        amountAtomic: String,
        fundingAddress: String,
        poolAddress: String = "0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3"
    ) -> Self? {
        let amt = amountAtomic.trimmingCharacters(in: .whitespacesAndNewlines)
        let addr = fundingAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !amt.isEmpty,
              amt.allSatisfy(\.isNumber),
              amt.contains(where: { $0 != "0" }),
              addr.hasPrefix("0x"),
              addr.count == 42,
              addr.dropFirst(2).allSatisfy(\.isHexDigit)
        else {
            return nil
        }
        let isNativeEth = position.symbol == "ETH" && position.mode == "idle"
        return Self(
            chainId: sepoliaChainId,
            poolAddress: poolAddress,
            fundingAddress: addr,
            positionSpec: position.cliSpec,
            symbol: position.symbol,
            amountAtomic: amt,
            requiresErc20Approve: !isNativeEth,
            disclosures: [
                "Sepolia testnet only — funded by Cloak's built-in wallet.",
                "Deposits are public on Sepolia (funding address, token, and amount).",
                SealBackupState.mandatoryWarning,
            ]
        )
    }
}

public enum SealNetworkPosture: Equatable, Sendable {
    case ready(torProxy: String)
    case blockedLocalOnly
    case blockedOffline
    case needsTor

    public var isAllowed: Bool {
        if case .ready = self { return true }
        return false
    }

    public var label: String {
        switch self {
        case .ready:
            return "Protected over Tor"
        case .blockedLocalOnly:
            return "Paused by Local Only mode"
        case .blockedOffline:
            return "Paused by Offline Session"
        case .needsTor:
            return "Turn on Tor to connect"
        }
    }

    public static func evaluate(
        isLocalOnly: Bool,
        offlineEnforced: Bool,
        torEnabled: Bool,
        torProxy: String?
    ) -> Self {
        if offlineEnforced { return .blockedOffline }
        if isLocalOnly { return .blockedLocalOnly }
        guard torEnabled,
              let proxy = torProxy?.trimmingCharacters(in: .whitespacesAndNewlines),
              !proxy.isEmpty
        else {
            return .needsTor
        }
        return .ready(torProxy: proxy)
    }
}

public struct SealPinnedBinary: Equatable, Sendable {
    public let executablePath: String
    public let sha256Hex: String
    public let sizeBytes: Int64

    public static func verify(
        at url: URL,
        expectedSha256Hex: String,
        requireSafeParent: Bool = true
    ) throws(TacitBinaryError) -> Self {
        let expected = expectedSha256Hex
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard TacitBinaryVerifier.isValidSha256Hex(expected) else {
            throw .invalidExpectedPin
        }
        let (actual, size) = try TacitBinaryVerifier.streamSHA256(
            at: url,
            maxBytes: TacitBinaryPins.maxBinaryBytes,
            requireSafeParent: requireSafeParent
        )
        guard actual == expected else {
            throw .sha256Mismatch(expected: expected, actual: actual)
        }
        return Self(executablePath: url.path, sha256Hex: actual, sizeBytes: size)
    }
}

public enum SealAddressFormatter {
    public static func abbreviated(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.count > 28 {
            return "\(trimmed.prefix(14))…\(trimmed.suffix(10)) (\(trimmed.count) chars)"
        }
        return trimmed
    }
}

public enum SealAmountFormatter {
    /// Formats a non-negative integer atomic base-unit string into human-readable token units.
    public static func humanPreview(atomic: String, decimals: UInt8, symbol: String) -> String? {
        let digits = atomic.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !digits.isEmpty, digits.allSatisfy(\.isNumber) else { return nil }
        let stripped = digits.drop(while: { $0 == "0" })
        guard !stripped.isEmpty else { return "0 \(symbol)" }
        let scale = Int(decimals)
        if scale == 0 {
            return "\(stripped) \(symbol)"
        }
        let padded = stripped.count <= scale
            ? String(repeating: "0", count: scale - stripped.count + 1) + stripped
            : String(stripped)
        let splitIdx = padded.index(padded.endIndex, offsetBy: -scale)
        let whole = padded[..<splitIdx]
        let frac = padded[splitIdx...].reversed().drop(while: { $0 == "0" }).reversed()
        if frac.isEmpty {
            return "\(whole) \(symbol)"
        }
        return "\(whole).\(String(frac)) \(symbol)"
    }
}

/// Bridges Cloak's owner-only Tor Unix socket to an ephemeral `127.0.0.1:<port>` TCP SOCKS5 endpoint
/// (`socks5h://127.0.0.1:<port>`) for CLI workers that cannot parse `unix:` proxy URLs.
public final class SealTorLoopbackBridge: Sendable {
    public let port: UInt16
    public var socks5hURL: String { "socks5h://127.0.0.1:\(port)" }
    private let listener: NWListener
    private static let queue = DispatchQueue(label: "sh.regents.cloak.seal.tor-bridge")

    private init(port: UInt16, listener: NWListener) {
        self.port = port
        self.listener = listener
    }

    public static func start(unixSocketPath: String) async throws -> SealTorLoopbackBridge {
        var st = stat()
        guard lstat(unixSocketPath, &st) == 0, (st.st_mode & S_IFMT) == S_IFSOCK else {
            throw SealSandboxedRunner.RunnerError.launchFailed("Tor Unix socket is unavailable.")
        }
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
        let listener = try NWListener(using: params)
        listener.newConnectionHandler = { client in
            client.start(queue: Self.queue)
            let upstream = NWConnection(to: .unix(path: unixSocketPath), using: .tcp)
            upstream.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    upstream.stateUpdateHandler = nil
                    Self.pump(from: client, to: upstream)
                    Self.pump(from: upstream, to: client)
                case .failed, .waiting, .cancelled:
                    client.cancel()
                    upstream.cancel()
                default:
                    break
                }
            }
            upstream.start(queue: Self.queue)
        }
        let boundPort: UInt16? = await withCheckedContinuation { cont in
            let resumed = OSAllocatedUnfairLock(initialState: false)
            let finish: @Sendable (UInt16?) -> Void = { value in
                let shouldResume = resumed.withLock { already -> Bool in
                    if already { return false }
                    already = true
                    return true
                }
                guard shouldResume else { return }
                listener.stateUpdateHandler = nil
                cont.resume(returning: value)
            }
            listener.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    finish(listener.port?.rawValue)
                case .failed, .waiting, .cancelled:
                    finish(nil)
                default:
                    break
                }
            }
            Self.queue.asyncAfter(deadline: .now() + .seconds(5)) { finish(nil) }
            listener.start(queue: Self.queue)
        }
        guard let boundPort, boundPort > 0 else {
            listener.cancel()
            throw SealSandboxedRunner.RunnerError.launchFailed("Tor loopback bridge failed to bind.")
        }
        return SealTorLoopbackBridge(port: boundPort, listener: listener)
    }

    public func stop() {
        listener.cancel()
    }

    private static func pump(from src: NWConnection, to dst: NWConnection) {
        src.receive(minimumIncompleteLength: 1, maximumLength: 32_768) { data, _, isComplete, error in
            if let data, !data.isEmpty {
                dst.send(content: data, completion: .contentProcessed { sendErr in
                    if sendErr != nil {
                        src.cancel()
                        dst.cancel()
                    } else if isComplete {
                        dst.send(content: nil, isComplete: true, completion: .contentProcessed { _ in
                            dst.cancel()
                        })
                    } else {
                        Self.pump(from: src, to: dst)
                    }
                })
            } else if isComplete || error != nil {
                src.cancel()
                dst.cancel()
            } else {
                Self.pump(from: src, to: dst)
            }
        }
    }
}

public enum SealSandboxedRunner {
    public static let maxOutputBytes = 1_048_576

    public enum RunnerError: LocalizedError, Equatable, Sendable {
        case unsafeWorkDirectory(String)
        case outputExceededLimit
        case timedOut
        case launchFailed(String)

        public var errorDescription: String? {
            switch self {
            case .unsafeWorkDirectory(let detail):
                return "Refused unsafe SEAL work directory: \(detail)"
            case .outputExceededLimit:
                return "SEAL output exceeded 1 MiB safety limit."
            case .timedOut:
                return "SEAL worker timed out and was stopped."
            case .launchFailed(let message):
                return "Could not start confined SEAL worker: \(message)"
            }
        }
    }

    /// Validates all ancestors (no symlinks except macOS `/var`/`/tmp`/`/etc`, no world-writable
    /// non-sticky dirs), rejects symlinked or loosely-permissioned existing directories via an
    /// `O_RDONLY | O_DIRECTORY | O_NOFOLLOW` descriptor + `fstat`, and enforces `0700` on newly
    /// created directories via `fchmod`.
    public static func prepareOwnerOnlyWorkDirectory(_ url: URL) throws(RunnerError) {
        let rawPath = url.path
        guard rawPath.hasPrefix("/"),
              !url.pathComponents.contains("..")
        else {
            throw .unsafeWorkDirectory("work directory must be an absolute path without '..'")
        }

        // Validate every existing ancestor up to `/`
        var ancestor = url.deletingLastPathComponent()
        while ancestor.path != "/" && !ancestor.path.isEmpty {
            var ast = stat()
            if lstat(ancestor.path, &ast) == 0 {
                let isAllowedSystemLink = ancestor.path == "/var"
                    || ancestor.path == "/tmp"
                    || ancestor.path == "/etc"
                if (ast.st_mode & S_IFMT) == S_IFLNK && !isAllowedSystemLink {
                    throw .unsafeWorkDirectory("ancestor directory is a symbolic link")
                }
                if (ast.st_mode & S_IWOTH) != 0 && (ast.st_mode & S_ISVTX) == 0 {
                    throw .unsafeWorkDirectory("ancestor directory is world-writable")
                }
            }
            let next = ancestor.deletingLastPathComponent()
            if next.path == ancestor.path { break }
            ancestor = next
        }

        var existingStat = stat()
        let existed = lstat(rawPath, &existingStat) == 0
        if existed {
            let fileType = existingStat.st_mode & S_IFMT
            if fileType == S_IFLNK {
                throw .unsafeWorkDirectory("symbolic link refused")
            }
            guard fileType == S_IFDIR else {
                throw .unsafeWorkDirectory("expected a directory")
            }
        } else {
            do {
                try FileManager.default.createDirectory(
                    at: url,
                    withIntermediateDirectories: true,
                    attributes: [.posixPermissions: 0o700]
                )
            } catch {
                throw .launchFailed(error.localizedDescription)
            }
        }

        let dirFd = open(rawPath, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
        guard dirFd >= 0 else {
            throw .unsafeWorkDirectory(
                errno == ELOOP
                    ? "symbolic link refused"
                    : String(cString: strerror(errno))
            )
        }
        defer { close(dirFd) }

        var fdStat = stat()
        guard fstat(dirFd, &fdStat) == 0 else {
            throw .unsafeWorkDirectory(String(cString: strerror(errno)))
        }
        guard (fdStat.st_mode & S_IFMT) == S_IFDIR else {
            throw .unsafeWorkDirectory("expected a directory")
        }
        guard fdStat.st_uid == geteuid() else {
            throw .unsafeWorkDirectory("directory is not owned by the current user")
        }
        if existed {
            guard (fdStat.st_mode & 0o077) == 0 else {
                throw .unsafeWorkDirectory(
                    "existing work directory must be owner-only (0700), not group/world accessible"
                )
            }
        } else {
            guard fchmod(dirFd, mode_t(0o700)) == 0 else {
                throw .unsafeWorkDirectory("could not enforce 0700 permissions on new work directory")
            }
        }
    }

    /// Builds a clean confined child environment with both upper- and lower-case proxy variables.
    public static func buildEnvironment(
        workDirectory: URL,
        torProxyEnv: String
    ) -> [String: String] {
        var env: [String: String] = [
            "PATH": "/usr/bin:/bin",
            "HOME": workDirectory.path,
            "TMPDIR": workDirectory.path,
            "NO_PROXY": "",
            "no_proxy": "",
        ]
        let proxy = torProxyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
        if !proxy.isEmpty {
            env["HTTP_PROXY"] = proxy
            env["HTTPS_PROXY"] = proxy
            env["ALL_PROXY"] = proxy
            env["http_proxy"] = proxy
            env["https_proxy"] = proxy
            env["all_proxy"] = proxy
        }
        return env
    }

    /// Executes a verified binary under `/usr/bin/sandbox-exec` with deterministic synchronous EOF drain.
    public static func run(
        binary: SealPinnedBinary,
        invocation: SealCliInvocationDTO,
        workDirectory: URL,
        timeoutSeconds: TimeInterval = 30
    ) throws(RunnerError) -> (exitCode: Int32, stdout: Data) {
        try prepareOwnerOnlyWorkDirectory(workDirectory)

        let proc = Process()
        let outPipe = Pipe()
        let errPipe = Pipe()
        proc.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
        proc.arguments = ["-p", invocation.seatbeltProfile, binary.executablePath] + invocation.argv
        proc.currentDirectoryURL = workDirectory
        proc.environment = buildEnvironment(
            workDirectory: workDirectory,
            torProxyEnv: invocation.torProxyEnv
        )
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = outPipe
        proc.standardError = errPipe

        do {
            try proc.run()
        } catch {
            throw .launchFailed(error.localizedDescription)
        }
        let childPid = proc.processIdentifier
        try? outPipe.fileHandleForWriting.close()
        try? errPipe.fileHandleForWriting.close()

        let outHandle = outPipe.fileHandleForReading
        let errHandle = errPipe.fileHandleForReading
        let resultBox = OSAllocatedUnfairLock(initialState: (buf: Data(), overflow: false))
        let stdoutDone = DispatchSemaphore(value: 0)
        let stderrDone = DispatchSemaphore(value: 0)

        // Each reader thread solely owns closing its FileHandle on EOF/exit to prevent FD-reuse races.
        Thread.detachNewThread {
            defer {
                try? outHandle.close()
                stdoutDone.signal()
            }
            let outFd = outHandle.fileDescriptor
            var chunk = [UInt8](repeating: 0, count: 16_384)
            var collected = Data()
            while true {
                let n = Darwin.read(outFd, &chunk, chunk.count)
                if n < 0 {
                    if errno == EINTR { continue }
                    break
                }
                if n == 0 { break }
                if collected.count + n > maxOutputBytes {
                    resultBox.withLock { $0.overflow = true }
                    kill(childPid, SIGKILL)
                    break
                }
                collected.append(contentsOf: chunk.prefix(n))
            }
            let snapshot = collected
            resultBox.withLock { state in
                if !state.overflow {
                    state.buf = snapshot
                }
            }
        }

        Thread.detachNewThread {
            defer {
                try? errHandle.close()
                stderrDone.signal()
            }
            let errFd = errHandle.fileDescriptor
            var discard = [UInt8](repeating: 0, count: 4_096)
            while true {
                let n = Darwin.read(errFd, &discard, discard.count)
                if n < 0 && errno == EINTR { continue }
                if n <= 0 { break }
            }
        }

        let deadline = Date.now.addingTimeInterval(max(1, timeoutSeconds))
        while proc.isRunning && Date.now < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        let timedOut = proc.isRunning
        if timedOut {
            proc.terminate()
            Thread.sleep(forTimeInterval: 0.1)
            if proc.isRunning {
                kill(childPid, SIGKILL)
            }
        }
        proc.waitUntilExit()

        let stdoutDrained = stdoutDone.wait(timeout: .now() + .seconds(5)) == .success
        _ = stderrDone.wait(timeout: .now() + .seconds(2))

        let final = resultBox.withLock { $0 }
        if final.overflow {
            throw .outputExceededLimit
        }
        if timedOut || !stdoutDrained {
            throw .timedOut
        }
        return (proc.terminationStatus, final.buf)
    }

    /// Reads a regular, non-symlink file bounded to `maxBytes` via `O_NOFOLLOW`.
    public static func readOwnerFileNoFollow(at url: URL, maxBytes: Int) throws(RunnerError) -> Data {
        let fd = open(url.path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else {
            throw .launchFailed(String(cString: strerror(errno)))
        }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
            throw .launchFailed("Expected a regular exported backup file.")
        }
        var data = Data()
        var buf = [UInt8](repeating: 0, count: 16_384)
        while true {
            let n = Darwin.read(fd, &buf, buf.count)
            if n < 0 {
                if errno == EINTR { continue }
                throw .launchFailed(String(cString: strerror(errno)))
            }
            if n == 0 { break }
            if data.count + n > maxBytes {
                throw .outputExceededLimit
            }
            data.append(contentsOf: buf.prefix(n))
        }
        return data
    }
}
#endif
