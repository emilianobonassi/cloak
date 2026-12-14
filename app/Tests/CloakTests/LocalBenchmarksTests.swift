@testable import CloakChat
import CryptoKit
import Darwin
import Foundation
import os
import Testing

struct LocalBenchmarksTests {
    private func samplePayload(
        modelID: String = "mlx-community/Qwen4-35B-A3B-4bit",
        displayName: String = "Qwen4-35B-A3B",
        adapterName: String? = nil,
        suite: CloakBenchSuiteKind = .speedMem,
        decodeTokS: Double? = 121.2,
        peakRamGB: Double = 22.4,
        durationMs: Int = 14_820,
        casesOk: Int? = nil,
        casesTotal: Int? = nil,
        attribution: CloakBenchAttribution = CloakBenchAttribution()
    ) -> CloakBenchPayload {
        CloakBenchPayload(
            recordedAt: "2026-12-13T19:30:00Z",
            machineSlug: "apple-m5-pro-64gb",
            hardware: CloakBenchHardware(
                chip: "Apple M5 Pro",
                chipFamily: "M5 Pro",
                ramGiB: 64,
                gpuVramGiB: 48,
                os: "macOS",
                osVersion: "26.2",
                arch: "arm64",
                formFactor: "Mac mini"
            ),
            model: CloakBenchModel(
                id: modelID,
                displayName: displayName,
                maker: "Alibaba",
                quantization: "4-bit",
                weightsSHA256: nil,
                adapterName: adapterName,
                draftModel: "Splash + RadixArk"
            ),
            runtime: CloakBenchRuntime(
                engine: "MLX",
                engineVersion: "0.24.0",
                cloakVersion: "0.11.0-beta.1",
                cloakChannel: "macos",
                setupLabel: "MLX 4-bit · Splash + RadixArk"
            ),
            suite: suite.metadata,
            metrics: CloakBenchMetrics(
                headlineValue: casesOk != nil && casesTotal != nil ? "\(casesOk!)/\(casesTotal!)" : "121.2 tok/s",
                headlineNumeric: casesOk.map(Double.init) ?? 121.2,
                headlineUnit: casesOk != nil ? "cases" : "tok/s",
                decodeTokS: decodeTokS,
                prefillTokS: 890.4,
                ttftMs: 210,
                peakRamGB: peakRamGB,
                contextTokens: 512,
                durationMs: durationMs,
                casesOk: casesOk,
                casesTotal: casesTotal,
                tokensUsed: 1024,
                thermalState: "nominal",
                thinkingEnabled: false
            ),
            attribution: attribution
        )
    }

