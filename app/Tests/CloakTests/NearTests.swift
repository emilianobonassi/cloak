import CloakChat
import CryptoKit
import Foundation
import os
import Testing

/// Proof before sending, in NEAR mode: the `ask` line Cloak writes to the
/// helper carries exactly the freshness chosen, in seconds, as the age of a
/// check the helper may use instead of checking again, and the route chosen.
/// The helper is a stand-in script, pinned as the real one is, that keeps
/// the line it reads and answers as the real one does. A test-only key and
/// folder; never the keychain, never the network.
struct NearTests {
    static let cases: [(ProofFreshness, NearRoute, [String: String])] = [
        (.everyMessage, .direct, ["via": "direct"]),
        (
            .tenMinutes, .tor(socket: "/tmp/cloak-tor.test/socks", service: "near-id", intel: "intel-id"),
            ["via": "tor", "socket": "/tmp/cloak-tor.test/socks", "service_identity": "near-id", "intel_identity": "intel-id"]
        ),
        (.oneHour, .direct, ["via": "direct"]),
    ]

    static let answer = #"""
        {"answer":"replied","sent":true,"proof":{"passed_at":1795125440,"model_servers":1,"gpus":8,"model_key":"00","gateway_tls_key_sha256":"ff"},"reply":{"choices":[{"index":0,"message":{"role":"assistant","content":"\n\npong"},"finish_reason":"stop"}]}}
        """#

    @Test(arguments: cases)
    func askLineCarriesFreshnessAndRoute(freshness: ProofFreshness, route: NearRoute, expected: [String: String]) async throws {
        let folder = URL(filePath: "/tmp").appending(path: "cloak-near-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let kept = folder.appending(path: "line")
        let helper = folder.appending(path: "cloak-near")
        let script = """
            #!/bin/sh
            IFS= read -r line
            printf '%s\\n' "$line" > '\(kept.path)'
            printf '%s\\n' '\(Self.answer)'
            """
        try Data(script.utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: helper.path)
        let sha256 = SHA256.hash(data: try Data(contentsOf: helper)).map { String(format: "%02x", $0) }.joined()
        let near = Near(helper: helper, sha256: sha256)
        defer { near.stop() }
        let turn = Turn(original: "ping", reworded: nil)

        let answered = try await near.ask(
            route: route, proofAge: freshness, key: { "sk-test" }, turn: turn.id, in: Conversation(turns: [turn]))

        #expect(answered.text == "pong")
        let line = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: kept)) as? [String: Any])
        #expect(line["request"] as? String == "ask")
        #expect(line["proof_age"] as? Int == freshness.rawValue)
        #expect(line["route"] as? [String: String] == expected)
        #expect(answered.proof.tlsProtocol == nil)
        #expect(answered.proof.isHybridPostQuantumTLS == false)
    }

    @Test
    func checkLineDecodesLocalNegotiatedTLSMetadata() async throws {
        let folder = URL(filePath: "/tmp").appending(path: "cloak-near-tls-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let helper = folder.appending(path: "cloak-near")
        let response = #"""
            {"answer":"passed","sent":false,"proof":{"passed_at":1795125440,"model_servers":2,"gpus":8,"model_key":"00","gateway_tls_key_sha256":"ff","tls_protocol":"TLS 1.3","tls_cipher_suite":"TLS13_AES_256_GCM_SHA384","tls_key_exchange":"X25519MLKEM768"}}
            """#
        let script = """
            #!/bin/sh
            IFS= read -r _line
            printf '%s\\n' '\(response)'
            """
        try Data(script.utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: helper.path)
        let sha256 = SHA256.hash(data: try Data(contentsOf: helper)).map { String(format: "%02x", $0) }.joined()
        let near = Near(helper: helper, sha256: sha256)
        defer { near.stop() }

        let proof = try await near.check(route: .direct, proofAge: .everyMessage)

        #expect(proof.modelServers == 2)
        #expect(proof.gpus == 8)
        #expect(proof.tlsProtocol == "TLS 1.3")
        #expect(proof.tlsCipherSuite == "TLS13_AES_256_GCM_SHA384")
        #expect(proof.tlsKeyExchange == "X25519MLKEM768")
        #expect(proof.isHybridPostQuantumTLS == true)
        #expect(proof.tlsSummary == "TLS 1.3 · X25519MLKEM768")
    }

    @Test func sanitizedChatPayloadStripsUncoveredFieldsForConnectedApps() throws {
        let raw = Data(#"""
        {
          "model": "claude-sonnet-4-6",
          "stream": true,
          "temperature": 0.2,
          "max_tokens": 512,
          "top_k": 40,
          "stream_options": {"include_usage": true},
          "reasoning_effort": "high",
          "metadata": {"session": "abc"},
          "user": "dev-1",
          "messages": [
            {"role": "system", "content": "Be concise.", "cache_control": {"type": "ephemeral"}},
            {"role": "user", "content": "Check repo", "extra_field": 123}
          ],
          "tools": [
            {"type": "web_search", "name": "server_search"},
            {
              "type": "function",
              "function": {
                "name": "read_file",
                "description": "Reads a file",
                "parameters": {"type": "object", "properties": {"path": {"type": "string"}}},
                "strict": true,
                "unsupported_fn_key": "drop-me"
              }
            }
          ],
          "tool_choice": {"type": "function", "function": {"name": "read_file", "extra": true}}
        }
        """#.utf8)

        let clean = try Near.sanitizedChatPayload(from: raw)
        #expect(clean["model"] as? String == Near.model)
        #expect(clean["stream"] as? Bool == false)
        #expect(clean["max_tokens"] as? Int == 512)
        #expect(clean["temperature"] as? Double == 0.2)
        // Uncovered client extensions stripped so cloak-near strict E2EE sealing succeeds.
        #expect(clean["top_k"] == nil)
        #expect(clean["stream_options"] == nil)
        #expect(clean["reasoning_effort"] == nil)
        #expect(clean["metadata"] == nil)
        #expect(clean["user"] == nil)

        let msgs = try #require(clean["messages"] as? [[String: Any]])
        #expect(msgs.count == 2)
        #expect(msgs[0]["cache_control"] == nil)
        #expect(msgs[1]["extra_field"] == nil)

        let tools = try #require(clean["tools"] as? [[String: Any]])
        #expect(tools.count == 1)
        let fn = try #require(tools[0]["function"] as? [String: Any])
        #expect(fn["name"] as? String == "read_file")
        #expect(fn["strict"] as? Bool == true)
        #expect(fn["unsupported_fn_key"] == nil)

        let choice = try #require(clean["tool_choice"] as? [String: Any])
        let choiceFn = try #require(choice["function"] as? [String: Any])
        #expect(choiceFn["name"] as? String == "read_file")
        #expect(choiceFn["extra"] == nil)

        let streamClean = try Near.sanitizedChatPayload(from: raw, stream: true)
        #expect(streamClean["stream"] as? Bool == true)
        let streamOpts = try #require(streamClean["stream_options"] as? [String: Any])
        #expect(streamOpts["include_usage"] as? Bool == true)
    }

    @Test func askStreamAndCompleteStreamDecodeIncrementalChunksAndSignature() async throws {
        let folder = URL(filePath: "/tmp").appending(path: "cloak-near-stream-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let kept = folder.appending(path: "line")
        let helper = folder.appending(path: "cloak-near")
        let chunk0 = #"{"answer":"chunk","chunk":{"id":"chatcmpl-s1","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[{"index":0,"delta":{"role":"assistant","content":"Hel"},"finish_reason":null}]}}"#
        let chunk1 = #"{"answer":"chunk","chunk":{"id":"chatcmpl-s1","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[{"index":0,"delta":{"content":"lo!"},"finish_reason":"stop"}]}}"#
        let chunk2 = #"{"answer":"chunk","chunk":{"id":"chatcmpl-s1","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[],"usage":{"prompt_tokens":9,"completion_tokens":3,"total_tokens":12}}}"#
        let done = #"{"answer":"replied","sent":true,"proof":{"passed_at":1795125440,"model_servers":2,"gpus":8,"model_key":"00","gateway_tls_key_sha256":"ff","tls_protocol":"TLS 1.3","tls_key_exchange":"X25519MLKEM768"},"chunk_count":3,"signature":{"status":"verified","kind":"provider_tee","chat_id":"chatcmpl-s1","signing_algo":"ed25519","signing_address":"aa","request_hash":"11","response_hash":"22"}}"#
        let script = """
            #!/bin/sh
            while IFS= read -r line; do
              printf '%s\\n' "$line" > '\(kept.path)'
              printf '%s\\n' '\(chunk0)'
              printf '%s\\n' '\(chunk1)'
              printf '%s\\n' '\(chunk2)'
              printf '%s\\n' '\(done)'
            done
            """
        try Data(script.utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: helper.path)
        let sha256 = SHA256.hash(data: try Data(contentsOf: helper)).map { String(format: "%02x", $0) }.joined()
        let near = Near(helper: helper, sha256: sha256)
        defer { near.stop() }

        let turn = Turn(original: "hi", reworded: nil)
        let deltas = OSAllocatedUnfairLock(initialState: [String]())
        let answered = try await near.askStream(
            route: .direct, proofAge: .tenMinutes, key: { "sk-test" }, turn: turn.id,
            in: Conversation(turns: [turn]), requireSignature: true,
            onDelta: { piece in deltas.withLock { $0.append(piece) } }
        )
        #expect(answered.text == "Hello!")
        #expect(deltas.withLock { $0 } == ["Hel", "lo!"])
        #expect(answered.tokens == Tokens(input: 9, output: 3))
        #expect(answered.signature?.kind == .providerTee)
        #expect(answered.proof.isHybridPostQuantumTLS == true)

        let rawReq = Data(#"{"model":"Qwen/Qwen3.8-27B","messages":[{"role":"user","content":"hi"}],"stream":true}"#.utf8)
        let streamedChunks = OSAllocatedUnfairLock(initialState: [Data]())
        let streamRes = try await near.completeStream(
            route: .direct, proofAge: .tenMinutes, key: { "sk-test" }, body: rawReq, requireSignature: true,
            onChunk: { data in streamedChunks.withLock { $0.append(data) } }
        )
        #expect(streamedChunks.withLock { $0.count } == 3)
        #expect(streamRes.signature?.kind == .providerTee)
        let sentLine = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: kept)) as? [String: Any])
        #expect(sentLine["request"] as? String == "ask_stream")
    }

    @Test func requireSignatureWithholdsAllChunksOnVerificationFailure() async throws {
        let folder = URL(filePath: "/tmp").appending(path: "cloak-near-sigfail-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let helper = folder.appending(path: "cloak-near")
        let chunk = #"{"answer":"chunk","chunk":{"id":"chatcmpl-bad","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[{"index":0,"delta":{"role":"assistant","content":"LEAKED"},"finish_reason":"stop"}]}}"#
        let stopped = #"{"answer":"stopped","sent":true,"stop":"reply","text":"the reply was refused: response signature failed verification: bad sig"}"#
        let script = """
            #!/bin/sh
            while IFS= read -r _line; do
              printf '%s\\n' '\(chunk)'
              printf '%s\\n' '\(stopped)'
            done
            """
        try Data(script.utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: helper.path)
        let sha256 = SHA256.hash(data: try Data(contentsOf: helper)).map { String(format: "%02x", $0) }.joined()
        let near = Near(helper: helper, sha256: sha256)
        defer { near.stop() }

        let deltas = OSAllocatedUnfairLock(initialState: [String]())
        let turn = Turn(original: "hi", reworded: nil)
        do {
            _ = try await near.askStream(
                route: .direct, proofAge: .tenMinutes, key: { "sk-test" }, turn: turn.id,
                in: Conversation(turns: [turn]), requireSignature: true,
                onDelta: { piece in deltas.withLock { $0.append(piece) } }
            )
            Issue.record("expected signature failure stop")
        } catch let stop as NearStop {
            #expect(stop.signatureFailure == .invalid)
        }
        #expect(deltas.withLock { $0 }.isEmpty, "requireSignature=true must withhold all deltas until signature passes")

        let streamedChunks = OSAllocatedUnfairLock(initialState: [Data]())
        let rawReq = Data(#"{"model":"Qwen/Qwen3.8-27B","messages":[{"role":"user","content":"hi"}],"stream":true}"#.utf8)
        do {
            _ = try await near.completeStream(
                route: .direct, proofAge: .tenMinutes, key: { "sk-test" }, body: rawReq, requireSignature: true,
                onChunk: { d in streamedChunks.withLock { $0.append(d) } }
            )
            Issue.record("expected signature failure stop")
        } catch let stop as NearStop {
            #expect(stop.signatureFailure == .invalid)
        }
        #expect(streamedChunks.withLock { $0 }.isEmpty, "requireSignature=true must withhold all SSE chunks until signature passes")
    }

    @Test func detachedStreamDoesNotBlockActorCheckAndCancelsCleanly() async throws {
        let folder = URL(filePath: "/tmp").appending(path: "cloak-near-cancel-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let helper = folder.appending(path: "cloak-near")
        let chunk = #"{"answer":"chunk","chunk":{"id":"chatcmpl-slow","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[{"index":0,"delta":{"role":"assistant","content":"Hi"},"finish_reason":null}]}}"#
        let passed = #"{"answer":"passed","sent":false,"proof":{"passed_at":1795125440,"model_servers":1,"gpus":8,"model_key":"00","gateway_tls_key_sha256":"ff"}}"#
        let script = """
            #!/bin/sh
            while IFS= read -r line; do
              case "$line" in
                *'"request":"check"'*)
                  printf '%s\\n' '\(passed)'
                  ;;
                *)
                  printf '%s\\n' '\(chunk)'
                  exec sleep 30
                  ;;
              esac
            done
            """
        try Data(script.utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: helper.path)
        let sha256 = SHA256.hash(data: try Data(contentsOf: helper)).map { String(format: "%02x", $0) }.joined()
        let near = Near(helper: helper, sha256: sha256)
        defer { near.stop() }

        let (gotStream, gotCont) = AsyncStream<Void>.makeStream()
        let turn = Turn(original: "hi", reworded: nil)
        let streamTask = Task {
            try await near.askStream(
                route: .direct, proofAge: .tenMinutes, key: { "sk-test" }, turn: turn.id,
                in: Conversation(turns: [turn]), requireSignature: false,
                onDelta: { _ in gotCont.yield(()) }
            )
        }
        var it = gotStream.makeAsyncIterator()
        _ = await it.next()

        // While streamTask is waiting inside blocking pipe IO, actor Near must remain responsive!
        let proof = try await near.check(route: .direct, proofAge: .everyMessage)
        #expect(proof.gpus == 8)

        streamTask.cancel()
        do {
            _ = try await streamTask.value
            Issue.record("expected CancellationError on cancelled stream")
        } catch is CancellationError {
            // Expected clean cancellation.
        }
    }

    @Test func lateCancelDuringBufferedFlushDoesNotKillRestoredHelper() async throws {
        let folder = URL(filePath: "/tmp").appending(path: "cloak-near-latecancel-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let pidFile = folder.appending(path: "pids")
        let helper = folder.appending(path: "cloak-near")
        let chunk0 = #"{"answer":"chunk","chunk":{"id":"chatcmpl-lc","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[{"index":0,"delta":{"role":"assistant","content":"A"},"finish_reason":null}]}}"#
        let chunk1 = #"{"answer":"chunk","chunk":{"id":"chatcmpl-lc","object":"chat.completion.chunk","model":"Qwen/Qwen3.8-27B","choices":[{"index":0,"delta":{"content":"B"},"finish_reason":"stop"}]}}"#
        let done = #"{"answer":"replied","sent":true,"proof":{"passed_at":1795125440,"model_servers":1,"gpus":4,"model_key":"00","gateway_tls_key_sha256":"ff"},"chunk_count":2,"signature":{"status":"verified","kind":"provider_tee","chat_id":"chatcmpl-lc","signing_algo":"ed25519","signing_address":"aa","request_hash":"11","response_hash":"22"}}"#
        let passed = #"{"answer":"passed","sent":false,"proof":{"passed_at":1795125440,"model_servers":1,"gpus":4,"model_key":"00","gateway_tls_key_sha256":"ff"}}"#
        let script = """
            #!/bin/sh
            printf '%s\\n' "$$" >> '\(pidFile.path)'
            while IFS= read -r line; do
              case "$line" in
                *'"request":"check"'*) printf '%s\\n' '\(passed)' ;;
                *)
                  printf '%s\\n' '\(chunk0)'
                  printf '%s\\n' '\(chunk1)'
                  printf '%s\\n' '\(done)'
                  ;;
              esac
            done
            """
        try Data(script.utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: helper.path)
        let sha256 = SHA256.hash(data: try Data(contentsOf: helper)).map { String(format: "%02x", $0) }.joined()
        let near = Near(helper: helper, sha256: sha256)
        defer { near.stop() }

        let (enteredFlush, enteredCont) = AsyncStream<Void>.makeStream()
        let (allowResume, resumeCont) = AsyncStream<Void>.makeStream()
        let rawReq = Data(#"{"model":"Qwen/Qwen3.8-27B","messages":[{"role":"user","content":"hi"}],"stream":true}"#.utf8)
        let task = Task {
            try await near.completeStream(
                route: .direct, proofAge: .tenMinutes, key: { "sk-test" }, body: rawReq, requireSignature: true,
                onChunk: { _ in
                    enteredCont.yield(())
                    var it = allowResume.makeAsyncIterator()
                    _ = await it.next()
                }
            )
        }
        var it = enteredFlush.makeAsyncIterator()
        _ = await it.next()
        task.cancel()
        resumeCont.yield(())
        resumeCont.finish()
        do {
            _ = try await task.value
            Issue.record("expected CancellationError during buffered chunk flush")
        } catch is CancellationError {
            // Expected cancellation during post-replied buffered flush.
        }

        // Restored helper process must still be alive (no second process spawned!).
        let proof = try await near.check(route: .direct, proofAge: .everyMessage)
        #expect(proof.gpus == 4)
        let spawnedPIDs = try String(contentsOf: pidFile, encoding: .utf8).split(separator: "\n")
        #expect(spawnedPIDs.count == 1, "late cancel during buffered flush must not kill the restored shared helper")
    }
}
