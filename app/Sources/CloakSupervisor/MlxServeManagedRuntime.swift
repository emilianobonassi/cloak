import CloakControl
import CloakFFI
import CryptoKit
import Darwin
import Foundation
import os

public enum MlxServeManagedError: Error, LocalizedError, Equatable, Sendable {
    case unsupportedPlatform
    case packNotInstalled
    case pinVerificationFailed(String)
    case unsafePath(String)
    case memoryGovernorBusy(String)
    case portUnavailable
    case spawnFailed(String)
    case healthTimeout(String)

    public var errorDescription: String? {
        switch self {
        case .unsupportedPlatform:
            "Managed mlx-serve requires Apple Silicon and macOS 26.2 or later (macOS 15–26.1 uses vmlx-worker)."
        case .packNotInstalled:
            "Install the SHA-256-verified mlx-serve runtime pack (mlx_serve) first."
        case .pinVerificationFailed(let d):
            "Refusing to launch mlx-serve: \(d)"
        case .unsafePath(let d):
            "Refusing to launch mlx-serve with unsafe path: \(d)"
        case .memoryGovernorBusy(let d):
            "MemoryGovernor refused overlapping heavy model load: \(d)"
        case .portUnavailable:
            "Could not reserve an ephemeral 127.0.0.1 loopback port for mlx-serve."
        case .spawnFailed(let d):
            "Could not start sandboxed mlx-serve: \(d)"
        case .healthTimeout(let d):
            "Managed mlx-serve did not report /health 200 ready: \(d)"
        }
    }
}

public enum MlxServeHealthProbe: Equatable, Sendable {
    case ready
    case loading
    case warming
    case failed(Int)
}