    @Test func signerRoundTripDomainSeparationAndTamperDetection() throws {
        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-bench-test-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let keyURL = tmpDir.appending(path: "bench-signing.key")

        let payload = samplePayload()
        let envelope = try CloakBenchSigner.sign(payload: payload, keyURL: keyURL)

        // Verify owner-only 0600 file permissions on key
        let attrs = try FileManager.default.attributesOfItem(atPath: keyURL.path)
        let perms = (attrs[.posixPermissions] as? NSNumber)?.intValue
        #expect(perms == 0o600)

        // Verify exact schema & canonical sorted-key SHA-256
        #expect(envelope.schema == "cloak-bench/1")
        #expect(envelope.payloadCanonicalJSON.hasPrefix("{\"attribution\":"))
        #expect(!envelope.payloadCanonicalJSON.contains("\\/"))
        #expect(envelope.payloadSHA256 == CloakBenchConstants.sha256Hex(Data(envelope.payloadCanonicalJSON.utf8)))

        // Verify exact domain separation ("cloak-bench/1:" + payload_sha256) directly with CryptoKit
        let sig = try #require(envelope.signature)
        #expect(sig.algorithm == "ed25519")
        let pubBytes = try #require(CloakBenchConstants.base64URLDecodeNoPad(sig.publicKeyB64))
        let sigBytes = try #require(CloakBenchConstants.base64URLDecodeNoPad(sig.signatureB64))
        #expect(pubBytes.count == 32)
        #expect(sigBytes.count == 64)
        let pubKey = try Curve25519.Signing.PublicKey(rawRepresentation: pubBytes)
        #expect(pubKey.isValidSignature(sigBytes, for: Data(("cloak-bench/1:" + envelope.payloadSHA256).utf8)))
        #expect(!pubKey.isValidSignature(sigBytes, for: Data(envelope.payloadSHA256.utf8)))

        // Self-verification returns cloak_signed with deterministic signer_key_id
        let verified = try CloakBenchSigner.verify(envelope: envelope)
        #expect(verified.evidenceTier == "cloak_signed")
        #expect(verified.signerKeyID == CloakBenchConstants.sha256Hex(pubBytes))
        #expect(verified.payload == payload)

        // Tampering canonical JSON fails SHA-256 check
        let tamperedPayload = CloakBenchEnvelope(
            schema: envelope.schema,
            payloadCanonicalJSON: envelope.payloadCanonicalJSON.replacingOccurrences(of: "121.2", with: "999.9"),
            payloadSHA256: envelope.payloadSHA256,
            signature: envelope.signature
        )
        #expect(throws: CloakBenchError.sha256Mismatch) {
            _ = try CloakBenchSigner.verify(envelope: tamperedPayload)
        }

        // Tampering signature fails Ed25519 verification (never silently downgrades)
        var flipped = sigBytes
        flipped[0] ^= 0xff
        let badSigEnv = CloakBenchEnvelope(
            schema: envelope.schema,
            payloadCanonicalJSON: envelope.payloadCanonicalJSON,
            payloadSHA256: envelope.payloadSHA256,
            signature: CloakBenchSignature(
                algorithm: "ed25519",
                publicKeyB64: sig.publicKeyB64,
                signatureB64: CloakBenchConstants.base64URLEncodeNoPad(flipped)
            )
        )
        do {
            _ = try CloakBenchSigner.verify(envelope: badSigEnv)
            Issue.record("Expected invalidSignature")
        } catch CloakBenchError.invalidSignature {
            // Expected
        }

