import CloakControl
import Foundation
import Network
import Synchronization

public enum Antseed {
    public static let installCommand = "npm install -g @antseed/cli", updateCommand = "npm install -g @antseed/cli@latest", oldest = [0, 1, 278], buyerPort = 8377
    public static let packagePage = URL(string: "https://www.npmjs.com/package/@antseed/cli")!, sourcePage = URL(string: "https://github.com/Antseed/antseed")!
    public static let site = URL(string: "https://antseed.com")!, marketEndpoint = URL(string: "https://antscan.co/api/marketplace?limit=5000")!

    public struct Tool: Equatable, Sendable {
        public var binary: URL; public var version, path: String
        public init(binary: URL, version: String, path: String) { self.binary = binary; self.version = version; self.path = path }
    }

    public enum Lookup: Equatable, Sendable { case missing, outdated(version: String), ready(Tool) }

    public struct Output: Equatable, Sendable {
        public var status: Int32; public var stdout, stderr: String
        public init(status: Int32, stdout: String, stderr: String) { self.status = status; self.stdout = stdout; self.stderr = stderr }
    }

    private struct Verified: Sendable { let path: String; let inode: UInt64; let mtime: Int; let mtimeNsec: Int; let size: Int64; let version: String }
    private static let verified = Mutex<Verified?>(nil)

