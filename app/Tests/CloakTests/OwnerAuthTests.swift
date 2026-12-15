import CloakControl
import Foundation
import Testing

@Suite("OwnerAuth Signing Re-Auth Gate")
struct OwnerAuthTests {
    @Test("Enforces authentication, reuses 60s grace window, re-prompts on expiry, and surfaces cancellation/failure")
    func graceWindowAndErrorHandling() async throws {
        final class Counter: @unchecked Sendable {
            private let lock = NSLock()
            var prompts: [String] = []
            var nextError: OwnerAuth.Failure?
            var currentTime = Date(timeIntervalSince1970: 1_800_000_000)
            func record(_ reason: String) throws(OwnerAuth.Failure) {
                let err: OwnerAuth.Failure? = lock.withLock {
                    prompts.append(reason)
                    return nextError
                }
                if let err { throw err }
            }
            func setError(_ err: OwnerAuth.Failure?) { lock.withLock { nextError = err } }
            func advance(by seconds: TimeInterval) { lock.withLock { currentTime = currentTime.addingTimeInterval(seconds) } }
            func now() -> Date { lock.withLock { currentTime } }
            func count() -> Int { lock.withLock { prompts.count } }
        }

        let counter = Counter()
        OwnerAuth.invalidateGraceWindow()
        defer { OwnerAuth.invalidateGraceWindow() }

        // 1. Default bypassGrace is true: prompts every time and does NOT seed the grace window.
        try await OwnerAuth.authenticateForSigning(
            reason: "Transfer USDC",
            graceWindow: 60,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 1)

        // Calling again immediately with bypassGrace: false still prompts because bypassGrace: true never updated lastAuthenticatedAt.
        try await OwnerAuth.authenticateForSigning(
            reason: "Opt-in grace seed",
            graceWindow: 60,
            bypassGrace: false,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 2)

        // 2. Second opt-in call within 60s reuses grace window without prompting.
        counter.advance(by: 30)
        try await OwnerAuth.authenticateForSigning(
            reason: "Bridge USDC",
            graceWindow: 60,
            bypassGrace: false,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 2)

        // 2b. A bypassGrace: true call prompts and does NOT extend the existing grace window.
        counter.advance(by: 15)
        try await OwnerAuth.authenticateForSigning(
            reason: "High-value sign",
            graceWindow: 60,
            bypassGrace: true,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 3)

        // 3. Advancing past the original 60s expiry (45 + 16 = 61s) re-prompts even though step 2b ran 16s ago.
        counter.advance(by: 16)
        try await OwnerAuth.authenticateForSigning(
            reason: "Top up Venice",
            graceWindow: 60,
            bypassGrace: false,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 4)

        // 4. invalidateGraceWindow forces immediate re-prompt within grace window.
        OwnerAuth.invalidateGraceWindow()
        try await OwnerAuth.authenticateForSigning(
            reason: "Post-sleep auth",
            graceWindow: 60,
            bypassGrace: false,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 5)

        // 5. Failed / cancelled auth surfaces .cancelled AND invalidates any existing grace window.
        counter.setError(.cancelled)
        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "Cancel check",
                graceWindow: 60,
                bypassGrace: true,
                now: { counter.now() },
                evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
            )
            Issue.record("Expected cancellation error")
        } catch {
            #expect(error == .cancelled)
        }
        #expect(counter.count() == 6)

        counter.setError(nil)
        try await OwnerAuth.authenticateForSigning(
            reason: "Post-cancel must re-prompt",
            graceWindow: 60,
            bypassGrace: false,
            now: { counter.now() },
            evaluator: { reason throws(OwnerAuth.Failure) in try counter.record(reason) }
        )
        #expect(counter.count() == 7)
    }
}
