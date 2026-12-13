import CloakControl
import CryptoKit
import Darwin
import Foundation
import Network
import Observation
import os

public enum PackDownloadTransport: Sendable, Equatable {
    case direct, offline, torRequiredUnavailable(String), torSocks5(host: String, port: UInt16), torHTTPConnectProxy(host: String, port: UInt16), torUnixSocket(path: String)
}

private final class LoopbackUnixRelay: Sendable {
    let port: UInt16
    private let listener: NWListener
    private static let queue = DispatchQueue(label: "sh.regents.cloak.runtime-pack.tor-bridge")

    private init(port: UInt16, listener: NWListener) {
        self.port = port
        self.listener = listener
    }

    private static func makeListener(unixSocketPath: String) throws(Failure) -> NWListener {
        guard FileManager.default.fileExists(atPath: unixSocketPath) else {
            throw Failure(.partMissing, "Tor SOCKS5 socket unavailable; refusing clearnet runtime pack download.")
        }
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
        let listener: NWListener
        do { listener = try NWListener(using: params) } catch {
            throw Failure(.partMissing, "Could not bind Tor loopback bridge.")
        }
        listener.newConnectionHandler = { client in
            client.start(queue: Self.queue)
            let upstream = NWConnection(to: .unix(path: unixSocketPath), using: .tcp)
            upstream.stateUpdateHandler = { state in
                if case .ready = state {
                    upstream.stateUpdateHandler = nil
                    Self.pump(client, upstream)
                    Self.pump(upstream, client)
                } else if case .failed = state {
                    client.cancel()
                    upstream.cancel()
                }
            }
            upstream.start(queue: Self.queue)
        }
        return listener
    }

    static func startAsync(unixSocketPath: String) async throws(Failure) -> LoopbackUnixRelay {
        let listener = try makeListener(unixSocketPath: unixSocketPath)
        let port: UInt16? = await withCheckedContinuation { cont in
            let resumed = OSAllocatedUnfairLock(initialState: false)
            let finish: @Sendable (UInt16?) -> Void = { value in
                guard resumed.withLock({ let was = $0; $0 = true; return !was }) else { return }
                listener.stateUpdateHandler = nil
                cont.resume(returning: value)
            }
            listener.stateUpdateHandler = { state in
                switch state {
                case .ready: finish(listener.port?.rawValue)
                case .failed, .waiting, .cancelled: finish(nil)
                default: break
                }
            }
            Self.queue.asyncAfter(deadline: .now() + .seconds(5)) { finish(nil) }
            listener.start(queue: Self.queue)
        }
        guard let port, port > 0 else {
            listener.cancel()
            throw Failure(.partMissing, "Tor loopback bridge failed to start.")
        }
        return LoopbackUnixRelay(port: port, listener: listener)
    }

    init(unixSocketPath: String) throws(Failure) {
        let listener = try Self.makeListener(unixSocketPath: unixSocketPath)
        let sem = DispatchSemaphore(value: 0)
        let portBox = OSAllocatedUnfairLock<UInt16?>(initialState: nil)
        listener.stateUpdateHandler = { state in
            switch state {
            case .ready:
                portBox.withLock { $0 = listener.port?.rawValue }
                listener.stateUpdateHandler = nil
                sem.signal()
            case .failed, .waiting, .cancelled:
                listener.stateUpdateHandler = nil
                sem.signal()
            default: break
            }
        }
        listener.start(queue: Self.queue)
        _ = sem.wait(timeout: .now() + 5)
        guard let bound = portBox.withLock({ $0 }), bound > 0 else {
            listener.cancel()
            throw Failure(.partMissing, "Tor loopback bridge failed to start.")
        }
        self.port = bound
        self.listener = listener
    }

    func stop() { listener.cancel() }

    private static func pump(_ src: NWConnection, _ dst: NWConnection) {
        src.receive(minimumIncompleteLength: 1, maximumLength: 262_144) { data, _, done, err in
            guard err == nil, data != nil || done else {
                src.cancel()
                dst.cancel()
                return
            }
            dst.send(content: data, contentContext: done ? .finalMessage : .defaultMessage, isComplete: done, completion: .contentProcessed { sendErr in
                if sendErr != nil || done {
                    src.cancel()
                    dst.cancel()
                } else {
                    pump(src, dst)
                }
            })
        }
    }
}

private struct ParallelPackCheckpoint: Codable, Sendable {
    struct Segment: Codable, Sendable {
        var start: Int64
        var end: Int64
        var completed: Int64
    }
    var totalBytes: Int64
    var sha256: String
    var segments: [Segment]
}

private final class SafeRedirectDelegate: NSObject, URLSessionTaskDelegate, Sendable {
    let allowHTTP: Bool
    init(allowHTTP: Bool) { self.allowHTTP = allowHTTP }

    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        guard let scheme = request.url?.scheme?.lowercased(),
              scheme == "https" || (allowHTTP && scheme == "http") else {
            completionHandler(nil)
            return
        }
        completionHandler(request)
    }
}

private final class ChunkedFileStreamDelegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private let packID: Manifest.RuntimePackID
    private let partURL: URL
    private let total: Int64
    private let allowHTTP: Bool
    private let onProgress: @Sendable (Int64, Int64) -> Void

    private var existingSize: Int64
    private var hasher = SHA256()
    private var fileHandle: FileHandle?
    private var written: Int64 = 0
    private var lastReported: Int64 = 0
    private var lastReportTime = ContinuousClock.now
    private var pendingError: (any Error)?
    private var continuation: CheckedContinuation<(written: Int64, digest: String), any Error>?

    init(
        packID: Manifest.RuntimePackID,
        partURL: URL,
        existingSize: Int64,
        total: Int64,
        allowHTTP: Bool,
        onProgress: @escaping @Sendable (Int64, Int64) -> Void
    ) {
        self.packID = packID
        self.partURL = partURL
        self.existingSize = existingSize
        self.total = total
        self.allowHTTP = allowHTTP
        self.onProgress = onProgress
    }

    func setContinuation(_ cont: CheckedContinuation<(written: Int64, digest: String), any Error>) {
        lock.withLock { continuation = cont }
    }

    private func fail(_ error: any Error, task: URLSessionTask? = nil) {
        let cont: CheckedContinuation<(written: Int64, digest: String), any Error>? = lock.withLock {
            if pendingError == nil { pendingError = error }
            try? fileHandle?.close()
            fileHandle = nil
            let c = continuation
            continuation = nil
            return c
        }
        task?.cancel()
        cont?.resume(throwing: error)
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        guard let scheme = request.url?.scheme?.lowercased(),
              scheme == "https" || (allowHTTP && scheme == "http") else {
            completionHandler(nil)
            return
        }
        completionHandler(request)
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
    ) {
        do {
            let fm = FileManager.default
            var resumeOffset = lock.withLock { existingSize }
            if let http = response as? HTTPURLResponse {
                if http.statusCode == 200 {
                    try? fm.removeItem(at: partURL)
                    resumeOffset = 0
                } else if http.statusCode != 206 {
                    completionHandler(.cancel)
                    fail(Failure(.partMissing, "\(packID.rawValue): download server returned HTTP \(http.statusCode)"))
                    return
                }
            }
            var localHasher = SHA256()
            if resumeOffset > 0 {
                let rh = try FileHandle(forReadingFrom: partURL)
                defer { try? rh.close() }
                while let chunk = try rh.read(upToCount: 4 << 20), !chunk.isEmpty {
                    localHasher.update(data: chunk)
                }
            } else {
                fm.createFile(atPath: partURL.path, contents: nil, attributes: [.posixPermissions: 0o600])
            }
            let wh = try FileHandle(forWritingTo: partURL)
            try wh.seekToEnd()
            lock.withLock {
                existingSize = resumeOffset
                hasher = localHasher
                fileHandle = wh
                written = resumeOffset
                lastReported = resumeOffset
                lastReportTime = ContinuousClock.now
            }
            onProgress(resumeOffset, total)
            completionHandler(.allow)
        } catch {
            completionHandler(.cancel)
            fail(error)
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard !data.isEmpty else { return }
        let report: Int64? = lock.withLock {
            guard pendingError == nil, let wh = fileHandle else { return nil }
            do {
                hasher.update(data: data)
                try wh.write(contentsOf: data)
                written += Int64(data.count)
                let now = ContinuousClock.now
                if written - lastReported >= 256 * 1024 || now - lastReportTime >= .milliseconds(120) || written >= total {
                    lastReported = written
                    lastReportTime = now
                    return written
                }
                return nil
            } catch {
                pendingError = error
                try? fileHandle?.close()
                fileHandle = nil
                return nil
            }
        }
        if let err = lock.withLock({ pendingError }) {
            fail(err, task: dataTask)
            return
        }
        if let report { onProgress(report, total) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        let outcome: Result<(written: Int64, digest: String), any Error> = lock.withLock {
            let wh = fileHandle
            fileHandle = nil
            if let existingErr = pendingError {
                try? wh?.close()
                return .failure(existingErr)
            }
            if let error {
                try? wh?.close()
                if (error as? URLError)?.code == .cancelled {
                    return .failure(CancellationError())
                }
                return .failure(error)
            }
            do {
                if let wh {
                    try wh.synchronize()
                    try wh.close()
                }
                let digest = hasher.finalize().map { String(format: "%02x", $0) }.joined()
                return .success((written, digest))
            } catch {
                try? wh?.close()
                return .failure(error)
            }
        }
        let cont = lock.withLock { () -> CheckedContinuation<(written: Int64, digest: String), any Error>? in
            let c = continuation
            continuation = nil
            return c
        }
        switch outcome {
        case .success(let value):
            onProgress(value.written, total)
            cont?.resume(returning: value)
        case .failure(let err):
            cont?.resume(throwing: err)
        }
    }
}

private final class RangeSegmentDelegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private let fd: Int32
    private let reqStart: Int64
    private let segEnd: Int64
    private let totalBytes: Int64
    private let allowHTTP: Bool
    private let onChunkWritten: @Sendable (Int64) -> Void

    private var offset: Int64
    private var written: Int64 = 0
    private var expectedRemaining: Int64
    private var pendingError: (any Error)?
    private var continuation: CheckedContinuation<Void, any Error>?

    init(
        fd: Int32,
        reqStart: Int64,
        segEnd: Int64,
        totalBytes: Int64,
        allowHTTP: Bool,
        onChunkWritten: @escaping @Sendable (Int64) -> Void
    ) {
        self.fd = fd
        self.reqStart = reqStart
        self.segEnd = segEnd
        self.totalBytes = totalBytes
        self.allowHTTP = allowHTTP
        self.onChunkWritten = onChunkWritten
        self.offset = reqStart
        self.expectedRemaining = segEnd - reqStart + 1
    }

    func setContinuation(_ cont: CheckedContinuation<Void, any Error>) {
        lock.withLock { continuation = cont }
    }

    private func fail(_ error: any Error, task: URLSessionTask? = nil) {
        let cont: CheckedContinuation<Void, any Error>? = lock.withLock {
            if pendingError == nil { pendingError = error }
            let c = continuation
            continuation = nil
            return c
        }
        task?.cancel()
        cont?.resume(throwing: error)
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        guard let scheme = request.url?.scheme?.lowercased(),
              scheme == "https" || (allowHTTP && scheme == "http") else {
            completionHandler(nil)
            return
        }
        completionHandler(request)
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
    ) {
        guard let http = response as? HTTPURLResponse else {
            completionHandler(.cancel)
            fail(Failure(.partMissing, "range download received non-HTTP response"))
            return
        }
        guard http.statusCode == 206 else {
            completionHandler(.cancel)
            fail(Failure(.partMissing, "expected HTTP 206 for range \(reqStart)-\(segEnd), got HTTP \(http.statusCode)"))
            return
        }
        let contentRange = http.value(forHTTPHeaderField: "Content-Range") ?? ""
        guard let parsed = RuntimePackManager.parseContentRange(contentRange),
              parsed == (reqStart, segEnd, totalBytes) else {
            completionHandler(.cancel)
            fail(Failure(.partMissing, "mismatched Content-Range '\(contentRange)' for \(reqStart)-\(segEnd)/\(totalBytes)"))
            return
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard !data.isEmpty else { return }
        let result: Result<Int64, any Error> = lock.withLock {
            guard pendingError == nil else { return .failure(pendingError!) }
            let count = Int64(data.count)
            guard written + count <= expectedRemaining else {
                let err = Failure(.partChanged, "range segment overflow")
                pendingError = err
                return .failure(err)
            }
            let writeOffset = offset
            let writeErr: (any Error)? = data.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return nil }
                var done = 0
                while done < raw.count {
                    let n = Darwin.pwrite(fd, base.advanced(by: done), raw.count - done, off_t(writeOffset) + off_t(done))
                    if n < 0 {
                        if errno == EINTR { continue }
                        return POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                    }
                    if n == 0 { return POSIXError(.EIO) }
                    done += n
                }
                return nil
            }
            if let writeErr {
                pendingError = writeErr
                return .failure(writeErr)
            }
            offset += count
            written += count
            return .success(count)
        }
        switch result {
        case .success(let count):
            onChunkWritten(count)
        case .failure(let err):
            fail(err, task: dataTask)
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        let outcome: Result<Void, any Error> = lock.withLock {
            if let existingErr = pendingError { return .failure(existingErr) }
            if let error {
                if (error as? URLError)?.code == .cancelled { return .failure(CancellationError()) }
                return .failure(error)
            }
            guard written == expectedRemaining else {
                return .failure(Failure(.partMissing, "truncated range segment: \(written)/\(expectedRemaining)"))
            }
            return .success(())
        }
        let cont = lock.withLock { () -> CheckedContinuation<Void, any Error>? in
            let c = continuation
            continuation = nil
            return c
        }
        switch outcome {
        case .success: cont?.resume()
        case .failure(let err): cont?.resume(throwing: err)
        }
    }
}

