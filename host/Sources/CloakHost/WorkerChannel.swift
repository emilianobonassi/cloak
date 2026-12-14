import Foundation
import Synchronization

/// Framed stdin/stdout child process channel for the native rewriter/local inference worker.
public final class WorkerChannel: Sendable {
    static let maxAnswer = 16 << 20
    static let startLimit = Duration.seconds(120)

    public enum Kind: UInt8, Sendable { case request = 0x52, conversation = 0x4C }
    private enum State { case idle, running, cancelling, lost }

    public struct PhaseTrace: Sendable, Equatable {
        public var modelLoadBeginNs: UInt64?
        public var modelLoadEndNs: UInt64?
        public var acceptedNs: UInt64?
        public var admittedNs: UInt64?
        public var tokenizeDoneNs: UInt64?
        public var prefillBeginNs: UInt64?
        public var prefillEndNs: UInt64?
        public var firstGenTokenNs: UInt64?
        public var firstVisibleTokenNs: UInt64?
        public var decodeFinishedNs: UInt64?
        public var cancelAckNs: UInt64?
        public var computeQuiescentNs: UInt64?
        public var completionTokens: UInt32 = 0

        public init() {}

        public mutating func record(payload: Data) -> UInt8? {
            guard payload.count == 13 else { return nil }
            let base = payload.startIndex
            let id = payload[base]
            var ns: UInt64 = 0
            for i in 1..<9 { ns = (ns << 8) | UInt64(payload[base + i]) }
            var delta: UInt32 = 0
            for i in 9..<13 { delta = (delta << 8) | UInt32(payload[base + i]) }
            switch id {
            case 0: acceptedNs = acceptedNs ?? ns
            case 1: admittedNs = admittedNs ?? ns
            case 2: tokenizeDoneNs = ns
            case 3: prefillBeginNs = prefillBeginNs ?? ns
            case 4: prefillEndNs = ns
            case 5: firstGenTokenNs = firstGenTokenNs ?? ns
            case 6: firstVisibleTokenNs = firstVisibleTokenNs ?? ns
            case 7: decodeFinishedNs = ns; if delta > 0 { completionTokens = delta }
            case 8: modelLoadBeginNs = modelLoadBeginNs ?? ns
            case 9: modelLoadEndNs = ns
            case 11: cancelAckNs = cancelAckNs ?? ns
            case 12: computeQuiescentNs = ns
            default: break
            }
            return id
        }

        private static func diffMs(_ a: UInt64?, _ b: UInt64?) -> UInt64? {
            guard let a, let b, b >= a else { return nil }
            return (b - a) / 1_000_000
        }

        public var loadMs: UInt64? { Self.diffMs(modelLoadBeginNs, modelLoadEndNs) }
        public var prefillMs: UInt64? { Self.diffMs(prefillBeginNs, prefillEndNs) }
        public var firstGenTokenMs: UInt64? { Self.diffMs(admittedNs ?? acceptedNs, firstGenTokenNs) }
        public var firstVisibleTokenMs: UInt64? { Self.diffMs(admittedNs ?? acceptedNs, firstVisibleTokenNs) }
        public var decodeMsExclPrefill: UInt64? { Self.diffMs(firstGenTokenNs, decodeFinishedNs) }
    }

    public struct NotReady: Error, CustomStringConvertible {
        public let ended: Termination
        public var description: String { "it did not become ready (\(ended))" }
    }

    private let child: Child
    private let input: FileHandle
    private let output: FileHandle
    private let state = Mutex(State.idle)
    private let traceState = Mutex(PhaseTrace())

    private init(executable: URL, arguments: [String], environment: [String: String]? = nil) throws {
        let toWorker = Pipe(), fromWorker = Pipe(), process = Process()
        process.executableURL = executable; process.arguments = arguments
        if let environment { process.environment = ProcessInfo.processInfo.environment.merging(environment) { _, new in new } }
        process.standardInput = toWorker; process.standardOutput = fromWorker
        child = try Child(process) { _ in }
        input = toWorker.fileHandleForWriting; output = fromWorker.fileHandleForReading
    }

