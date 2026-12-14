import Foundation
import Majorana1Metal
import MLX
import MLXLMCommon
import RewriterKit

/// Sandboxed pure-Swift Apple Silicon Metal worker for `SyzygyResearch/Majorana-1`
/// (`inkling_packed_v1`, 1.716 bpw trellis quantization of Inkling-2-Mini).
///
/// Speaks the exact same `RewriterKit.Frames` stdin/stdout protocol as `VmlxWorker`,
/// running directly from packed 5.59 GB trellis weights in ~5.98 GB GPU RAM (or ~3.91 GB
/// with `.flashSplitOuter` cold-expert mmap streaming on 8–12 GB machines).
final class MajoranaWorker: @unchecked Sendable {
    private static let endMessageTokenID = 200_006
    private static let contentTextTokenID = 200_003

    let pin: ModelPin
    let model: MajoranaModel
    let tokenizer: any MLXLMCommon.Tokenizer
    private let host: ConversationFrameHost

    static func isPackedBundle(at directory: URL) -> Bool {
        let fm = FileManager.default
        return fm.fileExists(atPath: directory.appending(path: "packed/experts/codebook.safetensors").path)
            && fm.fileExists(atPath: directory.appending(path: "packed/head/unembed.safetensors").path)
    }

    init(pin: ModelPin, model: MajoranaModel, tokenizer: any MLXLMCommon.Tokenizer) {
        self.pin = pin
        self.model = model
        self.tokenizer = tokenizer
        self.host = ConversationFrameHost(workerLabel: "majorana1", pin: pin)
    }

    func receive(_ frame: Frames.Incoming) throws(ProtocolFault) {
        try host.receive(frame) { [self] conversation, answers, started in
            await self.respond(to: conversation, answers: answers, started: started)
        }
    }

    func finish() async {
        await host.finish()
    }

    private func respond(
        to conversation: Conversation,
        answers: ModelPin.Answers,
        started: ContinuousClock.Instant
    ) async -> ConversationFrameHost.FrameReply {
        let effortLevel: Int = switch (conversation.reasoningEffort ?? "medium").lowercased() {
        case "none", "minimal": 0
        case "low": 1
        case "high": 3
        default: 2
        }

        let promptText = Self.formatInklingPrompt(messages: conversation.messages, effortLevel: effortLevel)
        let promptIDs = tokenizer.encode(text: promptText, addSpecialTokens: false)
        if promptIDs.isEmpty {
            return host.error(400, "empty prompt")
        }
        _ = Frames.phase(.tokenizeDone, tokenDelta: UInt32(min(promptIDs.count, Int(UInt32.max))))

        let effortThinkingCap: Int = switch effortLevel {
        case 0: 512
        case 1: 1_536
        case 2: 4_096
        default: LocalAnswerBudget.thinkingTokens
        }
        guard let budget = LocalAnswerBudget.compute(
            promptTokens: promptIDs.count,
            maxContext: Int(answers.contextTokens),
            thinkingCap: effortThinkingCap
        ) else {
            return host.error(413, "conversation too long", logInfo: "answer too long for pinned context")
        }

        let cache = model.makeCache()
        _ = Frames.phase(.prefillBegin)
        var logits = model.forwardLastLogits(promptIDs, cache: cache)
        var nextTok = Int(argMax(logits).item(Int32.self))
        _ = Frames.phase(.prefillEnd)

        var inAnswer = (effortLevel == 0)
        var thinkingIDs: [Int] = []
        var answerIDs: [Int] = []
        var emitter = PartialFrameEmitter()
        var sawFirstGen = false
        var sawFirstVisible = false
        var stoppedByBudget = false
        var channelClosed = false
        var generatedCount = 0

        while generatedCount < budget.maxTotalTokens {
            if Task.isCancelled {
                return host.error(499, "cancelled", logInfo: "answer cancelled")
            }
            if nextTok == Self.endMessageTokenID {
                break
            }
            if !sawFirstGen {
                sawFirstGen = true
                _ = Frames.phase(.firstGenToken)
            }
            generatedCount += 1

            if !inAnswer && nextTok == Self.contentTextTokenID {
                inAnswer = true
            } else if inAnswer {
                if !sawFirstVisible {
                    sawFirstVisible = true
                    _ = Frames.phase(.firstVisibleToken)
                }
                answerIDs.append(nextTok)
                let visible = tokenizer.decode(tokenIds: answerIDs, skipSpecialTokens: true)
                if !emitter.emitIfDue(visible, count: answerIDs.count) {
                    channelClosed = true
                    break
                }
                if answerIDs.count >= LocalAnswerBudget.answerTokens {
                    stoppedByBudget = true
                    break
                }
            } else {
                thinkingIDs.append(nextTok)
                if thinkingIDs.count >= budget.thinkingTokens {
                    break
                }
            }

            logits = model.forwardLastLogits([nextTok], cache: cache)
            nextTok = Int(argMax(logits).item(Int32.self))
        }

        if Task.isCancelled || channelClosed {
            return host.error(499, "cancelled", logInfo: "answer cancelled")
        }

        let visibleText = tokenizer.decode(tokenIds: answerIDs, skipSpecialTokens: true)
        let reasoningText = thinkingIDs.isEmpty
            ? nil
            : tokenizer.decode(tokenIds: thinkingIDs, skipSpecialTokens: true)
        let trimmed = visibleText.trimmingCharacters(in: .whitespacesAndNewlines)

        if trimmed.isEmpty {
            if !thinkingIDs.isEmpty && thinkingIDs.count >= budget.thinkingTokens {
                return host.error(422, "thinking limit reached", logInfo: "answer exhausted thinking budget")
            }
            return host.failed("empty answer")
        }

        emitter.flush(visibleText)
        _ = Frames.phase(.decodeFinished, tokenDelta: UInt32(min(max(0, generatedCount), Int(UInt32.max))))
        return host.ok(
            started: started,
            text: visibleText,
            reasoning: reasoningText,
            promptTokens: promptIDs.count,
            completionTokens: generatedCount,
            finishReason: stoppedByBudget ? "length" : "stop"
        )
    }

    private static func formatInklingPrompt(messages: [Conversation.Message], effortLevel: Int) -> String {
        var out = ""
        var hasSystem = false
        let sysHeader = "<|message_system|><|content_text|>Thinking effort level: \(effortLevel)"
        for msg in messages {
            switch msg.role {
            case "system":
                hasSystem = true
                out += "\(sysHeader)\n\(msg.content)<|end_message|>"
            case "assistant":
                out += "<|message_model|><|content_text|>\(msg.content)<|end_message|>"
            default:
                if !hasSystem {
                    hasSystem = true
                    out += "\(sysHeader)<|end_message|>"
                }
                out += "<|message_user|><|content_text|>\(msg.content)<|end_message|>"
            }
        }
        if !hasSystem {
            out = "\(sysHeader)<|end_message|>" + out
        }
        out += effortLevel == 0
            ? "<|message_model|><|content_thought|><|content_text|>"
            : "<|message_model|><|content_thought|>"
        return out
    }
}