@MainActor @Observable
public final class RuntimePackManager {
    public enum PackState: Sendable, Equatable {
        case bundled, installed(bytesOnDisk: Int64), stalePin(bytesOnDisk: Int64), notInstalled, queued, downloading(bytesDone: Int64, totalBytes: Int64), extracting, failed(String)
        public var isReady: Bool { switch self { case .bundled, .installed: true; default: false } }
        public var isBusy: Bool { switch self { case .queued, .downloading, .extracting: true; default: false } }
    }

    public nonisolated static let defaultParallelThresholdBytes: Int64 = 16 * 1024 * 1024
    public nonisolated static let defaultParallelStreams = 4
    private static let speedWindow = Duration.seconds(5)
    private static let minSpeedSampleSpan = Duration.milliseconds(450)
    private nonisolated static let downloadUserAgent = "curl/8.7.1"

    public let manifest: Manifest
    public let layout: Layout
    public private(set) var states: [Manifest.RuntimePackID: PackState] = [:]
    public private(set) var transferSpeeds: [Manifest.RuntimePackID: Double] = [:]

    @ObservationIgnored public var fundsTransportProvider: (@MainActor @Sendable (Manifest.RuntimePackID) async throws -> PackDownloadTransport)?
    @ObservationIgnored var parallelThresholdBytes: Int64 = RuntimePackManager.defaultParallelThresholdBytes
    @ObservationIgnored var parallelStreams: Int = RuntimePackManager.defaultParallelStreams

    @ObservationIgnored private var inflight: [Manifest.RuntimePackID: (task: Task<Void, any Error>, prior: PackState)] = [:]
    @ObservationIgnored private var pendingQueue: [(id: Manifest.RuntimePackID, transport: PackDownloadTransport?, prior: PackState)] = []
    @ObservationIgnored private var queueRunner: Task<Void, Never>?
    @ObservationIgnored private var versions: [Manifest.RuntimePackID: UUID] = [:]
    @ObservationIgnored private var speedSamples: [Manifest.RuntimePackID: [(at: ContinuousClock.Instant, bytes: Int64)]] = [:]
    @ObservationIgnored private let session: URLSession
    @ObservationIgnored private let injectedSession: Bool
    @ObservationIgnored private let logger = Logger(subsystem: "sh.regents.cloak.app", category: "runtime-packs")

    public init(
        manifest: Manifest,
        layout: Layout,
        session: URLSession? = nil,
        fundsTransportProvider: (@MainActor @Sendable (Manifest.RuntimePackID) async throws -> PackDownloadTransport)? = nil
    ) {
        self.manifest = manifest
        self.layout = layout
        self.fundsTransportProvider = fundsTransportProvider
        if let session {
            self.session = session
            self.injectedSession = true
        } else {
            let cfg = URLSessionConfiguration.ephemeral
            cfg.waitsForConnectivity = false
            cfg.timeoutIntervalForRequest = 45
            cfg.timeoutIntervalForResource = 3600
            cfg.httpMaximumConnectionsPerHost = 8
            self.session = URLSession(configuration: cfg)
            self.injectedSession = false
        }
        refresh()
    }

    public nonisolated static func proxyDictionary(for transport: PackDownloadTransport) -> [AnyHashable: Any]? {
        switch transport {
        case .torSocks5(let host, let port): ["SOCKSEnable": 1, "SOCKSProxy": host, "SOCKSPort": Int(port), "HTTPEnable": 0, "HTTPSEnable": 0]
        case .torHTTPConnectProxy(let host, let port): ["HTTPSEnable": 1, "HTTPSProxy": host, "HTTPSPort": Int(port), "HTTPEnable": 0, "SOCKSEnable": 0]
        case .direct, .offline, .torRequiredUnavailable, .torUnixSocket: nil
        }
    }

    public nonisolated static func makeSession(for transport: PackDownloadTransport, protocolClasses: [AnyClass]? = nil) throws(Failure) -> (session: URLSession, cleanup: @Sendable () -> Void) {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.waitsForConnectivity = false
        cfg.timeoutIntervalForRequest = 45
        cfg.timeoutIntervalForResource = 3600
        cfg.httpMaximumConnectionsPerHost = 8
        if let protocolClasses { cfg.protocolClasses = protocolClasses }
        switch transport {
        case .offline: throw Failure(.partMissing, "Local only blocks runtime pack downloads. Saved data remains available offline.")
        case .torRequiredUnavailable(let reason): throw Failure(.partMissing, reason)
        case .torSocks5, .torHTTPConnectProxy:
            cfg.connectionProxyDictionary = proxyDictionary(for: transport)
            let s = URLSession(configuration: cfg)
            return (s, { s.finishTasksAndInvalidate() })
        case .torUnixSocket(let path):
            let relay = try LoopbackUnixRelay(unixSocketPath: path)
            cfg.connectionProxyDictionary = proxyDictionary(for: .torSocks5(host: "127.0.0.1", port: relay.port))
            let s = URLSession(configuration: cfg)
            return (s, { s.finishTasksAndInvalidate(); relay.stop() })
        case .direct:
            let s = URLSession(configuration: cfg)
            return (s, { s.finishTasksAndInvalidate() })
        }
    }

    public nonisolated static func makeSessionAsync(for transport: PackDownloadTransport, protocolClasses: [AnyClass]? = nil) async throws(Failure) -> (session: URLSession, cleanup: @Sendable () -> Void) {
        if case .torUnixSocket(let path) = transport {
            let relay = try await LoopbackUnixRelay.startAsync(unixSocketPath: path)
            let built = try makeSession(for: .torSocks5(host: "127.0.0.1", port: relay.port), protocolClasses: protocolClasses)
            return (built.session, { built.cleanup(); relay.stop() })
        }
        return try makeSession(for: transport, protocolClasses: protocolClasses)
    }

    public func state(for id: Manifest.RuntimePackID) -> PackState { states[id] ?? computeLocalState(for: id) }

    public func bytesPerSecond(for id: Manifest.RuntimePackID) -> Double? {
        guard case .downloading = state(for: id) else { return nil }
        return transferSpeeds[id]
    }

    public func secondsLeft(for id: Manifest.RuntimePackID) -> Double? {
        guard case .downloading(let done, let total) = state(for: id),
              total > 0, done < total,
              let speed = transferSpeeds[id], speed > 0 else { return nil }
        return Double(total - done) / speed
    }

