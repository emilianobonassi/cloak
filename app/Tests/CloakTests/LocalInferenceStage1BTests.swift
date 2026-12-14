@testable import CloakControl
import CloakFFI
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Synchronization
import Testing

@Suite("Local Inference Stage 1B (Managed mlx-serve Dispatch & Coordination)", .serialized)
struct LocalInferenceStage1BTests {
    private final class StubURLProtocol: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var handler: (@Sendable (URLRequest) throws -> (HTTPURLResponse, [Data]))?

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            guard let handler = Self.handler else {
                client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                return
            }
            do {
                let (response, chunks) = try handler(request)
                client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                for chunk in chunks {
                    client?.urlProtocol(self, didLoad: chunk)
                }
                client?.urlProtocolDidFinishLoading(self)
            } catch {
                client?.urlProtocol(self, didFailWithError: error)
            }
        }

        override func stopLoading() {}
    }

    private static func makeStubSession(
        handler: @escaping @Sendable (URLRequest) throws -> (HTTPURLResponse, [Data])
    ) -> URLSession {
        StubURLProtocol.handler = handler
        let cfg = URLSessionConfiguration.ephemeral
        cfg.protocolClasses = [StubURLProtocol.self]
        return URLSession(configuration: cfg)
    }

    private static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    @Test("MlxServeManagedRuntime.buildChatPayload encodes messages, images, tools, and enforces size ceilings")
    func managedMlxPayloadBuilderEncodesMessagesImagesToolsAndEnforcesLimits() throws {
        // Empty model or messages fails closed.
        #expect(MlxServeManagedRuntime.buildChatPayload(messages: [], servedModelID: "qwen4", streaming: false) == nil)
        #expect(MlxServeManagedRuntime.buildChatPayload(messages: [.user("hi")], servedModelID: "   ", streaming: false) == nil)

        let fakeImgs = (0..<6).map { Data(repeating: UInt8($0 + 1), count: 8) }
        let toolCall = LocalToolCall(id: "call_1", name: "read_file", argumentsJSON: #"{"path":"a.swift"}"#)
        let toolsJSON = #"[{"type":"function","function":{"name":"read_file","parameters":{"type":"object"}}}]"#
        let payloadData = try #require(MlxServeManagedRuntime.buildChatPayload(
            messages: [
                .system("Be concise."),
                .user("Inspect this image.", images: fakeImgs),
                .assistant("Checking.", thinking: "Need file contents", toolCalls: [toolCall]),
                .tool("ok", toolCallID: "call_1"),
            ],
            servedModelID: "mlx-community/Qwen4-35B-A3B-4bit",
            reasoningEffort: .deep,
            toolsJSON: toolsJSON,
            streaming: true
        ))

        let root = try #require(try JSONSerialization.jsonObject(with: payloadData) as? [String: Any])
        #expect(root["model"] as? String == "mlx-community/Qwen4-35B-A3B-4bit")
        #expect(root["stream"] as? Bool == true)
        #expect((root["stream_options"] as? [String: Any])?["include_usage"] as? Bool == true)
        #expect(root["reasoning_effort"] as? String == "high")
        #expect((root["tools"] as? [[String: Any]])?.count == 1)

        let wireMessages = try #require(root["messages"] as? [[String: Any]])
        #expect(wireMessages.count == 4)
        // User multimodal content caps at 4 images + 1 text part = 5 parts.
        let userParts = try #require(wireMessages[1]["content"] as? [[String: Any]])
        #expect(userParts.count == 5)
        #expect(wireMessages[2]["reasoning_content"] as? String == "Need file contents")
        #expect((wireMessages[2]["tool_calls"] as? [[String: Any]])?.count == 1)
        #expect(wireMessages[3]["tool_call_id"] as? String == "call_1")

        // Oversized text request (> 1 MiB) is rejected.
        let huge = String(repeating: "a", count: LocalLlama.maxRequest + 1024)
        #expect(MlxServeManagedRuntime.buildChatPayload(messages: [.user(huge)], servedModelID: "qwen4", streaming: false) == nil)
    }

    @Test("MlxServeManagedRuntime discovers served model ID from /v1/models and parses OpenAI completion JSON")
    func managedMlxDiscoverServedModelIDAndParseCompletion() async throws {
        let base = URL(string: "http://127.0.0.1:41234")!

        let okSession = Self.makeStubSession { req in
            let body = Data(#"{"object":"list","data":[{"id":"  mlx-community/Qwen4-35B-A3B-4bit  "}]}"#.utf8)
            let http = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
            return (http, [body])
        }
        defer { okSession.invalidateAndCancel() }
        let served = await MlxServeManagedRuntime.discoverServedModelID(
            baseURL: base, fallbackModelID: "qwen4-35b-a3b-vmlx", session: okSession
        )
        #expect(served == "mlx-community/Qwen4-35B-A3B-4bit")

        let errSession = Self.makeStubSession { req in
            let http = HTTPURLResponse(url: req.url!, statusCode: 503, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (http, [Data(#"{"status":"loading"}"#.utf8)])
        }
        defer { errSession.invalidateAndCancel() }
        let fallback = await MlxServeManagedRuntime.discoverServedModelID(
            baseURL: base, fallbackModelID: "qwen4-35b-a3b-vmlx", session: errSession
        )
        #expect(fallback == "qwen4-35b-a3b-vmlx")

        let completionJSON = Data(#"""
        {
          "model": "mlx-community/Qwen4-35B-A3B-4bit",
          "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
              "role": "assistant",
              "content": "Running check.",
              "reasoning_content": "Step 1",
              "tool_calls": [{
                "id": "call_7",
                "type": "function",
                "function": {"name": "get_weather", "arguments": "{\"city\":\"NYC\"}"}
              }]
            }
          }]
        }
        """#.utf8)
        let parsed = try #require(MlxServeManagedRuntime.parseCompletion(completionJSON))
        #expect(parsed.text == "Running check.")
        #expect(parsed.thinking == "Step 1")
        #expect(parsed.finishReason == "tool_calls")
        #expect(parsed.toolCalls == [LocalToolCall(id: "call_7", name: "get_weather", argumentsJSON: #"{"city":"NYC"}"#)])
    }

    @Test("MlxServeManagedRuntime.completeLoopback streams SSE with WHATWG EOL, enforces --strict-model-ids, and blocks non-loopback")
    func managedMlxCompleteLoopbackStreamsSSEAndEnforcesStrictModelEcho() async throws {
        let modelID = "mlx-community/Qwen4-35B-A3B-4bit"
        let base = URL(string: "http://127.0.0.1:41235")!
        let body = try #require(MlxServeManagedRuntime.buildChatPayload(messages: [.user("hi")], servedModelID: modelID, streaming: true))

        // 1. Non-loopback host is refused before any network request.
        await #expect(throws: MlxServeManagedError.self) {
            _ = try await MlxServeManagedRuntime.completeLoopback(
                baseURL: URL(string: "http://example.com:8080")!,
                servedModelID: modelID,
                body: body,
                allowTools: false
            )
        }

        // 2. Streaming SSE with \r\n and bare \r delimiters, reasoning_content, and matching model echo succeeds.
        let partials = Mutex<[String]>([])
        let sseSession = Self.makeStubSession { req in
            let http = HTTPURLResponse(
                url: req.url!,
                statusCode: 200,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "text/event-stream"]
            )!
            let c1 = Data("data: {\"id\":\"1\",\"model\":\"\(modelID)\",\"choices\":[{\"delta\":{\"reasoning_content\":\"think \"}}]}\r\n\r\n".utf8)
            let c2 = Data("data: {\"id\":\"1\",\"model\":\"\(modelID)\",\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\r\r".utf8)
            let c3 = Data("data: {\"id\":\"1\",\"model\":\"\(modelID)\",\"choices\":[{\"delta\":{\"content\":\" world\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".utf8)
            return (http, [c1, c2, c3])
        }
        defer { sseSession.invalidateAndCancel() }
        let streamed = try await MlxServeManagedRuntime.completeLoopback(
            baseURL: base,
            servedModelID: modelID,
            body: body,
            allowTools: false,
            session: sseSession,
            onPartial: { text in partials.withLock { $0.append(text) } }
        )
        #expect(streamed.text == "Hello world")
        #expect(streamed.thinking == "think ")
        #expect(streamed.finishReason == "stop")
        let emittedPartials = partials.withLock { $0 }
        #expect(!emittedPartials.isEmpty)
        #expect(emittedPartials.last == "Hello world")
        #expect(emittedPartials.allSatisfy { "Hello world".hasPrefix($0) && !$0.contains("think") })

        // 3. Strict model echo fails closed when server echoes wrong model ID.
        let mismatchSession = Self.makeStubSession { req in
            let http = HTTPURLResponse(
                url: req.url!,
                statusCode: 200,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "application/json"]
            )!
            let reply = Data(#"{"model":"wrong-model","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"hi"}}]}"#.utf8)
            return (http, [reply])
        }
        defer { mismatchSession.invalidateAndCancel() }
        do {
            _ = try await MlxServeManagedRuntime.completeLoopback(
                baseURL: base,
                servedModelID: modelID,
                body: body,
                allowTools: false,
                session: mismatchSession
            )
            Issue.record("Expected strictModelEcho to reject mismatched model ID")
        } catch {
            // Expected fail-closed validation rejection from Rust FFI.
        }

        // 4. HTTP 413 maps cleanly to .requestTooLong and HTTP 400 maps to .clientError.
        let tooLongSession = Self.makeStubSession { req in
            let http = HTTPURLResponse(url: req.url!, statusCode: 413, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (http, [Data()])
        }
        defer { tooLongSession.invalidateAndCancel() }
        await #expect(throws: MlxServeManagedError.requestTooLong) {
            _ = try await MlxServeManagedRuntime.completeLoopback(
                baseURL: base, servedModelID: modelID, body: body, allowTools: false, session: tooLongSession
            )
        }

        let badReqSession = Self.makeStubSession { req in
            let http = HTTPURLResponse(url: req.url!, statusCode: 400, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
            return (http, [Data(#"{"error":{"message":"unknown model"}}"#.utf8)])
        }
        defer { badReqSession.invalidateAndCancel() }
        await #expect(throws: MlxServeManagedError.clientError(400, "unknown model")) {
            _ = try await MlxServeManagedRuntime.completeLoopback(
                baseURL: base, servedModelID: modelID, body: body, allowTools: false, session: badReqSession
            )
        }
    }

    @Test("Supervisor enforces binding MLX engine preference with zero silent fallback across OS, LoRA, and pack states")
    @MainActor func supervisorManagedMlxPreferenceAndBindingBlockReasons() throws {
        let root = try makeCloakTestTempDir("cloak-stage1b-supervisor")
        defer { try? FileManager.default.removeItem(at: root) }
        let layout = Layout(bundle: root.appending(path: "bundle"), support: root.appending(path: "support"))

        let dummyURL = URL(string: "https://example.invalid/model.bin")!
        let lora = Manifest.Model.Adapter(
            name: "qwen-unfiltered",
            label: "Unfiltered",
            file: Manifest.Model.File(path: "lora.safetensors", size: 16, sha256: String(repeating: "c", count: 64), url: dummyURL)
        )
        let vmlxModel = Manifest.Model(name: "qwen4-35b-a3b-vmlx", label: "Qwen4 35B MLX", engine: .vmlx, memory: 20 << 30, files: [], unfilteredLora: lora)
        let llamaModel = Manifest.Model(name: "qwen-rewriter", label: "Qwen Rewriter", engine: .llama, memory: 4 << 30, files: [])

        // Case 1: Manifest without mlx_serve pack.
        let manifestNoPack = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30,
            model: llamaModel.name, answerModels: [llamaModel, vmlxModel], pins: []
        )
        let supNoPack = try Supervisor(manifest: manifestNoPack, layout: layout, cover: { false }, restAfter: { nil })
        // Default preference stays vmlxWorker.
        #expect(supNoPack.preferredMlxEngine() == .vmlxWorker)
        #expect(supNoPack.managedMlxServeBlockReason(for: vmlxModel, supportsPlatform: true) == nil)
        #expect(!supNoPack.usesManagedMlxServe(for: vmlxModel))

        // Explicit user opt-in is strictly binding across every failure mode.
        supNoPack.preferredMlxEngine = { .managedMlxServe }
        let osReason = try #require(supNoPack.managedMlxServeBlockReason(for: vmlxModel, supportsPlatform: false))
        #expect(osReason.contains("26.2"))
        let loraReason = try #require(supNoPack.managedMlxServeBlockReason(for: vmlxModel, lora: lora, supportsPlatform: true))
        #expect(loraReason.contains("Unfiltered LoRA"))
        let noPackReason = try #require(supNoPack.managedMlxServeBlockReason(for: vmlxModel, supportsPlatform: true))
        #expect(noPackReason.contains("runtime pack"))
        // Non-MLX (.llama) models remain unaffected.
        #expect(supNoPack.managedMlxServeBlockReason(for: llamaModel, supportsPlatform: false) == nil)
        #expect(!supNoPack.usesManagedMlxServe(for: llamaModel))

        // Case 2: Manifest with mlx_serve pack — blocks until installed, then unblocks once verified on disk.
        let binBytes = Data("#!/bin/sh\necho ok\n".utf8)
        let libBytes = Data([0x4d, 0x54, 0x4c, 0x42])
        let binPin = Manifest.Pin(part: .mlxServeBinary, path: "mlx_serve/mlx-serve", sha256: Self.sha256Hex(binBytes))
        let libPin = Manifest.Pin(part: .mlxServeMetallib, path: "mlx_serve/mlx.metallib", sha256: Self.sha256Hex(libBytes))
        let pack = Manifest.RuntimePack(
            id: .mlxServe,
            title: "Managed mlx-serve",
            summary: "Optional Apple Silicon macOS 26.2+ runtime.",
            archiveURL: URL(string: "https://example.invalid/mlx-serve.tar.gz")!,
            archiveSize: 1024,
            archiveSHA256: String(repeating: "d", count: 64),
            parts: [.mlxServeBinary, .mlxServeMetallib]
        )
        let manifestWithPack = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30,
            model: llamaModel.name, answerModels: [llamaModel, vmlxModel],
            pins: [binPin, libPin], runtimePacks: [pack]
        )
        let supWithPack = try Supervisor(manifest: manifestWithPack, layout: layout, cover: { false }, restAfter: { nil })
        supWithPack.preferredMlxEngine = { .managedMlxServe }

        let notInstalledReason = try #require(supWithPack.managedMlxServeBlockReason(for: vmlxModel, supportsPlatform: true))
        #expect(notInstalledReason.contains("Install or update"))

        // Install pinned pack files on disk and refresh pack manager.
        let installedBin = layout.installedRuntimeURL(binPin)
        let installedLib = layout.installedRuntimeURL(libPin)
        try FileManager.default.createDirectory(at: installedBin.deletingLastPathComponent(), withIntermediateDirectories: true)
        try binBytes.write(to: installedBin)
        try libBytes.write(to: installedLib)
        supWithPack.runtimePacks.refresh()

        #expect(supWithPack.runtimePacks.state(for: .mlxServe).isReady)
        #expect(supWithPack.managedMlxServeBlockReason(for: vmlxModel, supportsPlatform: true) == nil)
        #expect(supWithPack.managedMlxServeBlockReason(for: vmlxModel, lora: lora, supportsPlatform: true) != nil)
    }

    @Test("Shared MemoryGovernor enforces heavy-slot mutual exclusion and holds lease until computeQuiescent")
    func memoryGovernorFourStateCancellationHoldsHeavyLeaseUntilQuiescent() throws {
        let gov = try CloakFFIHandle(kind: "memory_governor", config: ["heavyIdleTimeoutSecs": 120])
        defer { gov.close() }

        struct AcquireReq: Encodable { let kind, modelId: String; let estimatedBytes: UInt64 }
        struct AcquireRes: Decodable { let blockedByInFlight: String? }
        struct BeginReq: Encodable { let kind, modelId: String }
        struct AdvReq: Encodable { let kind, modelId, phase: String }

        let first: AcquireRes = try gov.call("acquire_heavy", params: AcquireReq(kind: "localChat", modelId: "qwen4-mlx-serve", estimatedBytes: 14 << 30))
        #expect(first.blockedByInFlight == nil)

        // Overlapping heavy model (e.g. vmlx-worker) is blocked while mlx-serve holds the heavy lease.
        let overlap: AcquireRes = try gov.call("acquire_heavy", params: AcquireReq(kind: "localChat", modelId: "qwen4-vmlx", estimatedBytes: 14 << 30))
        #expect(overlap.blockedByInFlight != nil)

        // 4-state cancellation holds the lease across requested -> transportClosed -> engineAcknowledged.
        let _: [String: Bool] = try gov.call("begin_cancel", params: BeginReq(kind: "localChat", modelId: "qwen4-mlx-serve"))
        let _: [String: Bool] = try gov.call("advance_cancel_phase", params: AdvReq(kind: "localChat", modelId: "qwen4-mlx-serve", phase: "transportClosed"))
        let stillBlocked1: AcquireRes = try gov.call("acquire_heavy", params: AcquireReq(kind: "localChat", modelId: "qwen4-vmlx", estimatedBytes: 14 << 30))
        #expect(stillBlocked1.blockedByInFlight != nil)

        let _: [String: Bool] = try gov.call("advance_cancel_phase", params: AdvReq(kind: "localChat", modelId: "qwen4-mlx-serve", phase: "engineAcknowledged"))
        let stillBlocked2: AcquireRes = try gov.call("acquire_heavy", params: AcquireReq(kind: "localChat", modelId: "qwen4-vmlx", estimatedBytes: 14 << 30))
        #expect(stillBlocked2.blockedByInFlight != nil)

        // Reaching computeQuiescent releases the heavy lease so the next engine can proceed.
        let _: [String: Bool] = try gov.call("advance_cancel_phase", params: AdvReq(kind: "localChat", modelId: "qwen4-mlx-serve", phase: "computeQuiescent"))
        let afterQuiescent: AcquireRes = try gov.call("acquire_heavy", params: AcquireReq(kind: "localChat", modelId: "qwen4-vmlx", estimatedBytes: 14 << 30))
        #expect(afterQuiescent.blockedByInFlight == nil)
    }

    @Test("waitForExitOrTimeout sleeps without busy-spinning and does not hang on SIGKILL escalation when outer task is cancelled")
    func waitForExitOrTimeoutDoesNotBusySpinOrHangUnderCancelledTask() async {
        // Case 1: Hung process under an already-cancelled caller task sleeps for timeout and returns false promptly.
        let (hungStream, hungCont) = AsyncStream.makeStream(of: Int32.self)
        let hungExit = Task<Int32, Never> {
            var code: Int32 = -1
            for await c in hungStream { code = c }
            return code
        }
        defer {
            hungCont.yield(-9)
            hungCont.finish()
        }

        let cancelledTimeoutTask = Task< (Bool, Duration), Never > {
            withUnsafeCurrentTask { $0?.cancel() }
            let start = ContinuousClock.now
            let exited = await MlxServeManagedRuntime.waitForExitOrTimeout(exitTask: hungExit, timeout: .milliseconds(80))
            return (exited, start.duration(to: .now))
        }
        let (hungExited, hungElapsed) = await cancelledTimeoutTask.value
        #expect(!hungExited)
        #expect(hungElapsed >= .milliseconds(50))
        #expect(hungElapsed < .seconds(2))

        // Case 2: Prompt graceful exit under a cancelled caller task returns true without waiting for timeout.
        let (fastStream, fastCont) = AsyncStream.makeStream(of: Int32.self)
        let fastExit = Task<Int32, Never> {
            var code: Int32 = -1
            for await c in fastStream { code = c }
            return code
        }
        Task {
            try? await Task.sleep(for: .milliseconds(20))
            fastCont.yield(0)
            fastCont.finish()
        }
        let cancelledFastTask = Task< (Bool, Duration), Never > {
            withUnsafeCurrentTask { $0?.cancel() }
            let start = ContinuousClock.now
            let exited = await MlxServeManagedRuntime.waitForExitOrTimeout(exitTask: fastExit, timeout: .seconds(5))
            return (exited, start.duration(to: .now))
        }
        let (fastExited, fastElapsed) = await cancelledFastTask.value
        #expect(fastExited)
        #expect(fastElapsed < .seconds(2))
    }

    @Test("Supervisor monotonic snapshot generation rejects stale out-of-order callbacks after unloadLocalModels")
    @MainActor func supervisorMonotonicSnapshotGenerationRejectsStaleCallbacksAfterUnload() throws {
        let root = try makeCloakTestTempDir("cloak-stage1b-snapshot-gen")
        defer { try? FileManager.default.removeItem(at: root) }
        let layout = Layout(bundle: root.appending(path: "bundle"), support: root.appending(path: "support"))
        let vmlxModel = Manifest.Model(name: "qwen4-35b-a3b-vmlx", label: "Qwen4 35B MLX", engine: .vmlx, memory: 20 << 30, files: [])
        let llamaModel = Manifest.Model(name: "qwen-rewriter", label: "Qwen Rewriter", engine: .llama, memory: 4 << 30, files: [])
        let manifest = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30,
            model: llamaModel.name, answerModels: [llamaModel, vmlxModel], pins: []
        )
        let supervisor = try Supervisor(manifest: manifest, layout: layout, cover: { false }, restAfter: { nil })

        let staleGen = supervisor.managedMlxServe.bumpStateGeneration()
        let loadingSnap = MlxServeManagedRuntime.RuntimeSnapshot(
            modelID: vmlxModel.name, pid: 4242, estimatedBytes: vmlxModel.memory, isLoading: true, baseURL: nil
        )
        supervisor.applyManagedMlxState(generation: staleGen, snapshot: loadingSnap)
        #expect(supervisor.loadingLocalModel == "Qwen4 35B MLX · mlx-serve")

        // Synchronous unload clears snapshot and bumps generation clock past staleGen.
        supervisor.unloadLocalModels()
        #expect(supervisor.loadingLocalModel == nil)
        #expect(supervisor.loadedLocalModel == nil)

        // Late out-of-order MainActor delivery carrying staleGen must be ignored.
        supervisor.applyManagedMlxState(generation: staleGen, snapshot: loadingSnap)
        #expect(supervisor.loadingLocalModel == nil)
        #expect(supervisor.loadedLocalModel == nil)

        // Newer generation after unload is accepted cleanly.
        let freshGen = supervisor.managedMlxServe.bumpStateGeneration()
        let readySnap = MlxServeManagedRuntime.RuntimeSnapshot(
            modelID: vmlxModel.name, pid: 4243, estimatedBytes: vmlxModel.memory, isLoading: false,
            baseURL: URL(string: "http://127.0.0.1:41234")
        )
        supervisor.applyManagedMlxState(generation: freshGen, snapshot: readySnap)
        #expect(supervisor.loadedLocalModel?.label == "Qwen4 35B MLX · mlx-serve")
        #expect(supervisor.loadedLocalModel?.pid == 4243)
    }
}