/// Watchdog P1-1 / P1-2 / P2-1 / P2-2 compliant macOS 26.2+ Seatbelt-confined launcher
/// for Cloak's optional `mlx_serve` runtime pack (repackaged from MIT `ddalcu/mlx-serve` `>= v26.12.4`).
public actor MlxServeManagedRuntime {
    /// Upstream release provenance pinned for Regents Developer-ID repackaging (`app/build.sh`).
    /// Distinct from Cloak's repackaged signed `archiveSHA256` and per-file `Manifest.Pin` digests.
    public static let minimumUpstreamVersion = "26.12.4"
    public static let upstreamAssetFilename = "mlx-serve-bin-macos-arm64.tar.gz"
    public static let upstreamArchiveURL = "https://github.com/ddalcu/mlx-serve/releases/download/v26.12.4/mlx-serve-bin-macos-arm64.tar.gz"
    public static let upstreamArchiveSHA256 = "6af05dfbe960ebcc3a172fa1fcd4662fc9b3471bb8bd031da125eaaa748ca2fa"
    public static let maxHealthBodyBytes = 64 * 1024

    public struct LaunchSpec: Equatable, Sendable {
        public let binaryURL: URL
        public let metallibURL: URL
        public let modelPath: URL
        public let modelID: String
        public let estimatedBytes: UInt64
        public let gpuCeilingGiB: Int
        public let port: UInt16
        public let tmpDir: URL
        public let allowLossyInt8Experts: Bool

        public init(
            binaryURL: URL,
            metallibURL: URL,
            modelPath: URL,
            modelID: String,
            estimatedBytes: UInt64,
            gpuCeilingGiB: Int = MacHardwareProfile.current.mlxServeGpuCeilingGiB,
            port: UInt16,
            tmpDir: URL,
            allowLossyInt8Experts: Bool = false
        ) {
            self.binaryURL = binaryURL
            self.metallibURL = metallibURL
            self.modelPath = modelPath
            self.modelID = modelID
            self.estimatedBytes = estimatedBytes
            self.gpuCeilingGiB = max(4, min(4096, gpuCeilingGiB))
            self.port = port
            self.tmpDir = tmpDir
            self.allowLossyInt8Experts = allowLossyInt8Experts
        }
    }

    private struct ActiveProcess {
        let process: Process
        let exitTask: Task<Int32, Never>
        let modelID: String
        let baseURL: URL
        let tmpDir: URL
    }

    private var active: ActiveProcess?
    private let governor: CloakFFIHandle?
    private let logger = Logger(subsystem: "sh.regents.cloak.app", category: "mlx-serve-managed")

    public init(memoryGovernor: CloakFFIHandle? = nil) {
        self.governor = memoryGovernor
    }

    public var runningBaseURL: URL? {
        guard let active, active.process.isRunning else { return nil }
        return active.baseURL
    }

    /// Reserves an ephemeral TCP port bound strictly to `127.0.0.1`.
    public static func reserveLoopbackPort() -> UInt16? {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }
        var reuse: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let ok = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
            }
        }
        guard ok else { return nil }
        var bound = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(fd, $0, &len) == 0
            }
        }
        return named ? UInt16(bigEndian: bound.sin_port) : nil
    }

    /// Canonicalizes paths via Darwin `realpath` and rejects control/Seatbelt-syntax characters.
    public static func canonicalSafePath(_ url: URL) throws(MlxServeManagedError) -> String {
        let resolved: String
        if let ptr = Darwin.realpath(url.path, nil) {
            defer { free(ptr) }
            resolved = String(cString: ptr)
        } else {
            resolved = url.resolvingSymlinksInPath().standardizedFileURL.path
        }
        let unsafe = resolved.utf8.contains { $0 < 0x20 || $0 == 0x22 || $0 == 0x5C || $0 == 0x28 || $0 == 0x29 }
        guard resolved.hasPrefix("/"), !unsafe else {
            throw .unsafePath(url.path)
        }
        return resolved
    }

    /// Builds verified `v26.12.4` CLI arguments enforcing strict loopback, strict model IDs,
    /// RAM-only operation (`--recall`, `--lan-share`, and SSD persistence disabled), and GPU ceiling.
    public static func buildArguments(for spec: LaunchSpec) throws(MlxServeManagedError) -> [String] {
        let modelCanonical = try canonicalSafePath(spec.modelPath)
        guard !modelCanonical.hasPrefix("-") else { throw .unsafePath(modelCanonical) }
        return [
            "--serve",
            "--model", modelCanonical,
            "--host", "127.0.0.1",
            "--port", String(spec.port),
            "--strict-model-ids",
            "--gpu-ceiling-gib", String(max(4, min(4096, spec.gpuCeilingGiB))),
            "--max-resident-models", "1",
            "--log-file", "off",
            "--shutdown-persist-secs", "0",
        ]
    }

    /// Builds a strict Seatbelt profile denying all non-loopback networking, allowing loopback
    /// bind/accept solely on the ephemeral assigned port, blocking writes outside `/dev/null` and
    /// Cloak's `0700` temp directory, and denying reads of Cloak's entire Application Support directory
    /// plus `~/.ssh`, Keychains, `~/.aws`, `~/.gnupg`, `~/.kube`, and `~/.netrc` before narrowly
    /// re-allowing read access solely to `packDirectory`, `modelPath`, and `tmpDirectory`.
    public static func sandboxPolicy(
        packDirectory: URL,
        modelPath: URL,
        tmpDirectory: URL,
        port: UInt16,
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser
    ) throws(MlxServeManagedError) -> String {
        let pack = try canonicalSafePath(packDirectory)
        let model = try canonicalSafePath(modelPath)
        let tmp = try canonicalSafePath(tmpDirectory)
        let home = try canonicalSafePath(homeDirectory)
        let blockedReads = [
            "\(home)/Library/Application Support/Regents Cloak",
            "\(home)/.ssh",
            "\(home)/Library/Keychains",
            "\(home)/.aws",
            "\(home)/.gnupg",
            "\(home)/.kube",
            "\(home)/.netrc",
        ]
        var policy = "(version 1)(allow default)(deny network*)"
        policy += "(allow network-bind (local tcp \"localhost:\(port)\"))"
        policy += "(allow network-inbound (local tcp \"localhost:\(port)\"))"
        policy += "(allow network-outbound (remote tcp \"localhost:\(port)\"))"
        policy += "(deny file-write*)"
        policy += "(allow file-write* (literal \"/dev/null\") (subpath \"\(tmp)\"))"
        for sensitive in blockedReads {
            policy += "(deny file-read* (subpath \"\(sensitive)\"))"
        }
        policy += "(allow file-read* (subpath \"\(pack)\") (subpath \"\(model)\") (subpath \"\(tmp)\"))"
        return policy
    }

    /// Builds a sanitized offline environment stripping all proxy variables.
    public static func sanitizedEnvironment(tmpDirectory: URL) throws(MlxServeManagedError) -> [String: String] {
        let tmp = try canonicalSafePath(tmpDirectory)
        return [
            "HOME": tmp,
            "TMPDIR": tmp,
            "PATH": "/usr/bin:/bin",
            "HF_HUB_OFFLINE": "1",
            "TRANSFORMERS_OFFLINE": "1",
            "NO_PROXY": "127.0.0.1,::1",
            "no_proxy": "127.0.0.1,::1",
        ]
    }

    public static func verifyPinnedFile(at url: URL, expectedSHA256: String, label: String) throws(MlxServeManagedError) {
        let fm = FileManager.default
        guard let attrs = try? fm.attributesOfItem(atPath: url.path),
              attrs[.type] as? FileAttributeType == .typeRegular else {
            throw .pinVerificationFailed("\(label) is missing or not a regular file.")
        }
        guard let handle = try? FileHandle(forReadingFrom: url) else {
            throw .pinVerificationFailed("\(label) could not be opened for SHA-256 check.")
        }
        defer { try? handle.close() }
        var hasher = SHA256()
        while let chunk = try? handle.read(upToCount: 4 << 20), !chunk.isEmpty {
            hasher.update(data: chunk)
        }
        let actual = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard actual.caseInsensitiveCompare(expectedSHA256) == .orderedSame else {
            throw .pinVerificationFailed("\(label) SHA-256 mismatch (expected \(expectedSHA256.prefix(12)), got \(actual.prefix(12))).")
        }
    }

    /// Bounded `<= 64 KiB` `/health` check distinguishing `200 ok` from `503 loading`/`warming`.
    public static func probeHealth(baseURL: URL, session: URLSession? = nil) async -> MlxServeHealthProbe {
        let ownSession = session == nil
        let client = session ?? URLSession.cloakEphemeralNoRedirect(requestTimeout: 2, resourceTimeout: 3, bypassProxies: true)
        defer { if ownSession { client.invalidateAndCancel() } }
        var req = URLRequest(url: baseURL.appending(path: "health"))
        req.httpMethod = "GET"
        guard let (data, http) = try? await client.cloakBoundedData(for: req, maxBytes: maxHealthBodyBytes) else {
            return .failed(0)
        }
        let low = String(decoding: data, as: UTF8.self).lowercased()
        if http.statusCode == 200 { return .ready }
        if http.statusCode == 503 {
            if low.contains("loading") { return .loading }
            if low.contains("warming") { return .warming }
        }
        return .failed(http.statusCode)
    }

    public func start(
        manifest: Manifest,
        layout: Layout,
        modelPath: URL,
        modelID: String,
        estimatedBytes: UInt64,
        onHealthProgress: (@Sendable (MlxServeHealthProbe) -> Void)? = nil
    ) async throws -> URL {
        guard MacHardwareProfile.supportsManagedMlxServe else { throw MlxServeManagedError.unsupportedPlatform }
        guard let binPin = manifest.pin(for: .mlxServeBinary),
              let metallibPin = manifest.pin(for: .mlxServeMetallib) else {
            throw MlxServeManagedError.packNotInstalled
        }
        let binaryURL = layout.url(binPin)
        let metallibURL = layout.url(metallibPin)
        try Self.verifyPinnedFile(at: binaryURL, expectedSHA256: binPin.sha256, label: "mlx-serve")
        try Self.verifyPinnedFile(at: metallibURL, expectedSHA256: metallibPin.sha256, label: "mlx.metallib")

        await stop()

        if let governor {
            struct AcquireReq: Encodable { let kind, modelId: String; let estimatedBytes: UInt64 }
            struct AcquireRes: Decodable { let blockedByInFlight: String? }
            let plan: AcquireRes = try governor.call("acquire_heavy", params: AcquireReq(kind: "localChat", modelId: modelID, estimatedBytes: estimatedBytes))
            if let blocker = plan.blockedByInFlight {
                throw MlxServeManagedError.memoryGovernorBusy(blocker)
            }
        }

        let tmpDir = layout.runtimePacksRoot.appending(path: "mlx_serve/.run-\(UUID().uuidString.prefix(8))")
        do {
            try Places.makeOwnerOnly(tmpDir)
        } catch {
            releaseGovernorOnEarlyFailure(modelID: modelID)
            throw MlxServeManagedError.spawnFailed(error.localizedDescription)
        }

        guard let port = Self.reserveLoopbackPort() else {
            try? FileManager.default.removeItem(at: tmpDir)
            releaseGovernorOnEarlyFailure(modelID: modelID)
            throw MlxServeManagedError.portUnavailable
        }

        let spec = LaunchSpec(
            binaryURL: binaryURL,
            metallibURL: metallibURL,
            modelPath: modelPath,
            modelID: modelID,
            estimatedBytes: estimatedBytes,
            port: port,
            tmpDir: tmpDir
        )
        let packDir = binaryURL.deletingLastPathComponent()
        let args: [String]
        let policy: String
        let env: [String: String]
        let binCanonical: String
        do {
            args = try Self.buildArguments(for: spec)
            policy = try Self.sandboxPolicy(packDirectory: packDir, modelPath: modelPath, tmpDirectory: tmpDir, port: port)
            env = try Self.sanitizedEnvironment(tmpDirectory: tmpDir)
            binCanonical = try Self.canonicalSafePath(binaryURL)
        } catch {
            try? FileManager.default.removeItem(at: tmpDir)
            releaseGovernorOnEarlyFailure(modelID: modelID)
            throw error
        }

        let process = Process()
        let (exits, exitCont) = AsyncStream.makeStream(of: Int32.self)
        process.terminationHandler = { proc in
            exitCont.yield(proc.terminationStatus)
            exitCont.finish()
        }
        process.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
        process.arguments = ["-p", policy, binCanonical] + args
        process.environment = env
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
        } catch {
            exitCont.finish()
            try? FileManager.default.removeItem(at: tmpDir)
            releaseGovernorOnEarlyFailure(modelID: modelID)
            throw MlxServeManagedError.spawnFailed(error.localizedDescription)
        }

        let exitTask = Task<Int32, Never> {
            var code: Int32 = -1
            for await status in exits { code = status }
            return code
        }
        let baseURL = URL(string: "http://127.0.0.1:\(port)")!
        active = ActiveProcess(process: process, exitTask: exitTask, modelID: modelID, baseURL: baseURL, tmpDir: tmpDir)

        let deadline = ContinuousClock.now + .seconds(120)
        var lastProbe: MlxServeHealthProbe = .loading
        while ContinuousClock.now < deadline {
            if Task.isCancelled || !process.isRunning {
                await stop()
                try Task.checkCancellation()
                throw MlxServeManagedError.spawnFailed("mlx-serve exited before becoming ready (status \(process.terminationStatus)).")
            }
            let probe = await Self.probeHealth(baseURL: baseURL)
            lastProbe = probe
            onHealthProgress?(probe)
            if probe == .ready {
                logger.notice("managed Seatbelt mlx-serve ready on 127.0.0.1:\(port, privacy: .public)")
                return baseURL
            }
            try? await Task.sleep(for: .milliseconds(250))
        }
        await stop()
        throw MlxServeManagedError.healthTimeout(String(describing: lastProbe))
    }

    /// 4-state cancellation holding the `MemoryGovernor` heavy lease until process termination
    /// confirms GPU compute quiescence (`SIGTERM` + 2s `SIGKILL` fallback).
    public func stop() async {
        guard let current = active else { return }
        active = nil
        advanceGovernorCancel(modelID: current.modelID, phase: "requested", begin: true)
        advanceGovernorCancel(modelID: current.modelID, phase: "transportClosed", begin: false)
        if current.process.isRunning {
            current.process.terminate()
            advanceGovernorCancel(modelID: current.modelID, phase: "engineAcknowledged", begin: false)
            let killDeadline = ContinuousClock.now + .seconds(2)
            while current.process.isRunning && ContinuousClock.now < killDeadline {
                try? await Task.sleep(for: .milliseconds(50))
            }
            if current.process.isRunning {
                kill(current.process.processIdentifier, SIGKILL)
            }
            _ = await current.exitTask.value
        }
        advanceGovernorCancel(modelID: current.modelID, phase: "computeQuiescent", begin: false)
        try? FileManager.default.removeItem(at: current.tmpDir)
    }

    private func releaseGovernorOnEarlyFailure(modelID: String) {
        guard let governor else { return }
        struct RelReq: Encodable { let kind, modelId: String }
        let _: [String: Bool]? = try? governor.call("release_heavy", params: RelReq(kind: "localChat", modelId: modelID))
    }

    private func advanceGovernorCancel(modelID: String, phase: String, begin: Bool) {
        guard let governor else { return }
        if begin {
            struct BeginReq: Encodable { let kind, modelId: String }
            let _: [String: Bool]? = try? governor.call("begin_cancel", params: BeginReq(kind: "localChat", modelId: modelID))
        } else {
            struct AdvReq: Encodable { let kind, modelId, phase: String }
            let _: [String: Bool]? = try? governor.call("advance_cancel_phase", params: AdvReq(kind: "localChat", modelId: modelID, phase: phase))
        }
    }
}