    public var activeDownload: (pack: Manifest.RuntimePack, state: PackState)? {
        for pack in manifest.runtimePacks {
            let st = state(for: pack.id)
            if case .downloading = st { return (pack, st) }
            if case .extracting = st { return (pack, st) }
        }
        for pack in manifest.runtimePacks {
            let st = state(for: pack.id)
            if st.isBusy { return (pack, st) }
        }
        return nil
    }

    public func refresh() {
        for pack in manifest.runtimePacks where !(states[pack.id]?.isBusy == true) {
            let local = computeLocalState(for: pack.id)
            if case .stalePin = states[pack.id], case .installed = local { continue }
            states[pack.id] = local
        }
    }

    public func refreshAsync() { Task { [weak self] in await self?.refreshVerified() } }

    func refreshVerified() async {
        for pack in manifest.runtimePacks where states[pack.id]?.isBusy != true {
            let id = pack.id, version = versions[id]
            let st = await Task.detached(priority: .utility) { [manifest, layout] in
                let local = Self.inspectLocalState(pack: pack, manifest: manifest, layout: layout)
                if case .installed(let bytes) = local, !(await Self.allPinsVerified(pack.parts.compactMap { manifest.pin(for: $0) }, layout: layout)) {
                    return PackState.stalePin(bytesOnDisk: bytes)
                }
                return local
            }.value
            if version != versions[id] { continue }
            if case .failed = states[id], !st.isReady { continue }
            states[id] = st
        }
    }

    public func startDownload(_ id: Manifest.RuntimePackID, transport: PackDownloadTransport? = nil) {
        if let pack = manifest.pack(id), !state(for: id).isReady, !state(for: id).isBusy {
            _ = launchInstallTask(pack, explicitTransport: transport)
        }
    }

    /// Queues multiple runtime packs to download and install sequentially so packs don't compete for bandwidth or disk I/O.
    public func startDownloads(_ ids: [Manifest.RuntimePackID], transport: PackDownloadTransport? = nil) {
        var added = false
        for id in ids {
            guard manifest.pack(id) != nil, !state(for: id).isReady, !state(for: id).isBusy else { continue }
            guard !pendingQueue.contains(where: { $0.id == id }) else { continue }
            let prior = priorState(for: id)
            states[id] = .queued
            pendingQueue.append((id: id, transport: transport, prior: prior))
            added = true
        }
        if added { drainQueueIfNeeded() }
    }

    public func ensureInstalled(_ id: Manifest.RuntimePackID, transport: PackDownloadTransport? = nil) async throws(Failure) {
        if let idx = pendingQueue.firstIndex(where: { $0.id == id }), let pack = manifest.pack(id) {
            let entry = pendingQueue.remove(at: idx)
            let task = launchInstallTask(pack, explicitTransport: transport ?? entry.transport, priorOverride: entry.prior)
            do { try await task.value }
            catch let f as Failure { throw f }
            catch is CancellationError { throw Failure(.partMissing, "\(id.rawValue): runtime download cancelled") }
            catch { throw Failure(.partMissing, "\(id.rawValue): \(error.localizedDescription)") }
            return
        }
        let pins = pinsForPack(id), version = versions[id]
        let verified = !pins.isEmpty && states[id]?.isBusy != true ? await Self.allPinsVerified(pins, layout: layout) : false
        let task: Task<Void, any Error>
        if let active = inflight[id]?.task, !active.isCancelled { task = active }
        else if Task.isCancelled || version != versions[id] { throw Failure(.partMissing, "\(id.rawValue): runtime check interrupted. Try again.") }
        else if verified { states[id] = computeLocalState(for: id); return }
        else if let pack = manifest.pack(id) { task = launchInstallTask(pack, explicitTransport: transport) }
        else { throw Failure(.partMissing, "\(id.rawValue): runtime pack is not configured in manifest and its files are missing") }
        do { try await task.value }
        catch let f as Failure { throw f }
        catch is CancellationError { throw Failure(.partMissing, "\(id.rawValue): runtime download cancelled") }
        catch { throw Failure(.partMissing, "\(id.rawValue): \(error.localizedDescription)") }
    }

    public func cancel(_ id: Manifest.RuntimePackID) {
        if let idx = pendingQueue.firstIndex(where: { $0.id == id }) {
            let entry = pendingQueue.remove(at: idx)
            states[id] = entry.prior
            clearSpeed(for: id)
            return
        }
        if let active = inflight[id], !active.task.isCancelled {
            active.task.cancel()
            states[id] = active.prior
            clearSpeed(for: id)
        }
    }

    public func cancelAll() {
        let queued = pendingQueue
        pendingQueue.removeAll()
        for entry in queued {
            states[entry.id] = entry.prior
            clearSpeed(for: entry.id)
        }
        for id in Array(inflight.keys) { cancel(id) }
    }

    public func remove(_ id: Manifest.RuntimePackID) {
        cancel(id)
        versions[id] = UUID()
        let part = partialArchiveURL(for: id)
        try? FileManager.default.removeItem(at: part)
        try? FileManager.default.removeItem(at: Self.checkpointURL(for: part))
        let pins = pinsForPack(id)
        guard manifest.pack(id) != nil, !pins.allSatisfy({ layout.isBundled($0) }) else { return }
        if id.isDirectoryPack {
            try? FileManager.default.removeItem(at: layout.runtimePacksRoot.appending(path: id.rawValue))
        } else {
            for pin in pins { try? FileManager.default.removeItem(at: layout.installedRuntimeURL(pin)) }
        }
        if id == .vmlx {
            try? FileManager.default.removeItem(at: layout.vmlxWorker)
            try? FileManager.default.removeItem(at: layout.vmlxMetallib.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent())
        }
        states[id] = computeLocalState(for: id)
        logger.notice("removed on-demand runtime pack \(id.rawValue, privacy: .public)")
    }

    private func priorState(for id: Manifest.RuntimePackID) -> PackState {
        if case .installed(let bytes) = states[id] { return .stalePin(bytesOnDisk: bytes) }
        return state(for: id)
    }

    private func drainQueueIfNeeded() {
        guard queueRunner == nil else { return }
        queueRunner = Task { @MainActor [weak self] in
            defer { self?.queueRunner = nil }
            while let self, !self.pendingQueue.isEmpty {
                let next = self.pendingQueue.removeFirst()
                guard self.states[next.id] == .queued, let pack = self.manifest.pack(next.id) else { continue }
                let task = self.launchInstallTask(pack, explicitTransport: next.transport, priorOverride: next.prior)
                _ = await task.result
            }
        }
    }

