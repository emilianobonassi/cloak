import CloakChat
import Foundation
import Testing

@Suite("POIDH & Work Isolated Draft Context")
struct PoidhTests {
    @Test("Isolated Work drafts set omitLocalContext and isolate without requiring taskmarketTitle")
    func isolatedDraftFlagAndCodableRoundTrip() throws {
        var ordinary = Conversation()
        #expect(!ordinary.isContextIsolated)
        #expect(!ordinary.isIsolatedLocal)

        ordinary.omitLocalContext = true
        ordinary.llama = true
        #expect(ordinary.taskmarketTitle == nil)
        #expect(ordinary.isContextIsolated)
        #expect(ordinary.isIsolatedLocal)

        let data = try JSONEncoder().encode(ordinary)
        let decoded = try JSONDecoder().decode(Conversation.self, from: data)
        #expect(decoded.omitLocalContext == true)
        #expect(decoded.isContextIsolated)
        #expect(decoded.isIsolatedLocal)
    }

    @Test("Legacy Conversation JSON without omitLocalContext decodes cleanly and preserves Taskmarket isolation")
    func legacyConversationCompatibility() throws {
        let legacyJSON = #"{"id":"00000000-0000-0000-0000-000000000001","created":0,"turns":[]}"#.data(using: .utf8)!
        let legacy = try JSONDecoder().decode(Conversation.self, from: legacyJSON)
        #expect(legacy.omitLocalContext == nil)
        #expect(!legacy.isContextIsolated)

        let falseFlagJSON = #"{"id":"00000000-0000-0000-0000-000000000002","created":0,"turns":[],"omitLocalContext":false,"taskmarketTitle":"Task"}"#.data(using: .utf8)!
        let tm = try JSONDecoder().decode(Conversation.self, from: falseFlagJSON)
        #expect(tm.omitLocalContext == nil)
        #expect(tm.isContextIsolated)
    }

    @Test("Linked cloud continuation from an isolated local draft preserves omitLocalContext")
    func linkedContinuationPreservesIsolation() {
        let turn = Turn(original: "Draft POIDH brief", reworded: nil, answer: "Checklist")
        var source = Conversation(turns: [turn])
        source.omitLocalContext = true
        source.llama = true
        let result = CloudRequestInspector.buildLinkedContinuation(
            question: "Review wording",
            sourceConversation: source,
            sourceTurn: turn
        )
        #expect(result.conversation.omitLocalContext == true)
        #expect(result.conversation.isContextIsolated)
    }
}