    @concurrent public static func find(searchDirectories: [URL]) async throws(AntseedFailure) -> Lookup {
        var st = stat()
        guard let binary = searchDirectories.lazy.map({ $0.appending(path: "antseed") }).first(where: { stat($0.path, &st) == 0 && st.st_mode & S_IFMT == S_IFREG && access($0.path, X_OK) == 0 }) else { return .missing }
        let path = (searchDirectories.map(\.path) + ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]).joined(separator: ":")
        let real = binary.resolvingSymlinksInPath().path, inode = st.st_ino, mtime = st.st_mtimespec.tv_sec, mtimeNsec = st.st_mtimespec.tv_nsec, size = st.st_size, version: String
        if let known = verified.withLock({ $0.flatMap { $0.path == real && $0.inode == inode && $0.mtime == mtime && $0.mtimeNsec == mtimeNsec && $0.size == size ? $0.version : nil } }) { version = known } else {
            let out: Output
            do { out = try await run(binary, path: path, ["--version"], timeout: .seconds(15)) } catch { throw AntseedFailure("Tool unreadable", detail: error.detail ?? error.words) }
            guard out.status == 0, let v = out.stdout.split(whereSeparator: \.isWhitespace).map(String.init).first(where: { release($0) != nil }) else {
                throw AntseedFailure("Tool unreadable", detail: out.stderr.contains("env: node") ? "Antseed needs Node.js 20 or later." : lastLine(out))
            }
            version = v; verified.withLock { $0 = Verified(path: real, inode: inode, mtime: mtime, mtimeNsec: mtimeNsec, size: size, version: v) }
        }
        guard let nums = release(version), !nums.lexicographicallyPrecedes(oldest) else { return .outdated(version: version) }
        return .ready(Tool(binary: binary, version: version, path: path))
    }

    private static func release(_ text: String) -> [Int]? { CloakSemver.release(text) }

    public static func environment(path: String) -> [String: String] {
        let mine = ProcessInfo.processInfo.environment
        var env = ["PATH": path, "LANG": "en_US.UTF-8", "NO_COLOR": "1", "FORCE_COLOR": "0", "NO_UPDATE_NOTIFIER": "1", "DO_NOT_TRACK": "1", "ANTSEED_TELEMETRY": "0"]
        for key in ["HOME", "USER", "LOGNAME", "TMPDIR"] { env[key] = mine[key] }
        return env
    }

    private static func runDirectory() throws(AntseedFailure) -> URL {
        let dir = FileManager.default.temporaryDirectory.appending(path: "cloak-antseed-run", directoryHint: .isDirectory); var st = stat()
        guard mkdir(dir.path, 0o700) == 0 || errno == EEXIST, lstat(dir.path, &st) == 0, st.st_mode & S_IFMT == S_IFDIR, st.st_uid == getuid() else {
            throw AntseedFailure("Unsafe folder", detail: "Cloak couldn't prepare its own empty folder at \(dir.path).")
        }
        return dir
    }

    private static func spawn(_ executable: URL, path: String, _ arguments: [String], extra: [String: String] = [:], output: Pipe, errors: Pipe) throws(AntseedFailure) -> (Process, Task<Int32, Never>) {
        let p = Process(), (ends, end) = AsyncStream.makeStream(of: Int32.self)
        p.executableURL = executable; p.arguments = arguments; p.environment = environment(path: path).merging(extra) { $1 }; p.currentDirectoryURL = try runDirectory()
        p.standardInput = FileHandle.nullDevice; p.standardOutput = output; p.standardError = errors
        p.terminationHandler = { end.yield($0.terminationStatus); end.finish() }
        do { try p.run() } catch { throw AntseedFailure("Antseed didn't start", detail: error.localizedDescription) }
        return (p, Task { var status: Int32 = -1; for await s in ends { status = s }; return withExtendedLifetime(p) { status } })
    }

    private static func signalProcess(_ pid: Int32, _ sig: Int32) {
        if kill(-pid, sig) != 0 && errno == ESRCH { _ = kill(pid, sig) }
    }

    private static func stop(_ process: Process, _ exit: Task<Int32, Never>, grace: Duration) async {
        let pid = process.processIdentifier
        signalProcess(pid, SIGTERM)
        let force = Task { try await Task.sleep(for: grace); signalProcess(pid, SIGKILL) }
        _ = await exit.value; force.cancel(); signalProcess(pid, SIGKILL)
    }

    @concurrent public static func run(_ tool: Tool, _ arguments: [String], timeout: Duration = .seconds(60)) async throws(AntseedFailure) -> Output {
        try await run(tool.binary, path: tool.path, arguments, timeout: timeout)
    }

    @concurrent private static func run(_ executable: URL, path: String, _ arguments: [String], timeout: Duration) async throws(AntseedFailure) -> Output {
        let (out, late) = try await capture(executable, path: path, arguments, timeout: timeout)
        guard !late else { throw AntseedFailure("Timed out", detail: "Antseed didn't finish within \(timeout.components.seconds) seconds.") }
        return out
    }

    private enum Piece: Sendable { case out([UInt8]), err([UInt8]), status(Int32), late }

    @concurrent private static func capture(_ executable: URL, path: String, _ arguments: [String], timeout: Duration) async throws(AntseedFailure) -> (Output, late: Bool) {
        let out = Pipe(), err = Pipe(), (process, exit) = try spawn(executable, path: path, arguments, output: out, errors: err)
        do {
            return try await withThrowingTaskGroup(of: Piece.self) { group in
                group.addTask { .out(try await drain(out)) }
                group.addTask { .err(try await drain(err)) }
                group.addTask { .status(await exit.value) }
                group.addTask { try await Task.sleep(for: timeout); return .late }
                var o: [UInt8] = [], e: [UInt8] = [], s: Int32 = -1, late = false, done = 0
                do {
                    while done < 3, let piece = try await group.next() {
                        switch piece {
                        case .out(let b): o = b; done += 1
                        case .err(let b): e = b; done += 1
                        case .status(let x): s = x; done += 1
                        case .late: late = true; await stop(process, exit, grace: .seconds(2))
                        }
                    }
                } catch { await stop(process, exit, grace: .seconds(2)); throw error }
                group.cancelAll()
                return (Output(status: s, stdout: String(decoding: o, as: UTF8.self), stderr: String(decoding: e, as: UTF8.self)), late)
            }
        } catch let failure as AntseedFailure { throw failure } catch is CancellationError { throw AntseedFailure("Stopped") } catch {
            throw AntseedFailure("Unreadable output", detail: error.localizedDescription)
        }
    }

    private static func drain(_ pipe: Pipe) async throws -> [UInt8] {
        try await Task.detached(priority: .utility) {
            let handle = pipe.fileHandleForReading
            let limit = 8 << 20
            var collected = Data()
            while true {
                try Task.checkCancellation()
                guard let chunk = try handle.read(upToCount: 65_536), !chunk.isEmpty else {
                    break
                }
                guard collected.count + chunk.count <= limit else {
                    throw AntseedFailure("Too much output", detail: "Antseed printed more than 8 MiB.")
                }
                collected.append(chunk)
            }
            return Array(collected)
        }.value
    }

    public static func decode<Answer: Decodable>(_ out: Output, as _: Answer.Type = Answer.self, anyStatus: Bool = false) throws(AntseedFailure) -> Answer {
        guard out.status == 0 || anyStatus else { throw AntseedFailure("Antseed refused", detail: lastLine(out)) }
        do { return try JSONDecoder().decode(Answer.self, from: Data(out.stdout.utf8)) } catch { throw AntseedFailure("Unreadable answer", detail: error.localizedDescription) }
    }

    @concurrent public static func perform(_ tool: Tool, _ action: AntseedAction, timeout: Duration = .seconds(300)) async -> AntseedActionResult {
        guard action.valid else { return AntseedActionResult(succeeded: false, output: "Check the amounts and try again.") }
        do throws(AntseedFailure) {
            let (out, late) = try await capture(tool.binary, path: tool.path, action.arguments, timeout: timeout)
            return AntseedActionResult(succeeded: out.status == 0 && !late, output: out.stdout + "\n" + out.stderr + (late ? "\nTimed out" : ""))
        } catch { return AntseedActionResult(succeeded: false, output: [error.words, error.detail].compactMap(\.self).joined(separator: "\n")) }
    }

    public static func plain(_ text: String) -> String { text.replacing(#/\x1B\[[0-?]*[ -/]*[@-~]/#, with: "") }

    public static func units(_ base: String, decimals: Int, places: Int = 4) -> String {
        guard !base.isEmpty, base.utf8.allSatisfy({ (0x30...0x39).contains($0) }) else { return base }
        let padded = String(repeating: "0", count: max(0, decimals + 1 - base.count)) + base
        let whole = padded.dropLast(decimals).drop { $0 == "0" }, fraction = String(padded.suffix(decimals).prefix(places).reversed().drop { $0 == "0" }.reversed())
        return (whole.isEmpty ? "0" : String(whole)) + (fraction.isEmpty ? "" : "." + fraction)
    }

    static func lastLine(_ out: Output) -> String? {
        let last = { (text: String) in plain(text).split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.last { !$0.isEmpty } }
        return last(out.stderr) ?? last(out.stdout)
    }

    private static let directMarket = URLSession.cloakEphemeralNoRedirect(
        requestTimeout: 20,
        resourceTimeout: 30
    ) { cfg in
        cfg.urlCredentialStorage = nil
        cfg.proxyConfigurations = []
    }

    @concurrent public static func fetchMarket(requireTor: Bool = false, torSocket: String? = nil) async throws(AntseedFailure) -> AntseedMarket {
        let socket = torSocket?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if requireTor, socket.isEmpty {
            throw AntseedFailure("Tor required", detail: "Start Tor in Cloak to check Antscan offers, or turn off Tor routing in Settings.")
        }
        var req = URLRequest(url: marketEndpoint)
        req.timeoutInterval = 20
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        let session: URLSession
        if requireTor {
            session = URLSession.cloakEphemeralNoRedirect(requestTimeout: 20, resourceTimeout: 30) { cfg in
                cfg.urlCredentialStorage = nil
                var proxy = ProxyConfiguration(socksv5Proxy: .unix(path: socket))
                proxy.allowFailover = false
                proxy.applyCredential(username: UUID().uuidString, password: "cloak")
                cfg.proxyConfigurations = [proxy]
            }
        } else {
            session = directMarket
        }
        defer {
            if requireTor { session.invalidateAndCancel() }
        }
        do {
            try Task.checkCancellation()
            let (data, _) = try await session.cloakBoundedData(for: req, maxBytes: (16 << 20) - 1) { http in
                guard http.statusCode == 200 else {
                    throw AntseedFailure("Market unavailable", detail: "Antscan answered \(http.statusCode).")
                }
            }
            return try JSONDecoder().decode(AntseedMarket.self, from: data)
        } catch let failure as AntseedFailure {
            throw failure
        } catch is CancellationError {
            throw AntseedFailure("Stopped")
        } catch let urlErr as URLError where urlErr.code == .dataLengthExceedsMaximum {
            throw AntseedFailure("Market unavailable", detail: "Antscan sent more than 16 MiB.")
        } catch {
            throw AntseedFailure("Market unavailable", detail: error.localizedDescription)
        }
    }

    private static let loopback = URLSession.cloakEphemeralNoRedirect(bypassProxies: true)

    @concurrent public static func local(_ path: String, body: Data? = nil) async throws(AntseedFailure) -> (status: Int, data: Data) {
        var req = URLRequest(url: URL(string: "http://127.0.0.1:\(buyerPort)\(path)")!); req.timeoutInterval = body == nil ? 5 : 120
        if let body { req.httpMethod = "POST"; req.httpBody = body; req.setValue("application/json", forHTTPHeaderField: "Content-Type") }
        do { let (data, resp) = try await loopback.data(for: req); return ((resp as? HTTPURLResponse)?.statusCode ?? 0, data) }
        catch { throw AntseedFailure("Not answering", detail: error.localizedDescription) }
    }

    public static func start(_ tool: Tool, _ arguments: [String], extraEnvironment: [String: String] = [:], onLine: @escaping @Sendable (String) -> Void, onExit: @escaping @Sendable (Int32) -> Void) throws(AntseedFailure) -> AntseedProcess {
        let pipe = Pipe(), (process, exit) = try spawn(tool.binary, path: tool.path, arguments, extra: extraEnvironment, output: pipe, errors: pipe)
        guard let started = identity(of: process.processIdentifier) else { throw AntseedFailure("Antseed didn't start", detail: "It stopped at once.") }
        // A quiet, long-lived worker must not hold up FileHandle reads from --stats.
        let (chunks, sink) = AsyncStream.makeStream(of: Data.self)
        pipe.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
                sink.finish()
            } else {
                sink.yield(data)
            }
        }
        Task {
            var buffer = Data()
            for await chunk in chunks {
                buffer.append(chunk)
                while let newline = buffer.firstIndex(of: 0x0A) {
                    var lineData = buffer[..<newline]
                    if lineData.last == 0x0D { lineData = lineData.dropLast() }
                    buffer.removeSubrange(...newline)
                    let text = plain(String(decoding: lineData, as: UTF8.self))
                    if !text.allSatisfy(\.isWhitespace) { onLine(text) }
                }
            }
            if !buffer.isEmpty {
                let text = plain(String(decoding: buffer, as: UTF8.self))
                if !text.allSatisfy(\.isWhitespace) { onLine(text) }
            }
            withExtendedLifetime(pipe) {}
            onExit(await exit.value)
        }
        return started
    }

    public static func identity(of pid: Int32) -> AntseedProcess? {
        var info = proc_bsdinfo(); let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard pid > 0, proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size, info.pbi_status != UInt32(SZOMB) else { return nil }
        return AntseedProcess(pid: pid, started: Int(info.pbi_start_tvsec) * 1_000_000 + Int(info.pbi_start_tvusec))
    }

    public static func isAlive(_ process: AntseedProcess) -> Bool { identity(of: process.pid) == process }

    @concurrent public static func stop(_ process: AntseedProcess, grace: Duration) async {
        guard isAlive(process) else { return }
        signalProcess(process.pid, SIGTERM)
        let end = ContinuousClock.now + grace
        while isAlive(process), .now < end, (try? await Task.sleep(for: .milliseconds(100))) != nil {}
        if isAlive(process) { signalProcess(process.pid, SIGKILL) }
    }
}

public struct AntseedProcess: Codable, Equatable, Sendable {
    public var pid: Int32; public var started: Int
    public init(pid: Int32, started: Int) { self.pid = pid; self.started = started }
}