    private func recordProgress(for id: Manifest.RuntimePackID, token: UUID, done: Int64, total: Int64) {
        guard versions[id] == token, case .downloading(let current, _) = states[id], done >= current else { return }
        states[id] = .downloading(bytesDone: done, totalBytes: total)
        let now = ContinuousClock.now
        var samples = speedSamples[id] ?? []
        if let last = samples.last, done < last.bytes { samples.removeAll(keepingCapacity: true) }
        samples.append((now, done))
        samples.removeAll { now - $0.at > Self.speedWindow }
        speedSamples[id] = samples
        if let first = samples.first, now - first.at >= Self.minSpeedSampleSpan {
            let elapsed = (now - first.at) / .seconds(1)
            let delta = done - first.bytes
            if elapsed > 0, delta >= 0 {
                transferSpeeds[id] = Double(delta) / elapsed
            }
        }
    }

    private func clearSpeed(for id: Manifest.RuntimePackID) {
        speedSamples.removeValue(forKey: id)
        transferSpeeds.removeValue(forKey: id)
    }

    private func pinsForPack(_ id: Manifest.RuntimePackID) -> [Manifest.Pin] {
        let fallback: [Manifest.Part] = switch id {
        case .vmlx: [.vmlxWorker, .vmlxMetallib]
        case .linuxVM: [.kernel, .initrd]
        case .privacyPoolsV2: [.privacyPoolsNode, .privacyPoolsWorker]
        case .zcash: [.zcashWallet]
        case .orbioIncognito: [.orbioNode, .orbioWorker]
        }
        return (manifest.pack(id)?.parts ?? fallback).compactMap { manifest.pin(for: $0) }
    }

    private func computeLocalState(for id: Manifest.RuntimePackID) -> PackState {
        if let pack = manifest.pack(id) { return Self.inspectLocalState(pack: pack, manifest: manifest, layout: layout) }
        let pins = pinsForPack(id)
        return (!pins.isEmpty && pins.allSatisfy { layout.isBundled($0) }) ? .bundled : .notInstalled
    }

    private nonisolated static func inspectLocalState(pack: Manifest.RuntimePack, manifest: Manifest, layout: Layout) -> PackState {
        let pins = pack.parts.compactMap { manifest.pin(for: $0) }
        guard !pins.isEmpty else { return .notInstalled }
        if pins.allSatisfy({ layout.isBundled($0) }) { return .bundled }
        var total: Int64 = 0
        for pin in pins {
            guard let attrs = try? FileManager.default.attributesOfItem(atPath: layout.installedRuntimeURL(pin).path),
                  attrs[.type] as? FileAttributeType == .typeRegular,
                  let sz = attrs[.size] as? NSNumber else { return .notInstalled }
            total += sz.int64Value
        }
        return .installed(bytesOnDisk: pack.id.isDirectoryPack ? max(total, directoryBytes(layout.runtimePacksRoot.appending(path: pack.id.rawValue))) : total)
    }