    public static func start(executable: URL, arguments: [String], environment: [String: String]? = nil) async throws -> WorkerChannel {
        let channel = try WorkerChannel(executable: executable, arguments: arguments, environment: environment)
        let stopWithKill: @Sendable () -> Void = {
            channel.child.process.terminate()
            Task { await channel.child.stopped("the worker") }
        }
        let watchdog = Task {
            guard (try? await Task.sleep(for: startLimit)) != nil else { return }
            stopWithKill()
        }
        defer { watchdog.cancel() }
        let ready = try await withTaskCancellationHandler {
            try await onThread { () -> Bool in
                while let (kind, payload) = channel.readFrame() {
                    if kind == 0x45 {
                        channel.traceState.withLock { _ = $0.record(payload: payload) }
                        continue
                    }
                    return kind == 0x59 && payload.isEmpty
                }
                return false
            }
        } onCancel: { stopWithKill() }
        watchdog.cancel()
        guard ready, !Task.isCancelled else {
            channel.child.process.terminate()
            await channel.child.stopped("the worker")
            try Task.checkCancellation()
            throw NotReady(ended: await channel.child.exited())
        }
        return channel
    }

    public var processIdentifier: Int32 { child.process.processIdentifier }
    public var command: [String] { child.command }
    public var lastPhaseTrace: PhaseTrace { traceState.withLock { $0 } }
    public func exited() async -> Termination { await child.exited() }

    func send(_ request: Data, as kind: Kind) -> Bool {
        state.withLock { s in
            switch s {
            case .lost: return false
            case .running, .cancelling: preconditionFailure("a request while the worker has one")
            case .idle:
                do { try input.write(contentsOf: Self.frame(kind.rawValue, request)) }
                catch { lose(&s); return false }
                s = .running; return true
            }
        }
    }

    func cancel() {
        state.withLock { s in
            guard case .running = s else { return }
            s = .cancelling
            try? input.write(contentsOf: Self.frame(0x43, Data()))
        }
    }

    func answer(
        onPartial: (@Sendable (Data) -> Void)? = nil,
        onPhase: (@Sendable (UInt8, PhaseTrace) -> Void)? = nil
    ) -> Data? {
        traceState.withLock { t in
            let loadStart = t.modelLoadBeginNs, loadEnd = t.modelLoadEndNs
            t = PhaseTrace()
            t.modelLoadBeginNs = loadStart
            t.modelLoadEndNs = loadEnd
        }
        while true {
            let frame = readFrame()
            if let (kind, payload) = frame, kind == 0x50 { onPartial?(payload); continue }
            if let (kind, payload) = frame, kind == 0x45 || kind == 0x4B {
                let recorded = traceState.withLock { t -> (UInt8, PhaseTrace)? in
                    guard let id = t.record(payload: payload) else { return nil }
                    return (id, t)
                }
                if let (id, snap) = recorded { onPhase?(id, snap) }
                continue
            }
            return state.withLock { s in
                switch s {
                case .idle: preconditionFailure("an answer awaited with no request at the worker")
                case .lost: return nil
                case .running, .cancelling:
                    guard let (kind, payload) = frame, kind == 0x41, payload.count >= 2 else { lose(&s); return nil }
                    s = .idle; return payload
                }
            }
        }
    }

    public func finish() async {
        state.withLock { $0 = .lost; try? input.close() }
        await child.stopped("the worker")
    }

    func end() async { child.process.terminate(); await child.stopped("the lost worker") }
    private func lose(_ state: inout State) { state = .lost; child.process.terminate() }

    private func readFrame() -> (UInt8, Data)? {
        guard let head = readExactly(5) else { return nil }
        let length = head.dropFirst().reduce(0) { $0 << 8 | Int($1) }
        guard length <= Self.maxAnswer, let payload = readExactly(length) else { return nil }
        return (head[head.startIndex], payload)
    }

    private func readExactly(_ count: Int) -> Data? {
        var data = Data()
        while data.count < count {
            guard let block = try? output.read(upToCount: count - data.count), !block.isEmpty else { return nil }
            data += block
        }
        return data
    }

    static func frame(_ kind: UInt8, _ payload: Data) -> Data {
        let n = UInt32(payload.count)
        return Data([kind, UInt8(n >> 24), UInt8(n >> 16 & 0xff), UInt8(n >> 8 & 0xff), UInt8(n & 0xff)]) + payload
    }
}
