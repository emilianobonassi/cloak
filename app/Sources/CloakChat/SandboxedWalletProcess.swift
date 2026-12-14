import CloakControl
import Darwin
import Foundation
import os

/// Shared macOS `sandbox-exec` launcher for network-denied private wallet helpers
/// (`cloak-wallet` EVM engine, `cloak-zcash-wallet`, and future sandboxed workers).
public enum SandboxedWalletProcess {
    public struct Spawned {
        public let process: Process
        public let stdin: FileHandle
        public let stdout: FileHandle
    }

    public static func sandboxPolicy(
        tunnelPort: UInt16?,
        loopbackPorts: [UInt16] = [],
        bindLoopbackPort: UInt16? = nil
    ) -> String {
        var policy = "(version 1)(allow default)(deny network*)(allow network-bind (local unix-socket))(allow network-inbound (local unix-socket))"
        if let tunnelPort { policy += "(allow network-outbound (remote tcp \"localhost:\(tunnelPort)\"))" }
        for port in loopbackPorts { policy += "(allow network-outbound (remote tcp \"localhost:\(port)\"))" }
        if let port = bindLoopbackPort {
            policy += "(allow network-bind (local tcp \"localhost:\(port)\"))(allow network-inbound (local tcp \"localhost:\(port)\"))(allow network-outbound (remote tcp \"localhost:\(port)\"))"
        }
        return policy
    }

    public static func spawn(
        binaryPath: String,
        arguments: [String] = [],
        policy: String,
        env: [String: String]
    ) throws -> Spawned {
        let requests = Pipe(), answers = Pipe()
        guard fcntl(requests.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else {
            throw ShieldedWalletProblem.cannotStart
        }
        let process = Process()
        process.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
        process.arguments = ["-p", policy, binaryPath] + arguments
        process.environment = env
        process.standardInput = requests.fileHandleForReading
        process.standardOutput = answers.fileHandleForWriting
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            try requests.fileHandleForReading.close()
            try answers.fileHandleForWriting.close()
        } catch {
            if process.isRunning { process.terminate() }
            throw ShieldedWalletProblem.cannotStart
        }
        return Spawned(process: process, stdin: requests.fileHandleForWriting, stdout: answers.fileHandleForReading)
    }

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
}

