import Foundation
import FoundationModels

private struct LocalMessage: Decodable {
    let role: String
    let content: String
}

extension Platform {
    static func foundationModel(ask: Bool) async throws {
        let model = SystemLanguageModel.default
        let input = ask ? FileHandle.standardInput.readDataToEndOfFile() : Data()
        switch model.availability {
        case .available:
            if !ask {
                try Event(state: "ready", text: "On this Mac · \(model.contextSize.formatted()) tokens for the conversation and reply").send()
                return
            }
        case .unavailable(let reason):
            let status: Event
            switch reason {
            case .deviceNotEligible:
                status = Event(state: "ineligible", text: "This Mac does not support Apple Intelligence. You can use a model from the library.")
            case .appleIntelligenceNotEnabled:
                status = Event(state: "disabled", text: "Apple Intelligence is off. You can turn it on in System Settings under Apple Intelligence & Siri.")
            case .modelNotReady:
                status = Event(state: "preparing", text: "macOS is preparing the model. Check Apple Intelligence & Siri in System Settings, then try again.")
            @unknown default:
                status = Event(state: "unavailable", text: "Apple Intelligence is unavailable on this Mac. Check again later.")
            }
            try status.send()
            return
        }

        guard let messages = try? JSONDecoder().decode([LocalMessage].self, from: input),
              let question = messages.last, question.role == "user" else {
            throw Notice("Enter a question for Apple Intelligence.")
        }
        // Rebuild this page's completed turns as separate roles. No model choice,
        // instructions, attachments or tools are accepted from the caller.
        let entries = try messages.dropLast().map { message -> Transcript.Entry in
            let text = Transcript.Segment.text(.init(content: message.content))
            switch message.role {
            case "user": return .prompt(.init(segments: [text]))
            case "assistant": return .response(.init(assetIDs: [], segments: [text]))
            default: throw Notice("Start a new on-device conversation.")
            }
        }
        let session = entries.isEmpty ? LanguageModelSession(model: model)
            : LanguageModelSession(model: model, transcript: Transcript(entries: entries))
        do {
            var answer = ""
            var lastSent = ContinuousClock.now
            for try await snapshot in session.streamResponse(to: question.content) {
                try Task.checkCancellation()
                answer = snapshot.content
                if ContinuousClock.now - lastSent >= .milliseconds(45) {
                    try Event(state: "partial", text: answer).send()
                    lastSent = .now
                }
            }
            try Event(state: "finished", text: answer.trimmingCharacters(in: .whitespacesAndNewlines)).send()
        } catch {
            throw Notice(foundationProblem(error))
        }
    }

    private static func foundationProblem(_ error: Error) -> String {
        let full = "This conversation exceeds the on-device model’s limit. Try a shorter question or start fresh."
        let busy = "Apple Intelligence is busy. Try again in a moment."
        let language = "Apple Intelligence does not support this language. Try another language."
        let declined = "Apple Intelligence declined this question."
        let unknown = "Apple Intelligence couldn’t finish the reply. Check availability and try again."
        #if compiler(>=6.4)
        if #available(macOS 27.0, *), let issue = error as? LanguageModelError {
            switch issue {
            case .contextSizeExceeded: return full
            case .rateLimited, .timeout: return busy
            case .unsupportedLanguageOrLocale: return language
            case .refusal, .guardrailViolation: return declined
            default: return unknown
            }
        }
        #endif
        if let issue = error as? LanguageModelSession.GenerationError {
            switch issue {
            case .exceededContextWindowSize: return full
            case .rateLimited, .concurrentRequests: return busy
            case .unsupportedLanguageOrLocale: return language
            case .refusal, .guardrailViolation: return declined
            default: return unknown
            }
        }
        return unknown
    }
}