    private nonisolated static func directoryBytes(_ dir: URL) -> Int64 {
        guard let it = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey]) else { return 0 }
        var sum: Int64 = 0
        for case let url as URL in it {
            if let v = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]), v.isRegularFile == true {
                sum += Int64(v.fileSize ?? 0)
            }
        }
        return sum
    }

    private func partialArchiveURL(for id: Manifest.RuntimePackID) -> URL { layout.runtimes.appending(path: ".\(id.rawValue).tar.gz.part") }
    private nonisolated static func checkpointURL(for partURL: URL) -> URL { URL(fileURLWithPath: partURL.path + ".json") }

    private func launchInstallTask(
        _ pack: Manifest.RuntimePack,
        explicitTransport: PackDownloadTransport?,
        priorOverride: PackState? = nil
    ) -> Task<Void, any Error> {
        let id = pack.id, token = UUID(), previous = inflight[id]?.task, partURL = partialArchiveURL(for: id)
        let pins = pinsForPack(id)
        let prior = priorOverride ?? priorState(for: id)
        let threshold = parallelThresholdBytes
        let streams = max(1, parallelStreams)
        versions[id] = token
        clearSpeed(for: id)
        states[id] = .downloading(bytesDone: 0, totalBytes: Int64(pack.archiveSize))
        let task = Task<Void, any Error> { [self] in
            // A cancelled writer must release the shared partial archive before retry.
            _ = await previous?.result
            defer {
                if Task.isCancelled {
                    try? FileManager.default.removeItem(at: partURL)
                    try? FileManager.default.removeItem(at: Self.checkpointURL(for: partURL))
                }
                if versions[id] == token {
                    inflight[id] = nil
                    clearSpeed(for: id)
                }
            }
            do {
                try Task.checkCancellation()
                guard pins.count == pack.parts.count else { throw Failure(.partMissing, "\(id.rawValue): manifest missing one or more part pins") }
                let resolvedTransport: PackDownloadTransport?
                if let explicitTransport { resolvedTransport = explicitTransport }
                else if id.isFundsPack, let provider = self.fundsTransportProvider { resolvedTransport = try await provider(id) }
                else if id == .zcash, !self.injectedSession {
                    throw Failure(.partMissing, "Zcash runtime pack requires an active funds transport policy (Tor or explicit Direct opt-in); refusing clearnet download.")
                } else { resolvedTransport = nil }
                let dlSession: URLSession
                let cleanup: @Sendable () -> Void
                if let resolvedTransport {
                    let built = try await Self.makeSessionAsync(
                        for: resolvedTransport,
                        protocolClasses: self.injectedSession ? self.session.configuration.protocolClasses : nil
                    )
                    dlSession = built.session
                    cleanup = built.cleanup
                } else {
                    dlSession = self.session
                    cleanup = {}
                }
                defer { cleanup() }
                try Task.checkCancellation()
                let allowParallel = resolvedTransport == nil || resolvedTransport == .direct
                try await Self.downloadAndVerifyArchive(
                    pack: pack,
                    partURL: partURL,
                    session: dlSession,
                    allowParallel: allowParallel,
                    parallelThreshold: threshold,
                    parallelStreams: streams
                ) { [weak self] done, total in
                    Task { @MainActor in self?.recordProgress(for: id, token: token, done: done, total: total) }
                }
                try Task.checkCancellation()
                guard versions[id] == token else { throw CancellationError() }
                clearSpeed(for: id)
                states[id] = .extracting
                let staging = layout.runtimes.appending(path: ".staging-\(token)")
                var keepBackup = false
                defer { if !keepBackup { Task.detached(priority: .utility) { try? FileManager.default.removeItem(at: staging) } } }
                let bytes = try await Self.extract(pack: pack, pins: pins, archiveURL: partURL, staging: staging)
                // No suspension between the last cancellable point, publication and Installed.
                try Task.checkCancellation()
                guard versions[id] == token else { throw CancellationError() }
                try publish(pack, pins: pins, staging: staging, keepBackup: &keepBackup)
                states[id] = .installed(bytesOnDisk: bytes)
                try? FileManager.default.removeItem(at: partURL)
                try? FileManager.default.removeItem(at: Self.checkpointURL(for: partURL))
                logger.notice("installed verified runtime pack \(id.rawValue, privacy: .public) (\(bytes) bytes)")
            } catch {
                try Task.checkCancellation()
                let failure = error as? Failure ?? Failure(.partMissing, "\(id.rawValue): \(error.localizedDescription)")
                if versions[id] == token {
                    clearSpeed(for: id)
                    states[id] = .failed(failure.detail)
                }
                logger.error("runtime pack \(id.rawValue, privacy: .public) failed: \(failure.detail, privacy: .public)")
                throw failure
            }
        }
        inflight[id] = (task, prior)
        return task
    }

    @concurrent private static func allPinsVerified(_ pins: [Manifest.Pin], layout: Layout) async -> Bool {
        for pin in pins {
            guard (try? await Checks.sha256(layout.url(pin))) == pin.sha256 else { return false }
        }
        return true
    }

    nonisolated static func parseContentRange(_ header: String) -> (Int64, Int64, Int64)? {
        let trimmed = header.trimmingCharacters(in: .whitespaces)
        guard trimmed.lowercased().hasPrefix("bytes ") else { return nil }
        let rest = trimmed.dropFirst(6)
        let slashParts = rest.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: false)
        guard slashParts.count == 2, let total = Int64(slashParts[1]) else { return nil }
        let dashParts = slashParts[0].split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        guard dashParts.count == 2, let start = Int64(dashParts[0]), let end = Int64(dashParts[1]) else { return nil }
        return (start, end, total)
    }

    private nonisolated static func isValidCheckpoint(_ ckpt: ParallelPackCheckpoint, expectedTotal: Int64, expectedSHA256: String) -> Bool {
        guard ckpt.totalBytes == expectedTotal, expectedTotal > 0, !ckpt.segments.isEmpty,
              ckpt.sha256.caseInsensitiveCompare(expectedSHA256) == .orderedSame else { return false }
        var expectedPos: Int64 = 0
        for s in ckpt.segments {
            guard s.start == expectedPos, s.start <= s.end, s.end < expectedTotal,
                  s.completed >= 0, s.completed <= (s.end - s.start + 1) else { return false }
            expectedPos = s.end + 1
        }
        return expectedPos == expectedTotal
    }

    private nonisolated static func loadOrInitCheckpoint(partURL: URL, ckptURL: URL, total: Int64, sha256: String, streams: Int) throws -> ParallelPackCheckpoint {
        let fm = FileManager.default
        if fm.fileExists(atPath: partURL.path),
           let size = (try? fm.attributesOfItem(atPath: partURL.path)[.size] as? NSNumber)?.int64Value,
           size == total,
           let data = try? Data(contentsOf: ckptURL),
           let existing = try? JSONDecoder().decode(ParallelPackCheckpoint.self, from: data),
           isValidCheckpoint(existing, expectedTotal: total, expectedSHA256: sha256) {
            return existing
        }
        try? fm.removeItem(at: partURL)
        try? fm.removeItem(at: ckptURL)
        fm.createFile(atPath: partURL.path, contents: nil, attributes: [.posixPermissions: 0o600])
        let fd = Darwin.open(partURL.path, O_RDWR)
        guard fd >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        defer { Darwin.close(fd) }
        guard Darwin.ftruncate(fd, off_t(total)) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        let n = Int64(max(1, min(streams, Int(min(total, Int64(Int.max))))))
        let step = (total + n - 1) / n
        var segments: [ParallelPackCheckpoint.Segment] = []
        segments.reserveCapacity(Int(n))
        var pos: Int64 = 0
        while pos < total {
            let end = min(pos + step - 1, total - 1)
            segments.append(.init(start: pos, end: end, completed: 0))
            pos = end + 1
        }
        let ckpt = ParallelPackCheckpoint(totalBytes: total, sha256: sha256.lowercased(), segments: segments)
        saveCheckpoint(ckpt, to: ckptURL)
        return ckpt
    }

    private nonisolated static func saveCheckpoint(_ ckpt: ParallelPackCheckpoint, to ckptURL: URL) {
        guard let data = try? JSONEncoder().encode(ckpt) else { return }
        let tmp = URL(fileURLWithPath: ckptURL.path + ".tmp-\(UUID().uuidString)")
        FileManager.default.createFile(atPath: tmp.path, contents: data, attributes: [.posixPermissions: 0o600])
        _ = renamex_np(tmp.path, ckptURL.path, 0)
        try? FileManager.default.removeItem(at: tmp)
    }

    @concurrent private static func probeRangeSupport(url: URL, expectedSize: Int64, session: URLSession) async -> URL? {
        let allowHTTP = url.scheme?.lowercased() == "http"
        let delegate = SafeRedirectDelegate(allowHTTP: allowHTTP)
        let probeSession = URLSession(configuration: session.configuration, delegate: delegate, delegateQueue: nil)
        defer { probeSession.finishTasksAndInvalidate() }
        var req = URLRequest(url: url)
        req.httpMethod = "HEAD"
        req.setValue(downloadUserAgent, forHTTPHeaderField: "User-Agent")
        req.timeoutInterval = 15
        guard let (_, resp) = try? await probeSession.data(for: req),
              let http = resp as? HTTPURLResponse,
              (200...299).contains(http.statusCode) else { return nil }
        let acceptRanges = http.value(forHTTPHeaderField: "Accept-Ranges") ?? ""
        let contentLength = http.value(forHTTPHeaderField: "Content-Length").flatMap(Int64.init)
        guard acceptRanges.caseInsensitiveCompare("bytes") == .orderedSame,
              contentLength == expectedSize else { return nil }
        let resolved = http.url ?? url
        guard let scheme = resolved.scheme?.lowercased(),
              scheme == "https" || (allowHTTP && scheme == "http") else { return nil }
        return resolved
    }

    @concurrent private static func downloadAndVerifyArchive(
        pack: Manifest.RuntimePack,
        partURL: URL,
        session: URLSession,
        allowParallel: Bool,
        parallelThreshold: Int64,
        parallelStreams: Int,
        onProgress: @escaping @Sendable (Int64, Int64) -> Void
    ) async throws {
        let fm = FileManager.default
        let total = Int64(pack.archiveSize)
        let ckptURL = checkpointURL(for: partURL)
        try fm.createDirectory(at: partURL.deletingLastPathComponent(), withIntermediateDirectories: true)

        var existingSize = ((try? fm.attributesOfItem(atPath: partURL.path)[.size] as? NSNumber)?.int64Value) ?? 0
        if existingSize > total {
            try? fm.removeItem(at: partURL)
            try? fm.removeItem(at: ckptURL)
            existingSize = 0
        }
        let hasParallelCheckpoint = fm.fileExists(atPath: ckptURL.path)
        if existingSize == total, existingSize > 0, !hasParallelCheckpoint {
            if (try? await Checks.sha256(partURL)) == pack.archiveSHA256 {
                onProgress(existingSize, total)
                return
            }
            try? fm.removeItem(at: partURL)
            existingSize = 0
        }

        let legacySinglePart = existingSize > 0 && !hasParallelCheckpoint
        if allowParallel, parallelStreams > 1, total >= parallelThreshold, !legacySinglePart,
           let resolvedURL = await probeRangeSupport(url: pack.archiveURL, expectedSize: total, session: session) {
            try await downloadParallelRanges(
                pack: pack,
                resolvedURL: resolvedURL,
                partURL: partURL,
                ckptURL: ckptURL,
                total: total,
                streams: parallelStreams,
                session: session,
                onProgress: onProgress
            )
            return
        }

        if hasParallelCheckpoint {
            try? fm.removeItem(at: ckptURL)
            try? fm.removeItem(at: partURL)
            existingSize = 0
        }
        try await downloadSingleChunkedStream(
            pack: pack,
            partURL: partURL,
            existingSize: existingSize,
            total: total,
            session: session,
            onProgress: onProgress
        )
    }

    @concurrent private static func downloadSingleChunkedStream(
        pack: Manifest.RuntimePack,
        partURL: URL,
        existingSize: Int64,
        total: Int64,
        session: URLSession,
        onProgress: @escaping @Sendable (Int64, Int64) -> Void
    ) async throws {
        let allowHTTP = pack.archiveURL.scheme?.lowercased() == "http"
        var req = URLRequest(url: pack.archiveURL)
        req.setValue(downloadUserAgent, forHTTPHeaderField: "User-Agent")
        if existingSize > 0 { req.setValue("bytes=\(existingSize)-", forHTTPHeaderField: "Range") }

        let delegate = ChunkedFileStreamDelegate(
            packID: pack.id,
            partURL: partURL,
            existingSize: existingSize,
            total: total,
            allowHTTP: allowHTTP,
            onProgress: onProgress
        )
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        queue.qualityOfService = .userInitiated
        let workerSession = URLSession(configuration: session.configuration, delegate: delegate, delegateQueue: queue)
        defer { workerSession.finishTasksAndInvalidate() }

        let dataTask = workerSession.dataTask(with: req)
        let result: (written: Int64, digest: String) = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                delegate.setContinuation(cont)
                dataTask.resume()
            }
        } onCancel: {
            dataTask.cancel()
        }

        guard result.written == total, result.digest == pack.archiveSHA256 else {
            try? FileManager.default.removeItem(at: partURL)
            throw Failure(
                .partChanged,
                "\(pack.id.rawValue): archive verification failed (expected \(pack.archiveSize) bytes / \(pack.archiveSHA256.prefix(12)), got \(result.written) bytes / \(result.digest.prefix(12)))"
            )
        }
    }

    @concurrent private static func downloadParallelRanges(
        pack: Manifest.RuntimePack,
        resolvedURL: URL,
        partURL: URL,
        ckptURL: URL,
        total: Int64,
        streams: Int,
        session: URLSession,
        onProgress: @escaping @Sendable (Int64, Int64) -> Void
    ) async throws {
        let ckpt = try loadOrInitCheckpoint(partURL: partURL, ckptURL: ckptURL, total: total, sha256: pack.archiveSHA256, streams: streams)
        let fd = Darwin.open(partURL.path, O_RDWR)
        guard fd >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        defer { Darwin.close(fd) }

        let initialCompleted = ckpt.segments.map(\.completed)
        let initialTotal = initialCompleted.reduce(0, +)
        onProgress(initialTotal, total)

        struct ProgressState: Sendable {
            var segCompleted: [Int64]
            var totalDone: Int64
            var lastReported: Int64
            var lastReportTime: ContinuousClock.Instant
            var lastCheckpointTime: ContinuousClock.Instant
        }
        let stateBox = OSAllocatedUnfairLock(initialState: ProgressState(
            segCompleted: initialCompleted,
            totalDone: initialTotal,
            lastReported: initialTotal,
            lastReportTime: ContinuousClock.now,
            lastCheckpointTime: ContinuousClock.now
        ))
        let allowHTTP = pack.archiveURL.scheme?.lowercased() == "http"
        let baseConfig = session.configuration

        let flushCheckpoint: @Sendable () -> Void = {
            let snapshot = stateBox.withLock { $0.segCompleted }
            var updated = ckpt
            for i in updated.segments.indices where i < snapshot.count {
                updated.segments[i].completed = snapshot[i]
            }
            saveCheckpoint(updated, to: ckptURL)
        }

        do {
            try await withThrowingTaskGroup(of: Void.self) { group in
                for (index, seg) in ckpt.segments.enumerated() {
                    let segLength = seg.end - seg.start + 1
                    if seg.completed >= segLength { continue }
                    let reqStart = seg.start + seg.completed
                    let segEnd = seg.end
                    group.addTask {
                        var req = URLRequest(url: resolvedURL)
                        req.setValue(downloadUserAgent, forHTTPHeaderField: "User-Agent")
                        req.setValue("bytes=\(reqStart)-\(segEnd)", forHTTPHeaderField: "Range")

                        let segDelegate = RangeSegmentDelegate(
                            fd: fd,
                            reqStart: reqStart,
                            segEnd: segEnd,
                            totalBytes: total,
                            allowHTTP: allowHTTP
                        ) { chunkBytes in
                            let action: (report: Int64?, saveCkpt: [Int64]?) = stateBox.withLock { st in
                                st.segCompleted[index] += chunkBytes
                                st.totalDone += chunkBytes
                                let now = ContinuousClock.now
                                var report: Int64?
                                if st.totalDone - st.lastReported >= 256 * 1024
                                    || now - st.lastReportTime >= .milliseconds(120)
                                    || st.totalDone >= total {
                                    st.lastReported = st.totalDone
                                    st.lastReportTime = now
                                    report = st.totalDone
                                }
                                var saveSnap: [Int64]?
                                if now - st.lastCheckpointTime >= .seconds(2) {
                                    st.lastCheckpointTime = now
                                    saveSnap = st.segCompleted
                                }
                                return (report, saveSnap)
                            }
                            if let report = action.report { onProgress(report, total) }
                            if let snap = action.saveCkpt {
                                var updated = ckpt
                                for i in updated.segments.indices where i < snap.count {
                                    updated.segments[i].completed = snap[i]
                                }
                                saveCheckpoint(updated, to: ckptURL)
                            }
                        }
                        let queue = OperationQueue()
                        queue.maxConcurrentOperationCount = 1
                        queue.qualityOfService = .userInitiated
                        let segSession = URLSession(configuration: baseConfig, delegate: segDelegate, delegateQueue: queue)
                        defer { segSession.finishTasksAndInvalidate() }
                        let task = segSession.dataTask(with: req)
                        try await withTaskCancellationHandler {
                            try await withCheckedThrowingContinuation { cont in
                                segDelegate.setContinuation(cont)
                                task.resume()
                            }
                        } onCancel: {
                            task.cancel()
                        }
                    }
                }
                do {
                    try await group.waitForAll()
                } catch {
                    group.cancelAll()
                    throw error
                }
            }
        } catch {
            flushCheckpoint()
            throw error
        }

        flushCheckpoint()
        guard Darwin.fsync(fd) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        let finalDone = stateBox.withLock { $0.totalDone }
        onProgress(finalDone, total)
        let digest = try await Checks.sha256(partURL)
        guard finalDone == total, digest == pack.archiveSHA256 else {
            try? FileManager.default.removeItem(at: partURL)
            try? FileManager.default.removeItem(at: ckptURL)
            throw Failure(
                .partChanged,
                "\(pack.id.rawValue): archive verification failed (expected \(pack.archiveSize) bytes / \(pack.archiveSHA256.prefix(12)), got \(finalDone) bytes / \(digest.prefix(12)))"
            )
        }
        try? FileManager.default.removeItem(at: ckptURL)
    }

    /// Parses one line of `LC_ALL=C /usr/bin/tar --numeric-owner -tvzf` output into `(typeChar, entryPath)`.
    /// Returns `nil` if the header cannot be parsed unambiguously (fail-closed).
    nonisolated static func parseTarVerboseEntry(_ line: Substring) -> (typeChar: Character, path: String)? {
        guard let ch = line.first else { return nil }
        guard ch == "-" || ch == "d" else { return (ch, "") }
        var idx = line.startIndex
        for _ in 0..<8 {
            while idx < line.endIndex && (line[idx] == " " || line[idx] == "\t") {
                idx = line.index(after: idx)
            }
            guard idx < line.endIndex else { return nil }
            while idx < line.endIndex && line[idx] != " " && line[idx] != "\t" {
                idx = line.index(after: idx)
            }
        }
        guard idx < line.endIndex && line[idx] == " " else { return nil }
        idx = line.index(after: idx)
        guard idx < line.endIndex else { return nil }
        return (ch, String(line[idx...]))
    }

    @concurrent private static func extract(pack: Manifest.RuntimePack, pins: [Manifest.Pin], archiveURL: URL, staging: URL) async throws -> Int64 {
        let fm = FileManager.default
        // Single gzip verification pass: validate both entry file type and safe relative path.
        for line in try runTar(["--numeric-owner", "-tvzf", archiveURL.path]).split(separator: "\n") {
            guard !line.isEmpty else { continue }
            guard let entry = parseTarVerboseEntry(line) else {
                throw Failure(.partChanged, "\(pack.id.rawValue): unreadable archive listing entry: \(line)")
            }
            guard entry.typeChar == "-" || entry.typeChar == "d" else {
                throw Failure(.partChanged, "\(pack.id.rawValue): archive contains disallowed non-regular entry: \(line)")
            }
            let path = entry.path
            if path.hasPrefix("/") || path.contains("\0") || path.split(separator: "/").contains("..") {
                throw Failure(.partChanged, "\(pack.id.rawValue): archive contains unsafe path: \(path)")
            }
        }
        try fm.createDirectory(at: staging, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        _ = try runTar(["-xzf", archiveURL.path, "-C", staging.path, "--no-same-owner", "--no-same-permissions"])
        var totalBytes: Int64 = 0
        for pin in pins {
            let staged = staging.appending(path: pin.path), attrs = try fm.attributesOfItem(atPath: staged.path)
            guard attrs[.type] as? FileAttributeType == .typeRegular else {
                throw Failure(.partChanged, "\(pin.part.rawValue): extracted entry is not a regular file")
            }
            let digest = try await Checks.sha256(staged)
            guard digest == pin.sha256 else {
                throw Failure(.partChanged, "\(pin.part.rawValue): extracted sha256 \(digest) differs from pinned \(pin.sha256)")
            }
            try fm.setAttributes([.posixPermissions: pin.part.installPermissions], ofItemAtPath: staged.path)
            totalBytes += (attrs[.size] as? NSNumber)?.int64Value ?? 0
        }
        return pack.id.isDirectoryPack ? max(totalBytes, directoryBytes(staging.appending(path: pack.id.rawValue))) : totalBytes
    }

    private func publish(_ pack: Manifest.RuntimePack, pins: [Manifest.Pin], staging: URL, keepBackup: inout Bool) throws {
        let fm = FileManager.default
        let files = pack.id.isDirectoryPack
            ? [(staging.appending(path: pack.id.rawValue), layout.runtimePacksRoot.appending(path: pack.id.rawValue))]
            : pins.map { (staging.appending(path: $0.path), layout.installedRuntimeURL($0)) }
        var changes: [(URL, URL, UInt32)] = []
        for (_, dst) in files { try fm.createDirectory(at: dst.deletingLastPathComponent(), withIntermediateDirectories: true) }
        for (src, dst) in files {
            var directory = ObjCBool(false)
            let mode = UInt32(fm.fileExists(atPath: dst.path, isDirectory: &directory) && directory.boolValue == pack.id.isDirectoryPack ? RENAME_SWAP : RENAME_EXCL)
            if renamex_np(src.path, dst.path, mode) != 0 {
                let error = POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                for (old, live, mode) in changes.reversed() where renamex_np(live.path, old.path, mode) != 0 { keepBackup = true }
                if keepBackup { throw Failure(.partMissing, "Couldn’t restore the previous runtime. Backup kept in \(staging.lastPathComponent).") }
                throw error
            }
            changes.append((src, dst, mode))
        }
    }

    private nonisolated static func runTar(_ arguments: [String]) throws -> String {
        let p = Process(), out = Pipe(), err = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
        p.arguments = arguments
        var env = ProcessInfo.processInfo.environment
        env["LC_ALL"] = "C"
        p.environment = env
        p.standardInput = FileHandle.nullDevice
        p.standardOutput = out
        p.standardError = err
        try p.run()
        let errBox = OSAllocatedUnfairLock<Data>(initialState: Data())
        let group = DispatchGroup()
        group.enter()
        DispatchQueue.global(qos: .utility).async {
            let d = err.fileHandleForReading.readDataToEndOfFile()
            errBox.withLock { $0 = d }
            group.leave()
        }
        let outData = out.fileHandleForReading.readDataToEndOfFile()
        group.wait()
        p.waitUntilExit()
        let errData = errBox.withLock { $0 }
        guard p.terminationStatus == 0 else {
            throw Failure(.partChanged, "tar exited \(p.terminationStatus): \(String(decoding: errData, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines))")
        }
        return String(decoding: outData, as: UTF8.self)
    }
}
