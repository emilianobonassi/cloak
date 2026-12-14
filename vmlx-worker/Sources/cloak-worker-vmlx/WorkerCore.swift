import Foundation
import MLX
import RewriterKit
import Synchronization
import os

/// Shared token budgets, streaming partial-frame throttle, and single-flight
/// frame lifecycle host shared by `VmlxWorker` and `MajoranaWorker`.
enum LocalAnswerBudget {
    /// Visible answer token budget for one Local chat turn (Decision R7).
    static let answerTokens = 4_096
    /// Separate thinking token budget for reasoning models like Inkling 2 Mini
    /// so long internal reasoning never starves the visible answer.
    static let thinkingTokens = 8_192

    static func compute(
        promptTokens: Int,
        maxContext: Int,
        thinkingCap: Int
    ) -> (thinkingTokens: Int, maxTotalTokens: Int)? {
        guard promptTokens + answerTokens <= maxContext else { return nil }
        let available = maxContext - promptTokens
        let thinking = min(thinkingCap, max(0, available - answerTokens))
        return (thinking, min(answerTokens + thinking, available))
    }
}

/// Coalesces streamed visible text chunks onto `Frames.partial` every 4 chunks or 60 ms.
struct PartialFrameEmitter {
    private(set) var lastEmitted = ""
    private var lastEmit = ContinuousClock.now

    /// Emits `text` if the throttle window or chunk stride has elapsed.
    /// Returns `false` if the supervisor channel closed.
    mutating func emitIfDue(_ text: String, count: Int) -> Bool {
        let now = ContinuousClock.now
        guard text != lastEmitted,
              count % 4 == 0 || lastEmit.duration(to: now) >= .milliseconds(60)
        else { return true }
        lastEmitted = text
        lastEmit = now
        return Frames.partial(Data(text.utf8))
    }

    /// Flushes any trailing un-emitted visible text right before the final reply frame.
    func flush(_ text: String) {
        if !text.isEmpty, text != lastEmitted {
            _ = Frames.partial(Data(text.utf8))
        }
    }
}

/// Manages single-flight frame execution, cancellation, MLX buffer reclamation,
/// and conversation decoding for both `VmlxWorker` and `MajoranaWorker`.
final class ConversationFrameHost: @unchecked Sendable {
    typealias FrameReply = (status: UInt16, body: Data)

    private let workerLabel: String
    private let pin: ModelPin
    private let activeTask = Mutex<Task<Void, Never>?>(nil)

    init(workerLabel: String, pin: ModelPin) {
        self.workerLabel = workerLabel
        self.pin = pin
    }

    func receive(
        _ frame: Frames.Incoming,
        handler: @escaping @Sendable (Conversation, ModelPin.Answers, ContinuousClock.Instant) async -> FrameReply
    ) throws(ProtocolFault) {
        switch frame.kind {
        case .request, .conversation:
            try activeTask.withLock { task throws(ProtocolFault) in
                guard task == nil else { throw ProtocolFault("request while busy") }
                task = Task { await self.answer(frame, handler: handler) }
            }
        case .cancel:
            _ = cancel()
        }
    }

    func finish(onCleanup: () -> Void = { Memory.clearCache() }) async {
        await cancel()?.value
        onCleanup()
    }

    func ok(
        started: ContinuousClock.Instant,
        text: String,
        reasoning: String?,
        toolCalls: [Conversation.ToolCallWire] = [],
        promptTokens: Int,
        completionTokens: Int,
        finishReason: String
    ) -> FrameReply {
        let elapsed = started.duration(to: .now)
        log.info(
            "\(self.workerLabel, privacy: .public) answer \(finishReason, privacy: .public): \(promptTokens) prompt tokens, \(completionTokens) generated, \(toolCalls.count) tool_calls in \(elapsed, privacy: .public); active \(Memory.activeMemory) bytes"
        )
        let body = Reply.completion(
            model: pin.name,
            text: text,
            reasoning: reasoning,
            toolCalls: toolCalls.isEmpty ? nil : toolCalls,
            promptTokens: promptTokens,
            completionTokens: completionTokens,
            finishReason: finishReason
        )
        return (200, body)
    }

    func error(_ status: UInt16, _ message: String, logInfo: String? = nil) -> FrameReply {
        if let logInfo {
            log.info("\(self.workerLabel, privacy: .public) \(logInfo, privacy: .public)")
        }
        return (status, Reply.error(message))
    }

    func failed(_ clientMessage: String, detail: String? = nil) -> FrameReply {
        if let detail {
            log.error("\(self.workerLabel, privacy: .public) answer failed: \(detail, privacy: .public)")
        }
        return (500, Reply.error(clientMessage))
    }

    private func cancel() -> Task<Void, Never>? {
        let task = activeTask.withLock { task in
            task?.cancel()
            return task
        }
        if task != nil {
            _ = Frames.cancelStatus(.cancelAck)
        }
        return task
    }

    private func answer(
        _ frame: Frames.Incoming,
        handler: @escaping @Sendable (Conversation, ModelPin.Answers, ContinuousClock.Instant) async -> FrameReply
    ) async {
        _ = Frames.phase(.accepted)
        let reply: FrameReply
        if case .conversation = frame.kind,
           let answers = pin.answers,
           let conversation = try? JSONDecoder().decode(Conversation.self, from: frame.payload)
        {
            _ = Frames.phase(.admitted)
            reply = await handler(conversation, answers, .now)
        } else {
            log.info("rejected invalid conversation frame on \(self.workerLabel, privacy: .public) worker")
            reply = (400, Reply.error("invalid request"))
        }
        // SM-2: Synchronize GPU, reclaim MLX buffers, emit computeQuiescent, and flush
        // the answer frame BEFORE resetting `activeTask = nil` so `finish()` cannot race.
        Stream.gpu.synchronize()
        Memory.clearCache()
        if Task.isCancelled || reply.status == 499 {
            _ = Frames.cancelStatus(.computeQuiescent)
        } else {
            _ = Frames.phase(.computeQuiescent)
        }
        if !Frames.answer(status: reply.status, body: reply.body) {
            log.info("supervisor channel closed while writing answer")
        }
        activeTask.withLock { $0 = nil }
    }
}
