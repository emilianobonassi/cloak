import CloakDoor
import Foundation
import Testing

@Suite("Consolidated LocalWorkspaceAgent (cloak-agent --profile select_passages)")
struct LocalWorkspaceAgentTests {
    @Test("Seatbelt confinement denies all network egress and all writable paths except /dev/null")
    func confinementDeniesNetworkAndScratch() {
        let profile = LocalWorkspaceAgent.confinement()
        #expect(profile.contains("(deny default)"))
        #expect(!profile.contains("network-outbound"))
        #expect(!profile.contains("network-inbound"))
        #expect(!profile.contains("SCRATCH"))
        #expect(profile.contains(#"(allow file-write* (literal "/dev/null"))"#))
    }

    @Test("Confined cloak-agent handles corpus evidence, missing evidence, invalid IDs, and revocation")
    @MainActor
    func passageSelectionEquivalenceAndGuards() async throws {
        guard let workerPath = ProcessInfo.processInfo.environment["CLOAK_AGENT_WORKER_BIN"],
              FileManager.default.isExecutableFile(atPath: workerPath) else {
            return
        }
        let helper = URL(fileURLWithPath: workerPath)
        let samples: [[String: Any]] = [
            ["index": 1, "text": "For a cracked screen under service plan SP-29z, file a repair ticket with the vendor."],
            ["index": 2, "text": "AG-71a-B extends automatically unless written notice arrives 47 days before the anniversary."],
        ]
        let sampleData = try JSONSerialization.data(withJSONObject: samples)

        // 1. Matching evidence with zero premature disclosure on call 1.
        do {
            let agent = LocalWorkspaceAgent()
            var calls = 0
            var reads = 0
            let selected = try await agent.select(
                question: "How many days before the anniversary must notice arrive?",
                model: "qwen4-local",
                count: samples.count,
                helper: helper,
                valid: {},
                passages: {
                    reads += 1
                    return sampleData
                }
            ) { body in
                calls += 1
                let text = String(decoding: body, as: UTF8.self)
                if calls == 1 {
                    #expect(!text.contains("47 days"))
                    return try Self.completionJSON(toolCalls: [(id: "call_p1", name: "read_passages", args: "{}")])
                }
                #expect(text.contains("47 days"))
                return try Self.completionJSON(content: "[2]")
            }
            #expect(selected == [2])
            #expect(calls == 2)
            #expect(reads == 1)
        }

        // 2. Missing evidence returns empty selection [].
        do {
            let agent = LocalWorkspaceAgent()
            var calls = 0
            let selected = try await agent.select(
                question: "What is the office Wi-Fi password?",
                model: "qwen4-local",
                count: samples.count,
                helper: helper,
                valid: {},
                passages: { sampleData }
            ) { _ in
                calls += 1
                if calls == 1 {
                    return try Self.completionJSON(toolCalls: [(id: "call_p2", name: "read_passages", args: "{}")])
                }
                return try Self.completionJSON(content: "[]")
            }
            #expect(selected.isEmpty)
        }

        // 3. Out-of-range IDs are rejected.
        do {
            let agent = LocalWorkspaceAgent()
            var calls = 0
            await #expect(throws: WorkspaceStop.self) {
                _ = try await agent.select(
                    question: "Bad index test",
                    model: "qwen4-local",
                    count: samples.count,
                    helper: helper,
                    valid: {},
                    passages: { sampleData }
                ) { _ in
                    calls += 1
                    if calls == 1 {
                        return try Self.completionJSON(toolCalls: [(id: "call_p3", name: "read_passages", args: "{}")])
                    }
                    return try Self.completionJSON(content: "[99]")
                }
            }
        }

        // 4. Invented answer without calling read_passages is rejected.
        do {
            let agent = LocalWorkspaceAgent()
            var reads = 0
            await #expect(throws: WorkspaceStop.self) {
                _ = try await agent.select(
                    question: "Skip tool test",
                    model: "qwen4-local",
                    count: samples.count,
                    helper: helper,
                    valid: {},
                    passages: {
                        reads += 1
                        return sampleData
                    }
                ) { _ in
                    try Self.completionJSON(content: "[1]")
                }
            }
            #expect(reads == 0)
        }

        // 5. Mid-run revocation stops before supplying passages.
        do {
            let agent = LocalWorkspaceAgent()
            var allowed = true
            var reads = 0
            await #expect(throws: WorkspaceStop.self) {
                _ = try await agent.select(
                    question: "Revocation test",
                    model: "qwen4-local",
                    count: samples.count,
                    helper: helper,
                    valid: {
                        guard allowed else { throw WorkspaceStop("Policy changed") }
                    },
                    passages: {
                        reads += 1
                        return sampleData
                    }
                ) { _ in
                    allowed = false
                    return try Self.completionJSON(toolCalls: [(id: "call_p5", name: "read_passages", args: "{}")])
                }
            }
            #expect(reads == 0)
        }
    }

    private static func completionJSON(
        content: String = "",
        toolCalls: [(id: String, name: String, args: String)] = []
    ) throws -> Data {
        var msg: [String: Any] = ["role": "assistant", "content": content]
        if !toolCalls.isEmpty {
            msg["tool_calls"] = toolCalls.map {
                [
                    "id": $0.id,
                    "type": "function",
                    "function": ["name": $0.name, "arguments": $0.args],
                ] as [String: Any]
            }
        }
        return try JSONSerialization.data(withJSONObject: [
            "id": "fixture",
            "model": "qwen4-local",
            "choices": [[
                "index": 0,
                "message": msg,
                "finish_reason": toolCalls.isEmpty ? "stop" : "tool_calls",
            ]],
        ])
    }
}