/// Shared zeroizing stdio line-pipe actor for sandboxed JSON-RPC wallet helpers (`Aztec` & `Zama`).
internal actor SandboxedLinePipe {
    private struct ReaderHandles: @unchecked Sendable {
        let stdout: FileHandle
        let wakeRead: FileHandle
    }

    private struct ProcessBox: @unchecked Sendable {
        let process: Process
    }

    private final class Resources: @unchecked Sendable {
        let process: Process
        let stdin: FileHandle
        let wakeWrite: FileHandle
        private struct QueueState {
            var closed = false
            var buffered: [Data] = []
            var readers: [CheckedContinuation<Data?, Never>] = []
        }
        private let state = OSAllocatedUnfairLock(initialState: QueueState())

        init(process: Process, stdin: FileHandle, wakeWrite: FileHandle) {
            self.process = process
            self.stdin = stdin
            self.wakeWrite = wakeWrite
        }

        var isRunning: Bool { !state.withLock { $0.closed } && process.isRunning }

        func yieldLine(_ line: Data) {
            let reader: CheckedContinuation<Data?, Never>? = state.withLock { s in
                guard !s.closed else { return nil }
                if !s.readers.isEmpty { return s.readers.removeFirst() }
                s.buffered.append(line)
                return nil
            }
            if let reader {
                reader.resume(returning: line)
            } else if !isRunning {
                var copy = line
                Places.zeroize(&copy)
            }
        }

        func finishLines() {
            let readers: [CheckedContinuation<Data?, Never>] = state.withLock { s in
                s.closed = true
                for i in s.buffered.indices { Places.zeroize(&s.buffered[i]) }
                s.buffered.removeAll()
                let pending = s.readers
                s.readers.removeAll()
                return pending
            }
            readers.forEach { $0.resume(returning: nil) }
        }

        func nextLine() async -> Data? {
            await withCheckedContinuation { cont in
                let immediate: (Bool, Data?) = state.withLock { s in
                    if !s.buffered.isEmpty { return (true, s.buffered.removeFirst()) }
                    if s.closed { return (true, nil) }
                    s.readers.append(cont)
                    return (false, nil)
                }
                if immediate.0 { cont.resume(returning: immediate.1) }
            }
        }

        func terminate() {
            let (first, readers): (Bool, [CheckedContinuation<Data?, Never>]) = state.withLock { s in
                if s.closed { return (false, []) }
                s.closed = true
                for i in s.buffered.indices { Places.zeroize(&s.buffered[i]) }
                s.buffered.removeAll()
                let pending = s.readers
                s.readers.removeAll()
                return (true, pending)
            }
            readers.forEach { $0.resume(returning: nil) }
            guard first else { return }
            var byte: UInt8 = 1
            _ = Darwin.write(wakeWrite.fileDescriptor, &byte, 1)
            try? wakeWrite.close()
            try? stdin.close()
            if process.isRunning {
                process.terminate()
                let box = ProcessBox(process: process)
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + .milliseconds(250)) {
                    let pid = box.process.processIdentifier
                    if box.process.isRunning && pid > 0 {
                        _ = Darwin.kill(pid, SIGKILL)
                    }
                }
            }
        }

        deinit { terminate() }
    }

    private let resources: Resources
    private var busy = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    init(spawned: SandboxedWalletProcess.Spawned, queueLabel: String) throws {
        let wake = Pipe()
        guard fcntl(wake.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else {
            try? spawned.stdin.close()
            try? spawned.stdout.close()
            if spawned.process.isRunning { spawned.process.terminate() }
            throw ShieldedWalletProblem.cannotStart
        }
        let res = Resources(process: spawned.process, stdin: spawned.stdin, wakeWrite: wake.fileHandleForWriting)
        self.resources = res
        let handles = ReaderHandles(stdout: spawned.stdout, wakeRead: wake.fileHandleForReading)
        DispatchQueue(label: queueLabel).async {
            var readBuf = [UInt8](repeating: 0, count: 65_536)
            var lineBuf = Data()
            defer {
                Places.zeroize(&lineBuf)
                Places.zeroize(&readBuf)
                try? handles.stdout.close()
                try? handles.wakeRead.close()
                res.finishLines()
            }
            let outFD = handles.stdout.fileDescriptor
            let wakeFD = handles.wakeRead.fileDescriptor
            while true {
                var pfds = [
                    pollfd(fd: outFD, events: Int16(POLLIN | POLLHUP | POLLERR), revents: 0),
                    pollfd(fd: wakeFD, events: Int16(POLLIN | POLLHUP | POLLERR), revents: 0),
                ]
                let pr = Darwin.poll(&pfds, 2, -1)
                if pr < 0 {
                    if errno == EINTR { continue }
                    break
                }
                if pfds[1].revents != 0 { break }
                if (pfds[0].revents & Int16(POLLIN | POLLHUP | POLLERR)) != 0 {
                    let n = Darwin.read(outFD, &readBuf, readBuf.count)
                    if n > 0 {
                        lineBuf.append(contentsOf: readBuf[0..<n])
                        readBuf.withUnsafeMutableBytes { raw in
                            if let base = raw.baseAddress { _ = Darwin.memset_s(base, raw.count, 0, n) }
                        }
                        if lineBuf.count > 16 << 20 { break }
                        while let nl = lineBuf.firstIndex(of: 0x0A) {
                            let count = lineBuf.distance(from: lineBuf.startIndex, to: nl)
                            let line = Data(lineBuf[lineBuf.startIndex..<nl])
                            lineBuf.withUnsafeMutableBytes { raw in
                                if let base = raw.baseAddress { _ = Darwin.memset_s(base, raw.count, 0, count + 1) }
                            }
                            lineBuf.removeFirst(count + 1)
                            if lineBuf.isEmpty { lineBuf = Data() }
                            if !line.isEmpty { res.yieldLine(line) }
                        }
                    } else if n == 0 || errno != EINTR {
                        break
                    }
                }
            }
        }
    }

    deinit { resources.terminate() }

    var running: Bool { resources.isRunning }

    func stop() {
        resources.terminate()
        waiters.forEach { $0.resume() }
        waiters.removeAll()
    }

    private func writeLine(_ data: Data) throws {
        var payload = data
        payload.append(0x0A)
        defer { Places.zeroize(&payload) }
        guard running else { throw ShieldedWalletProblem.cannotStart }
        do {
            try resources.stdin.write(contentsOf: payload)
        } catch {
            stop()
            throw ShieldedWalletProblem.cannotStart
        }
    }

    /// Runs a serialized request/response exchange, forwarding intermediate callbacks until
    /// `onLine` returns `.finished(replyData)` or `.reply(outboundLine)`.
    enum StepOutcome: Sendable {
        case reply(Data)
        case finished(Data)
    }

    func exchange(
        _ line: Data,
        onLine: @Sendable (Data) async throws -> StepOutcome
    ) async throws -> Data {
        if busy { await withCheckedContinuation { waiters.append($0) } }
        busy = true
        defer {
            if !waiters.isEmpty { waiters.removeFirst().resume() } else { busy = false }
        }
        try Task.checkCancellation()
        try writeLine(line)
        let res = resources
        while true {
            let nextLine = await withTaskCancellationHandler {
                await res.nextLine()
            } onCancel: {
                res.terminate()
            }
            guard var buf = nextLine else {
                stop()
                throw Task.isCancelled ? CancellationError() : ShieldedWalletProblem.cannotStart
            }
            do {
                let outcome = try await onLine(buf)
                switch outcome {
                case .reply(var outbound):
                    Places.zeroize(&buf)
                    defer { Places.zeroize(&outbound) }
                    try writeLine(outbound)
                case .finished(let result):
                    return result
                }
            } catch {
                Places.zeroize(&buf)
                throw error
            }
        }
    }
}
