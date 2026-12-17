import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
@testable import CloakSupervisor
import CryptoKit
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
        #expect(!profile.contains("mach-bootstrap"))
        #expect(!profile.contains("SCRATCH"))
        #expect(profile.contains(#"(allow file-write* (literal "/dev/null"))"#))
    }

    @Test("Manifest agentWorker pin resolves ../Helpers/cloak-agent and agent_patch_apply requires ApprovalBindingV3")
    func agentWorkerPinAndApprovalContract() async throws {
        #expect(Manifest.Part.agentWorker.rawValue == "agent_worker")
        #expect(Manifest.Part.agentWorker.installPermissions == 0o755)
        #expect(WorkProposal.v3RequiredOperationIds.contains("agent_patch_apply"))

        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-pin-test-\(UUID().uuidString)")
        let resources = tmp.appending(path: "Contents/Resources")
        let helpers = tmp.appending(path: "Contents/Helpers")
        let support = tmp.appending(path: "Support")
        try FileManager.default.createDirectory(at: resources, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }

        let helperURL = helpers.appending(path: "cloak-agent")
        let bytes = Data("synthetic-cloak-agent-binary".utf8)
        try bytes.write(to: helperURL)
        let digest = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        let pin = Manifest.Pin(part: .agentWorker, path: "../Helpers/cloak-agent", sha256: digest)
        let layout = Layout(bundle: resources, support: support)

        #expect(layout.bundledURL(pin).standardizedFileURL == helperURL.standardizedFileURL)
        #expect(layout.isBundled(pin))
        let (okFinding, okFailure) = await Checks.pinCheck(pin, at: layout.url(pin))
        #expect(okFinding.passed)
        #expect(okFailure == nil)

        try Data("tampered-binary".utf8).write(to: helperURL)
        let (badFinding, badFailure) = await Checks.pinCheck(pin, at: layout.url(pin))
        #expect(!badFinding.passed)
        #expect(badFailure?.reason == .partChanged)
    }

    @Test("CloakFFI agent.capabilities, choose_sample, observe, and clear manage Juniper Pottery cleanly")
    func ffiAgentSampleLifecycleRoundTrip() throws {
        struct Caps: Decodable {
            let memoryOnly: Bool
            let conversationSaved: Bool
            let maxToolCalls: UInt32
        }
        struct ChooseSample: Encodable {
            let pinnedModel: String
            let modelLabel: String
        }
        struct Snap: Decodable {
            let generation: UInt64
            let revision: UInt64
            let phase: String
            let projectRoot: String?
            let projectName: String?
            let isSampleProject: Bool
            let sampleFiles: [String]
            let suggestedPrompt: String?
        }

        let caps: Caps = try CloakFFI.invoke("agent.capabilities")
        #expect(caps.memoryOnly)
        #expect(!caps.conversationSaved)
        #expect(caps.maxToolCalls == 8)

        let chosen: Snap = try CloakFFI.invoke(
            "agent.choose_sample",
            params: ChooseSample(pinnedModel: "qwen4-local", modelLabel: "Qwen4 Local")
        )
        #expect(chosen.phase == "ready")
        #expect(chosen.revision >= 1)
        #expect(chosen.isSampleProject)
        #expect(chosen.projectName == "Juniper Pottery")
        #expect(chosen.sampleFiles == ["index.md", "workshop.md"])
        #expect(chosen.suggestedPrompt?.contains("workshop time") == true)
        let root = try #require(chosen.projectRoot)
        #expect(FileManager.default.fileExists(atPath: root))

        let observed: Snap = try CloakFFI.invoke("agent.observe")
        #expect(observed.projectName == "Juniper Pottery")
        #expect(observed.generation == chosen.generation)
        #expect(observed.revision == chosen.revision)

        let cleared: Snap = try CloakFFI.invoke("agent.clear")
        #expect(cleared.phase == "empty")
        #expect(cleared.generation > chosen.generation)
        #expect(cleared.projectRoot == nil)
        #expect(!FileManager.default.fileExists(atPath: root))
    }

    @Test("Built-in LocalLlama wire contract preserves tools_json, tool_calls, and tool_call_id")
    func localLlamaStructuredToolsRoundTrip() throws {
        let reqBody = try JSONSerialization.data(withJSONObject: [
            "model": "qwen3.5-9b",
            "tools": [[
                "type": "function",
                "function": [
                    "name": "read_file",
                    "description": "Read a project file",
                    "parameters": [
                        "type": "object",
                        "properties": ["path": ["type": "string"]],
                        "required": ["path"],
                    ],
                ],
            ]],
            "messages": [
                ["role": "system", "content": "Use tools to inspect files."],
                ["role": "user", "content": "Read README.md"],
                [
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [[
                        "id": "call_read_1",
                        "type": "function",
                        "function": [
                            "name": "read_file",
                            "arguments": #"{"path":"README.md"}"#,
                        ],
                    ]],
                ],
                [
                    "role": "tool",
                    "tool_call_id": "call_read_1",
                    "content": #"{"path":"README.md","content":"Run npm test."}"#,
                ],
            ],
        ])

        let parsed = LocalOpenAIRequest.parse(
            from: reqBody,
            supportsVision: false,
            supportsTools: true
        )
        let toolsJSON = try #require(parsed.toolsJSON)
        #expect(toolsJSON.contains("read_file"))
        #expect(parsed.messages.count == 4)
        #expect(parsed.messages[0].role == "system")
        #expect(parsed.messages[2].toolCalls.count == 1)
        #expect(parsed.messages[2].toolCalls[0].id == "call_read_1")
        #expect(parsed.messages[3].role == "tool")
        #expect(parsed.messages[3].toolCallID == "call_read_1")

        let wire = try #require(
            LocalLlama.request(parsed.messages, reasoningEffort: nil, toolsJSON: toolsJSON)
        )
        let wireObj = try #require(
            try JSONSerialization.jsonObject(with: wire) as? [String: Any]
        )
        #expect((wireObj["tools_json"] as? String)?.contains("read_file") == true)

        let replyJSON = try Self.completionJSON(
            content: "",
            toolCalls: [(id: "call_read_2", name: "read_file", args: #"{"path":"package.json"}"#)]
        )
        let answer = try #require(LocalLlama.answer(replyJSON))
        #expect(answer.finishReason == "tool_calls")
        #expect(answer.toolCalls.count == 1)
        #expect(answer.toolCalls[0].id == "call_read_2")
        #expect(answer.toolCalls[0].name == "read_file")
        #expect(answer.toolCalls[0].argumentsJSON.contains("package.json"))
    }

    @Test("Door internal project-agent token enforces POST /v1/responses + project_agent policy even when apps paused")
    @MainActor
    func internalProjectAgentTokenStrictlyScoped() async throws {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "cloak-agent-token-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }

        let key = SymmetricKey(size: .bits256)
        let localModels = Data(#"{"object":"list","data":[{"id":"qwen4-local","object":"model"}]}"#.utf8)
        let localReply = Data(
            #"{"id":"cmpl_1","object":"chat.completion","model":"qwen4-local","choices":[{"index":0,"message":{"role":"assistant","content":"pnpm test"},"finish_reason":"stop"}]}"#
                .utf8
        )
        let standIn = PayTests.StandIn(answers: [:])
        let door = Door(
            file: folder.appending(path: "apps"),
            wallet: folder.appending(path: "wallet"),
            parts: Door.Parts(
                reword: { texts throws(RewriteStop) in texts },
                queue: PayQueue(line: standIn.line),
                exchange: { _, _ in throw POSIXError(.EIO) },
                wallet: { nil },
                key: { Data() },
                sealing: { key },
                macRoute: { .local },
                localModels: { localModels },
                localComplete: { _ in localReply }
            ),
            port: { 0 }
        )
        await door.open()
        defer { Task { await door.close() } }
        try #require(door.state == Door.State.open)

        door.setPaused(true)
        let token = door.registerInternalProjectAgentToken()
        let auth = "Authorization: Bearer \(token)"

        let wrongPath = try await cloakTestHTTPPost(
            port: door.port,
            path: "/v1/chat/completions",
            apiKeyHeader: auth,
            extraHeaders: ["X-Cloak-Agent-Policy": "project_agent"],
            body: #"{"model":"qwen4-local","messages":[{"role":"user","content":"hi"}]}"#
        )
        #expect(wrongPath.status == 401)

        let missingPolicy = try await cloakTestHTTPPost(
            port: door.port,
            path: "/v1/responses",
            apiKeyHeader: auth,
            body: #"{"model":"qwen4-local","input":"hi"}"#
        )
        #expect(missingPolicy.status == 401)

        let allowed = try await cloakTestHTTPPost(
            port: door.port,
            path: "/v1/responses",
            apiKeyHeader: auth,
            extraHeaders: ["X-Cloak-Agent-Policy": "project_agent"],
            body: #"{"model":"qwen4-local","input":"hi"}"#
        )
        #expect(allowed.status == 200)
        #expect(allowed.body.contains("pnpm test"))
        await door.close()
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