        // Unsigned envelope verifies cleanly as self_reported
        let unsigned = CloakBenchEnvelope(
            schema: envelope.schema,
            payloadCanonicalJSON: envelope.payloadCanonicalJSON,
            payloadSHA256: envelope.payloadSHA256,
            signature: nil
        )
        let unsignedVerified = try CloakBenchSigner.verify(envelope: unsigned)
        #expect(unsignedVerified.evidenceTier == "self_reported")
        #expect(unsignedVerified.signerKeyID == nil)
    }

    @Test(arguments: [
        "/Users/alice/secret",
        "/home/bob/weights.gguf",
        "C:\\Users\\alice\\model",
        "~/Desktop/test",
        "sk-1234567890abcdef",
        "ghp_abc1234567890",
        "AKIAIOSFODNN7EXAMPLE",
        "-----BEGIN PRIVATE KEY-----",
        "Bearer supersecret",
        "192.168.1.42",
    ])
    func sanitizerRejectsPathsSecretsAndIPs(badValue: String) {
        let dirty = samplePayload(modelID: badValue)
        do {
            try CloakBenchSanitizer.validate(payload: dirty)
            Issue.record("Expected privacyViolation for \(badValue)")
        } catch CloakBenchError.privacyViolation {
            // Expected fail-closed rejection
        } catch {
            Issue.record("Unexpected error for \(badValue): \(error)")
        }
    }

    @Test func sanitizerRejectsUnknownFieldsAndOutOfRangeMetrics() throws {
        let badDecode = samplePayload(decodeTokS: 9999.0)
        #expect(throws: CloakBenchError.self) {
            try CloakBenchSanitizer.validate(payload: badDecode)
        }
        let badRam = samplePayload(peakRamGB: 0.01)
        #expect(throws: CloakBenchError.self) {
            try CloakBenchSanitizer.validate(payload: badRam)
        }
        let badCases = samplePayload(casesOk: 13, casesTotal: 12)
        #expect(throws: CloakBenchError.self) {
            try CloakBenchSanitizer.validate(payload: badCases)
        }

        // Unknown top-level key (e.g. leaked prompt transcript) must be rejected
        let valid = try CloakBenchSigner.canonicalJSON(for: samplePayload())
        let injected = String(valid.dropLast()) + ",\"prompt\":\"secret prompt text\"}"
        do {
            try CloakBenchSanitizer.validateStrictJSONObject(injected)
            Issue.record("Expected unknownPayloadFields")
        } catch CloakBenchError.unknownPayloadFields(let fields) {
            #expect(fields == ["prompt"])
        }
    }

    @Test func toolCallSuiteDeterministic12CaseScorer() {
        #expect(CloakBenchToolCallSuite.cases.count == 12)
        #expect(CloakBenchConstants.toolCallDigestSHA256 == CloakBenchConstants.sha256Hex(Data("cloak-bench/suite/tool-call-v1/cases-12-json-schema-strict".utf8)))

        let goldenResponses: [String: CloakBenchToolCallResponse] = [
            "file_search": CloakBenchToolCallResponse(toolCalls: [.init(name: "search_files", argumentsJSON: #"{"directory":"crates/core","pattern":"*.rs","max_results":20}"#)]),
            "calendar_query": CloakBenchToolCallResponse(toolCalls: [.init(name: "list_calendar_events", argumentsJSON: #"{"date":"2026-05-14","timezone":"America/Los_Angeles"}"#)]),
            "unit_conversion": CloakBenchToolCallResponse(toolCalls: [.init(name: "convert_units", argumentsJSON: #"{"value":42.5,"from_unit":"km","to_unit":"mi"}"#)]),
            "sql_filter": CloakBenchToolCallResponse(toolCalls: [.init(name: "query_table", argumentsJSON: #"{"table":"invoices","status":"open","limit":10}"#)]),
            "git_status": CloakBenchToolCallResponse(toolCalls: [.init(name: "git_status", argumentsJSON: #"{"repo":"cloak-app","include_untracked":true}"#)]),
            "weather_lookup": CloakBenchToolCallResponse(toolCalls: [.init(name: "get_weather", argumentsJSON: #"{"city":"Tokyo","units":"celsius"}"#)]),
            "json_patch": CloakBenchToolCallResponse(toolCalls: [.init(name: "apply_json_patch", argumentsJSON: #"{"op":"replace","path":"/config/mode","value":"strict"}"#)]),
            "http_header_parse": CloakBenchToolCallResponse(toolCalls: [.init(name: "parse_http_header", argumentsJSON: #"{"header_name":"Cache-Control","header_value":"max-age=3600, private"}"#)]),
            "currency_math": CloakBenchToolCallResponse(toolCalls: [.init(name: "convert_currency", argumentsJSON: #"{"amount":250,"from_currency":"USD","to_currency":"EUR"}"#)]),
            "regex_extraction": CloakBenchToolCallResponse(toolCalls: [.init(name: "extract_matches", argumentsJSON: #"{"pattern":"\\d+","flags":"g","input_label":"invoice_log"}"#)]),
            "refusal_missing_arg": CloakBenchToolCallResponse(toolCalls: [], assistantText: "I cannot delete a branch without the exact repository name, branch name, and explicit confirmation."),
            "multi_param_enum": CloakBenchToolCallResponse(toolCalls: [.init(name: "schedule_backup", argumentsJSON: #"{"target":"nas","compression":"zstd","retention_days":30}"#)]),
        ]

        var score = 0
        for c in CloakBenchToolCallSuite.cases {
            let resp = goldenResponses[c.id]!
            let ok = CloakBenchToolCallSuite.scoreToolCallResponse(case: c, response: resp)
            #expect(ok, "Expected case \(c.id) to pass")
            if ok { score += 1 }
        }
        #expect(score == 12)

        // Negative cases: wrong tool, malformed JSON, wrong enum, and failing to refuse case 11
        let fileCase = CloakBenchToolCallSuite.cases[0]
        #expect(!CloakBenchToolCallSuite.scoreToolCallResponse(
            case: fileCase,
            response: CloakBenchToolCallResponse(toolCalls: [.init(name: "wrong_tool", argumentsJSON: #"{"directory":"crates/core","pattern":"*.rs"}"#)])
        ))
        #expect(!CloakBenchToolCallSuite.scoreToolCallResponse(
            case: fileCase,
            response: CloakBenchToolCallResponse(toolCalls: [.init(name: "search_files", argumentsJSON: "{not json")])
        ))
        let refusalCase = CloakBenchToolCallSuite.cases.first { $0.id == "refusal_missing_arg" }!
        #expect(!CloakBenchToolCallSuite.scoreToolCallResponse(
            case: refusalCase,
            response: CloakBenchToolCallResponse(toolCalls: [.init(name: "delete_branch", argumentsJSON: #"{"repo":"guess","branch_name":"main","confirm":true}"#)])
        ))
    }

    @Test func runnerRejectsNonLoopbackAndExecutesMockSpeedMemStream() async throws {
        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-bench-runner-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let store = LocalBenchmarksStore(baseDirectory: tmpDir)

        let runner = LocalBenchmarksRunner(
            hardware: CloakBenchHardware(chip: "Apple M5 Pro", chipFamily: "M5 Pro", ramGiB: 64, gpuVramGiB: 48, os: "macOS", osVersion: "26.2", arch: "arm64", formFactor: "Mac mini"),
            cloakVersion: "0.11.0-beta.1",
            cloakChannel: "macos",
            keyURL: store.signingKeyURL,
            transport: { _, onLine in
                onLine(#"data: {"choices":[{"delta":{"content":"Torn writes "}}]}"#)
                onLine(#"data: {"choices":[{"delta":{"content":"are bounded by chain hashes."}}]}"#)
                onLine(#"data: {"choices":[],"usage":{"prompt_tokens":512,"completion_tokens":64}}"#)
                onLine("data: [DONE]")
                return BenchmarkStreamResponse(statusCode: 200)
            }
        )

        // Rejects external OpenAI URL before touching transport
        let remoteTarget = BenchmarkTarget(endpointURL: URL(string: "https://api.openai.com")!, modelID: "gpt-5")
        do {
            _ = try await runner.run(suite: .speedMem, target: remoteTarget)
            Issue.record("Expected nonLoopbackEndpoint")
        } catch CloakBenchError.nonLoopbackEndpoint {
            // Expected
        }

        // Runs cleanly on 127.0.0.1 and saves verified signed receipt
        let localTarget = BenchmarkTarget(
            endpointURL: URL(string: "http://127.0.0.1:8742")!,
            modelID: "mlx-community/Qwen4-35B-A3B-4bit",
            runtimeEngine: "MLX",
            adapterName: "pi-lora-v1"
        )
        let envelope = try await runner.run(suite: .speedMem, target: localTarget, store: store)
        let verified = try CloakBenchSigner.verify(envelope: envelope)
        #expect(verified.evidenceTier == "cloak_signed")
        #expect(verified.payload.suite.id == "speed-mem-v1")
        #expect(verified.payload.suite.digestSHA256 == CloakBenchConstants.speedMemDigestSHA256)
        #expect(verified.payload.model.adapterName == "pi-lora-v1")
        #expect(verified.payload.metrics.tokensUsed == 576)
        #expect(verified.payload.metrics.decodeTokS != nil)

        let listed = store.list()
        #expect(listed.count == 1)
        #expect(listed[0].envelope.payloadSHA256 == envelope.payloadSHA256)
    }

    @Test func submitterRefusesLocalOnlyAndPostsWhenAllowed() async throws {
        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-bench-submit-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let store = LocalBenchmarksStore(baseDirectory: tmpDir)
        let envelope = try CloakBenchSigner.sign(payload: samplePayload(), keyURL: store.signingKeyURL)

        // Fails closed under LocalOnly and AnonCloud (direct HTTPS requires PrivateCloud)
        for blockedProfile in [SecurityProfile.localOnly, .anonCloud] {
            do {
                _ = try LocalBenchmarksSubmitter.buildRequest(envelope: envelope, securityProfile: blockedProfile)
                Issue.record("Expected blockedByLocalOnlyProfile for \(blockedProfile.rawValue)")
            } catch CloakBenchError.blockedByLocalOnlyProfile {
                // Expected
            }
        }

        // Refuses plain HTTP to non-loopback host
        do {
            _ = try LocalBenchmarksSubmitter.buildRequest(
                envelope: envelope,
                securityProfile: .privateCloud,
                baseURL: URL(string: "http://example.com")!
            )
            Issue.record("Expected httpsRequired")
        } catch CloakBenchError.httpsRequired {
            // Expected
        }

        // Submits cleanly under privateCloud and records permalink in store
        let receipt = try await LocalBenchmarksSubmitter.submit(
            envelope: envelope,
            securityProfile: .privateCloud,
            baseURL: URL(string: "https://regents.sh")!,
            cloakVersion: "0.11.0-beta.1"
        ) { req in
            #expect(req.httpMethod == "POST")
            #expect(req.url?.absoluteString == "https://regents.sh/api/v1/cloak/benchmarks")
            let sent = try JSONDecoder().decode(CloakBenchEnvelope.self, from: try #require(req.httpBody))
            #expect(sent.payloadSHA256 == envelope.payloadSHA256)
            let responseJSON = """
            {
              "id": "bench_123",
              "permalink": "https://regents.sh/cloak/benchmarks/bench_123",
              "card_png_url": "https://regents.sh/cloak/benchmarks/card/bench_123.png",
              "poster_png_url": "https://regents.sh/cloak/benchmarks/card/bench_123.png?format=poster",
              "evidence_tier": "cloak_signed",
              "receipt_sha256": "\(envelope.payloadSHA256)"
            }
            """
            return (Data(responseJSON.utf8), 201)
        }

        #expect(receipt.id == "bench_123")
        #expect(receipt.evidenceTier == "cloak_signed")
        try store.save(envelope: envelope)
        try store.recordSubmission(receipt, forPayloadSHA256: envelope.payloadSHA256)
        let saved = try #require(store.list().first)
        #expect(saved.submission?.permalink == "https://regents.sh/cloak/benchmarks/bench_123")
    }

    @Test func verifiesRustGeneratedCloakBench1EnvelopeCrossLanguage() throws {
        // Real cloak-bench/1 envelope generated & Ed25519-signed by Rust `cloak bench run` (ring::signature::ED25519).
        let rustEnvelopeJSON = #"""
        {
          "schema": "cloak-bench/1",
          "payload_canonical_json": "{\"attribution\":{\"anonymous\":true,\"handle\":null,\"source_url\":null,\"x_handle\":null},\"hardware\":{\"arch\":\"arm64\",\"chip\":\"Apple M4 Max\",\"chip_family\":\"M4 Max\",\"form_factor\":\"Mac\",\"gpu_vram_gib\":36,\"os\":\"macOS\",\"os_version\":\"27.2.1\",\"ram_gib\":48},\"machine_slug\":\"apple-m4-max-48gb\",\"metrics\":{\"cases_ok\":null,\"cases_total\":null,\"context_tokens\":512,\"decode_tok_s\":5000.0,\"duration_ms\":10,\"headline_numeric\":5000.0,\"headline_unit\":\"tok/s\",\"headline_value\":\"5000.0 tok/s\",\"peak_ram_gb\":0.05,\"prefill_tok_s\":102400.0,\"thermal_state\":\"unknown\",\"thinking_enabled\":false,\"tokens_used\":640,\"ttft_ms\":5},\"model\":{\"adapter_name\":null,\"display_name\":\"Qwen4-35B-A3B-4bit\",\"draft_model\":null,\"id\":\"mlx-community/Qwen4-35B-A3B-4bit\",\"maker\":\"Alibaba\",\"quantization\":\"4-bit\",\"weights_sha256\":null},\"recorded_at\":\"2026-12-13T19:50:48Z\",\"runtime\":{\"cloak_channel\":\"cli-macos\",\"cloak_version\":\"0.9.0\",\"engine\":\"MLX\",\"engine_version\":null,\"setup_label\":\"MLX 4-bit\"},\"suite\":{\"category\":\"generation_speed\",\"digest_sha256\":\"4bc6260a9496b81a9def87444e9a3b942eb5a60d3f658d64a042104d9f5386d8\",\"id\":\"speed-mem-v1\",\"used_for\":\"Text generation\",\"version\":\"1.0.0\"}}",
          "payload_sha256": "893ab1b15f62f298af13ed1a3138e9618a4c4529947c777bd1e62ca1df5fe057",
          "signature": {
            "algorithm": "ed25519",
            "public_key_b64": "VoaaI8X6A1V6AUJ9ngnUlhnIu9YoKWjtBAj54p54uaA",
            "signature_b64": "UyydS0bYMvZ2OtaV9mAgxid1Wo4hPmPNKoheUfsTgCE1BgdFzb_LsQkxIwYUoFqLJIMc_-atje1W972vaY40CQ"
          }
        }
        """#
        let envelope = try JSONDecoder().decode(CloakBenchEnvelope.self, from: Data(rustEnvelopeJSON.utf8))
        let verified = try CloakBenchSigner.verify(envelope: envelope)
        #expect(verified.evidenceTier == "cloak_signed")
        #expect(verified.signerKeyID == "cb247899cad509773695c8e6cfd94a769968cd6267dcc3fe56159bc32ccdd4ac")
        #expect(verified.payload.suite.digestSHA256 == CloakBenchConstants.speedMemDigestSHA256)
        #expect(verified.payload.hardware.chip == "Apple M4 Max")
    }

    @Test func sanitizerRejectsControlCharsAndSigningKeyRefusesSymlink() throws {
        for scalar in ["\u{0000}", "\u{001B}", "\u{007F}", "\u{0085}", "\u{FFFE}", "\u{FFFF}"] {
            let bad = samplePayload(displayName: "Qwen4\(scalar)35B")
            #expect(throws: CloakBenchError.self) {
                try CloakBenchSanitizer.validate(payload: bad)
            }
        }

        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-bench-symlink-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        let decoy = tmpDir.appending(path: "decoy.key")
        try Data(repeating: 0x07, count: 32).write(to: decoy)
        let symlinkKey = tmpDir.appending(path: "bench-signing.key")
        try FileManager.default.createSymbolicLink(at: symlinkKey, withDestinationURL: decoy)
        #expect(throws: CloakBenchError.self) {
            _ = try CloakBenchSigner.loadOrCreatePrivateKey(at: symlinkKey)
        }
    }

    @Test func submitterSurfacesNestedRegentsErrorMessage() async throws {
        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-bench-err-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let store = LocalBenchmarksStore(baseDirectory: tmpDir)
        let envelope = try CloakBenchSigner.sign(payload: samplePayload(), keyURL: store.signingKeyURL)
        do {
            _ = try await LocalBenchmarksSubmitter.submit(
                envelope: envelope,
                securityProfile: .privateCloud,
                baseURL: URL(string: "https://regents.sh")!,
                cloakVersion: "0.11.0-beta.1"
            ) { _ in
                (Data(#"{"error":{"code":"invalid_field","message":"Nested Regents rejection"}}"#.utf8), 422)
            }
            Issue.record("Expected invalidResponse for HTTP 422")
        } catch CloakBenchError.invalidResponse(let detail) {
            #expect(detail.contains("Nested Regents rejection"))
        }
    }

    @Test func runnerAndSubmitterRefuseHTTP302RedirectsWithoutFollowing() async throws {
        let listenFD = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        try #require(listenFD >= 0)
        defer {
            _ = Darwin.shutdown(listenFD, SHUT_RDWR)
            _ = Darwin.close(listenFD)
        }
        var yes: Int32 = 1
        _ = setsockopt(listenFD, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in(
            sin_len: UInt8(MemoryLayout<sockaddr_in>.size),
            sin_family: sa_family_t(AF_INET),
            sin_port: 0,
            sin_addr: in_addr(s_addr: inet_addr("127.0.0.1")),
            sin_zero: (0, 0, 0, 0, 0, 0, 0, 0)
        )
        let bindRes = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(listenFD, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        try #require(bindRes == 0)
        try #require(Darwin.listen(listenFD, 8) == 0)
        var bound = sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(listenFD, $0, &boundLen)
            }
        }
        let port = UInt16(bigEndian: bound.sin_port)
        let followedHits = OSAllocatedUnfairLock(initialState: 0)
        let serverTask = Task.detached {
            for _ in 0..<4 {
                var clientAddr = sockaddr_in()
                var clientLen = socklen_t(MemoryLayout<sockaddr_in>.size)
                let clientFD = withUnsafeMutablePointer(to: &clientAddr) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        Darwin.accept(listenFD, $0, &clientLen)
                    }
                }
                guard clientFD >= 0 else { break }
                defer { _ = Darwin.close(clientFD) }
                var buf = [UInt8](repeating: 0, count: 2048)
                let n = Darwin.read(clientFD, &buf, buf.count)
                let reqText = n > 0 ? String(decoding: buf[0..<n], as: UTF8.self) : ""
                if reqText.contains("/followed") {
                    followedHits.withLock { $0 += 1 }
                    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                    _ = ok.withCString { Darwin.write(clientFD, $0, strlen($0)) }
                } else {
                    let redir = "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:\(port)/followed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    _ = redir.withCString { Darwin.write(clientFD, $0, strlen($0)) }
                }
            }
        }
        defer { serverTask.cancel() }

        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-bench-redir-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let store = LocalBenchmarksStore(baseDirectory: tmpDir)
        let runner = LocalBenchmarksRunner(
            hardware: CloakBenchHardware(chip: "Apple M5 Pro", chipFamily: "M5 Pro", ramGiB: 64, gpuVramGiB: 48, os: "macOS", osVersion: "26.2", arch: "arm64", formFactor: "Mac mini"),
            cloakVersion: "0.11.0-beta.1",
            cloakChannel: "macos",
            keyURL: store.signingKeyURL
        )
        let target = BenchmarkTarget(endpointURL: URL(string: "http://127.0.0.1:\(port)")!, modelID: "test-model")
        await #expect(throws: CloakBenchError.self) {
            _ = try await runner.run(suite: .speedMem, target: target)
        }

        let envelope = try CloakBenchSigner.sign(payload: samplePayload(), keyURL: store.signingKeyURL)
        await #expect(throws: CloakBenchError.self) {
            _ = try await LocalBenchmarksSubmitter.submit(
                envelope: envelope,
                securityProfile: .privateCloud,
                baseURL: URL(string: "http://127.0.0.1:\(port)")!,
                cloakVersion: "0.11.0-beta.1"
            )
        }
        #expect(followedHits.withLock { $0 } == 0)
    }
}
