@testable import CloakChat
import CryptoKit
import Foundation
import Testing

@Suite("Main Branch Reliability Review Regressions")
struct MainReliabilityReviewTests {
    @Test("Conversation preserves compaction fields across JSON and sealed store reload and respects resumed boundary")
    func conversationPreservesCompactionStateAcrossEncodeDecodeAndStoreReload() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-compact-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let t1 = Turn(original: "Outline the vault format", reworded: nil, answer: "Use ChaChaPoly per file.")
        let t2 = Turn(original: "Add compaction checkpoints", reworded: nil, answer: "Store summary and turn boundary.")
        let t3 = Turn(original: "Keep recent context verbatim", reworded: nil, answer: "Retain turns after the boundary.")
        let t4 = Turn(original: "What changed in the latest turn?", reworded: nil, answer: nil)

        var original = Conversation(turns: [t1, t2, t3, t4])
        original.llama = true
        original.compactedSummary = "Vault uses per-file ChaChaPoly and saves compaction checkpoints."
        original.compactedThroughTurnID = t2.id
        original.compactedTurnCount = 2

        let encoded = try JSONEncoder().encode(original)
        let decoded = try JSONDecoder().decode(Conversation.self, from: encoded)
        #expect(decoded.compactedSummary == original.compactedSummary)
        #expect(decoded.compactedThroughTurnID == t2.id)
        #expect(decoded.compactedTurnCount == 2)
        #expect(decoded == original)

        let store = ConversationStore(folder: dir, key: SymmetricKey(size: .bits256))
        try store.save(original)
        let entries = try store.load()
        guard case .conversation(let reloaded)? = entries.first else {
            Issue.record("Expected sealed conversation to reload cleanly")
            return
        }

        #expect(reloaded.compactedSummary == original.compactedSummary)
        #expect(reloaded.compactedThroughTurnID == t2.id)
        #expect(reloaded.compactedTurnCount == 2)
        #expect(reloaded.activeTurnStartIndex == 2)
        #expect(
            reloaded.compactedCheckpointHeader
                == "[Compacted checkpoint of 2 earlier turns]\nVault uses per-file ChaChaPoly and saves compaction checkpoints."
        )

        // Resumed prompt construction for t4 (index 3) skips compacted turns t1 & t2 and retains only t3.
        let promptPriorTurns = Array(reloaded.turns[min(reloaded.activeTurnStartIndex, 3)..<3])
        #expect(promptPriorTurns.map(\.id) == [t3.id])

        // Legacy payload without compaction keys remains decodable with boundary at 0.
        var uncompacted = Conversation(turns: [t1, t2])
        uncompacted.llama = true
        let legacyDecoded = try JSONDecoder().decode(Conversation.self, from: try JSONEncoder().encode(uncompacted))
        #expect(legacyDecoded.compactedSummary == nil)
        #expect(legacyDecoded.compactedThroughTurnID == nil)
        #expect(legacyDecoded.compactedTurnCount == nil)
        #expect(legacyDecoded.compactedCheckpointHeader == nil)
        #expect(legacyDecoded.activeTurnStartIndex == 0)

        // Missing or blank summary refuses to skip turns silently.
        var summaryless = reloaded
        summaryless.compactedSummary = "   \n  "
        #expect(summaryless.compactedCheckpointHeader == nil)
        #expect(summaryless.activeTurnStartIndex == 0)
    }

    @Test("Reopening two persisted draft-only chats keeps both visible and prevents blank-chat reuse")
    func persistedDraftOnlyChatsRemainVisibleAndAreNeverReusedAsBlankAfterReopen() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-drafts-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        var draftA = Conversation(created: Date(timeIntervalSince1970: 1_700_000_100))
        draftA.draft = "Compare offline RAG chunk sizes"
        var draftB = Conversation(created: Date(timeIntervalSince1970: 1_700_000_200))
        draftB.draft = "Review Taskmarket settlement flow"

        let store = ConversationStore(folder: dir, key: SymmetricKey(size: .bits256))
        try store.save(draftA)
        try store.save(draftB)

        // Simulate app reopen: empty suspendedDrafts, nothing selected yet.
        let reloaded = try store.load().compactMap { entry -> Conversation? in
            if case .conversation(let conv) = entry { return conv }
            return nil
        }.sorted { $0.created > $1.created }
        #expect(reloaded.map(\.id) == [draftB.id, draftA.id])

        for conv in reloaded {
            #expect(conv.hasPersistedDraft)
            #expect(conv.hasUnsentDraft(selectedID: nil, selectedDraft: ""))
            #expect(!conv.isReusableAsBlankChat(selectedID: nil, selectedDraft: ""))
        }

        // Both persisted draft-only chats remain visible in the sidebar, and neither is reused for New Chat.
        let visibleOnOpen = reloaded.filter { !$0.isReusableAsBlankChat(selectedID: nil, selectedDraft: "") }
        #expect(visibleOnOpen.map(\.id) == [draftB.id, draftA.id])
        #expect(reloaded.first(where: { $0.isReusableAsBlankChat(selectedID: nil, selectedDraft: "") }) == nil)

        // Selecting draftA with its loaded draft keeps both visible and non-reusable.
        let visibleWhileEditingA = reloaded.filter {
            !$0.isReusableAsBlankChat(selectedID: draftA.id, selectedDraft: draftA.draft ?? "")
        }
        #expect(visibleWhileEditingA.map(\.id) == [draftB.id, draftA.id])

        // Clearing the live composer while draftA is selected is authoritative for draftA,
        // while non-selected draftB stays protected by its persisted draft.
        #expect(!reloaded[1].hasUnsentDraft(selectedID: draftA.id, selectedDraft: "   "))
        #expect(reloaded[1].isReusableAsBlankChat(selectedID: draftA.id, selectedDraft: "   "))
        #expect(reloaded[0].hasUnsentDraft(selectedID: draftA.id, selectedDraft: "   "))
        #expect(!reloaded[0].isReusableAsBlankChat(selectedID: draftA.id, selectedDraft: "   "))

        // Whitespace-only persisted drafts do not block reuse.
        var blankDraft = Conversation()
        blankDraft.draft = "  \n\t "
        #expect(!blankDraft.hasPersistedDraft)
        #expect(!blankDraft.hasUnsentDraft(selectedID: nil, selectedDraft: ""))
        #expect(blankDraft.isReusableAsBlankChat(selectedID: nil, selectedDraft: ""))
    }
}
