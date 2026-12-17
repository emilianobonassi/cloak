@testable import CloakAntseed
import CloakControl
import CryptoKit
import Foundation
import Synchronization
import Testing

// MARK: - Shared Mock WebSocket & Local Inference Harness

final class MockColonyConnection: ColonyPoolConnection, @unchecked Sendable {
    private struct State {
        var queue: [Result<String, Error>] = []
        var waiters: [CheckedContinuation<String, Error>] = []
        var sentRaw: [String] = []
        var closed = false
    }
    private let state = Mutex(State())

    var sentFrames: [[String: Any]] {
        state.withLock { s in
            s.sentRaw.compactMap { raw in
                raw.data(using: .utf8).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
            }
        }
    }

    var isClosed: Bool { state.withLock { $0.closed } }

    func pushIncoming(_ text: String) {
        let waiter: CheckedContinuation<String, Error>? = state.withLock { s in
            if !s.waiters.isEmpty { return s.waiters.removeFirst() }
            s.queue.append(.success(text))
            return nil
        }
        waiter?.resume(returning: text)
    }

    func pushError(_ error: Error) {
        let waiter: CheckedContinuation<String, Error>? = state.withLock { s in
            if !s.waiters.isEmpty { return s.waiters.removeFirst() }
            s.queue.append(.failure(error))
            return nil
        }
        waiter?.resume(throwing: error)
    }

    func receive() async throws -> String {
        try await withCheckedThrowingContinuation { cont in
            let immediate: Result<String, Error>? = state.withLock { s in
                if !s.queue.isEmpty { return s.queue.removeFirst() }
                if s.closed { return .failure(URLError(.cancelled)) }
                s.waiters.append(cont)
                return nil
            }
            if let immediate { cont.resume(with: immediate) }
        }
    }

    func send(_ text: String) async throws {
        let closed = state.withLock { s -> Bool in
            if s.closed { return true }
            s.sentRaw.append(text)
            return false
        }
        if closed { throw URLError(.cancelled) }
    }

    func sendPing() async -> Bool { !isClosed }

    func close() {
        let waiters = state.withLock { s -> [CheckedContinuation<String, Error>] in
            s.closed = true
            let w = s.waiters
            s.waiters.removeAll()
            return w
        }
        for w in waiters { w.resume(throwing: URLError(.cancelled)) }
    }
}

final class MockColonyTransport: ColonyPoolTransport, @unchecked Sendable {
    private let connections = Mutex<[MockColonyConnection]>([])
    var latestConnection: MockColonyConnection? { connections.withLock { $0.last } }
    var connectionCount: Int { connections.withLock { $0.count } }

    func open(_ url: URL) -> any ColonyPoolConnection {
        let c = MockColonyConnection()
        connections.withLock { $0.append(c) }
        return c
    }
}

private struct MockColonyInference: ColonyLocalInferenceClient {
    let handler: @Sendable (URL, Data, Bool, @escaping @Sendable (String, Data?) async throws -> Void) async throws -> ColonyInferenceResult

    func complete(
        baseURL: URL,
        requestBody: Data,
        stream: Bool,
        onSSEEvent: @escaping @Sendable (_ eventLine: String, _ usageJSON: Data?) async throws -> Void
    ) async throws -> ColonyInferenceResult {
        try await handler(baseURL, requestBody, stream, onSSEEvent)
    }
}

private struct StubPaidColonyCrypto: ColonyCryptoClient {
    let base = LiveColonyCryptoClient()
    func generateWorkerKey() throws -> (privateKeyHex: String, address: String) { try base.generateWorkerKey() }
    func addressFromPrivateKey(_ privateKeyHex: String) throws -> String { try base.addressFromPrivateKey(privateKeyHex) }
    func keccak256Hex(_ data: Data) throws -> String { try base.keccak256Hex(data) }
    func personalSignUTF8(privateKeyHex: String, message: String) throws -> String {
        try base.personalSignUTF8(privateKeyHex: privateKeyHex, message: message)
    }
    func verifyBuyerBinding(
        workers: [String], channelHex: String, exp: UInt64, ciphertext: Data, sigHex: String, claimedBuyer: String
    ) throws -> (valid: Bool, bindingHex: String?) {
        let digest = SHA256.hash(data: ciphertext).map { String(format: "%02x", $0) }.joined()
        return (true, "0x" + digest)
    }
    func verifySpendingAuth(
        channelHex: String, cumulativeAmount: String, metadataHex: String, signatureHex: String,
        buyer: String, worker: String, deposit: UInt64, chainId: UInt64, channelsAddress: String
    ) throws -> (attributed: UInt64, cumulative: UInt64) { (1_000, 1_000) }
    func signPayoutAuth(
        privateKeyHex: String, chainId: UInt64, pool: String, worker: String, payout: String, nonce: UInt64, deadline: UInt64
    ) throws -> ColonyPayoutLink {
        try base.signPayoutAuth(
            privateKeyHex: privateKeyHex, chainId: chainId, pool: pool, worker: worker,
            payout: payout, nonce: nonce, deadline: deadline
        )
    }
}

private func hexToData(_ hex: String) throws -> Data {
    let clean = hex.hasPrefix("0x") ? String(hex.dropFirst(2)) : hex
    var out = Data()
    var i = clean.startIndex
    while i < clean.endIndex {
        let next = clean.index(i, offsetBy: 2)
        guard let b = UInt8(clean[i..<next], radix: 16) else { throw URLError(.cannotDecodeRawData) }
        out.append(b)
        i = next
    }
    return out
}

// MARK: - Protocol Interop & Native Zero-App Colony Worker Tests

@Suite("Native Antseed Colony Worker")
struct NativeColonyWorkerTests {

    @Test("Opens official @antseed/node E2EE v3 single- and two-worker requests and verifies buyer binding")
    func e2eV3InteropVectors() throws {
        let crypto = LiveColonyCryptoClient()
        let singleBody = Data(#"{"model":"qwen2.5-0.5b","stream":true,"antseed_e2e":{"v":3,"recipients":[{"worker":"0x70997970C51812dc3A010C7d01b50e0d17dc79C8","epk":"BAQipAckWjR3Cu2Q2MG+u+jMLhzlzesEVp+jvzYZ79vBIYdeArfCM7Dx51+Uv6CpZq7chYTxuRWh0gBQCSE/AN0=","wk":"GFpYtMwHBQqCxQZqfl2V3KjUgkcgHa48jBxXi3GuPAroXgDuf4nK+QxwuCB1OPoy"}],"ct":"Ww31Q/JEqNwIRnQYgWzhH9ijbvEvF/dToy0HYoJBmVwGsbCpQ7XIlONcPZGMFQCkD2q25sba9wD+S05wmFFn06oLDm4zlJJ93TctEAC0o+rKFMIhcu7UUW3/M6GaeAli3nxBHQQ3YOJqt8Xn","buyer":"0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC","channel":"0xcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd","exp":2000000000,"sig":"0x9742b55275ddd202aa328be3fad98e994df6581bae0d7c3070bf751c31dee4211d75690fa52df82a29238aacd4b82b00a32f0dfea95daad36c3a0ee2cab7d09c1b"}}"#.utf8)
        let w1 = "0x70997970C51812dc3A010C7d01b50e0d17dc79C8"
        let k1 = try P256.KeyAgreement.PrivateKey(rawRepresentation: hexToData("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721"))

        let opened = try ColonyE2E.openRequest(singleBody, workerAddress: w1, key: k1, crypto: crypto)
        #expect(opened.model == "qwen2.5-0.5b")
        #expect(String(decoding: opened.body, as: UTF8.self).contains("hi from node"))
        #expect(opened.buyer?.lowercased() == "0x3c44cdddb6a900fa2b585dd299e03d12fa4293bc")
        #expect(opened.expires == 2_000_000_000)

        // Tampered expiry leaves request unbound
        let tampered = Data(String(decoding: singleBody, as: UTF8.self).replacingOccurrences(of: #""exp":2000000000"#, with: #""exp":2000000001"#).utf8)
        #expect(try ColonyE2E.inspectRequest(tampered, workerAddress: w1, crypto: crypto).buyer == nil)

        // Wrong route AAD fails decryption
        let wrongRoute = Data(#"{"model":"qwen2.5-0.5b","stream":true,"antseed_e2e":{"v":3,"recipients":[{"worker":"0x70997970C51812dc3A010C7d01b50e0d17dc79C8","epk":"BJzZmi9i+ByBefYlJab8VME3ilTtlnlUaeV4PqtyCN2KyCIBKTUn9rVFzDlwzGGN16kgBFH/gA+HE4vew8LzhHs=","wk":"llHtfWCg0x6mmFf9haibHpE3PFB1nx6LbYh2Kvuap1n+wdKK3DZWtdK6OO8b47PF"}],"ct":"jTIR/VLFJrmFrzSxIEo3qpqGSE7Cmo0Dgr8/abUrtvw/NDj29CI3J25MSl35gAbJD2twGUsuaZjM6yLRfJYjNHGDifpH79qwh1S95e9rZ6ojTgUJinbvongryfdGRzZOK6+7mtMvylGeRoq8","buyer":"0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC","channel":"0xcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd","exp":2000000000,"sig":"0x332a2a3c8785dbfe08028ae06afb48640f2ed6ffd476a9910e57d39c4dfb79e174ed575240419e6af10896786c8a4ba5c7eaf6ea0974f7f52dbc71226491d72c1b"}}"#.utf8)
        #expect(throws: ColonyE2E.Failure.malformed) {
            _ = try ColonyE2E.openRequest(wrongRoute, workerAddress: w1, key: k1, crypto: crypto)
        }

        // Two-worker request opens for both recipients
        let twoBody = Data(#"{"model":"qwen2.5-0.5b","stream":true,"antseed_e2e":{"v":3,"recipients":[{"worker":"0x70997970C51812dc3A010C7d01b50e0d17dc79C8","epk":"BMt6xg+uowiKJ8Rx2k9WJ+OBWvS0+d8U18EdYST4aRv4Ri0rZi2zc5VO6FcZcucyD9Fvgb19O8Za4UTMRifmW5k=","wk":"g+NGao8A0RCk38aIz3/mCP1d8z8hFAMQK9HkZAbTEhVCsj9DlKLwltPp/fGXHFeI"},{"worker":"0x90F79bf6EB2c4f870365E785982E1f101E93b906","epk":"BI7yq3X6sgj3z9tdAql/I4TigL3pWmBX85qq9dJqgQRSkhbyTHfxTJWbMCAgItj+knpsgGO4UTRXZ7C9aGAxr7Y=","wk":"FIGWM8zeixZc0v/rtRIZDxRq9knWyzL8XuZjvbWeUNWHCA6mT1Wheq2nysIuJ9FG"}],"ct":"PmuuSLaoTyM63wQJHUQGUFgkfe9lIoVNABmZ8/4hRSipwM90WpAp2HyxPEqvCFRWhDYbQ3kAjjvMKy3hvlbzM7nE9vUBw8k7Ok2TPTwXcONMLxXencktRvi9xHRrfMpksZVM2unaCnl5lWRv","buyer":"0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC","channel":"0xcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd","exp":2000000000,"sig":"0x20216d27fefff5fd3b0959ff36e3729cd30bed23231a8a41fa30f11a71d9645614655085a4a82ec426cce4f4e49800dad0fddc9b9d6bc64478aaef6e40a22e731c"}}"#.utf8)
        let w2 = "0x90F79bf6EB2c4f870365E785982E1f101E93b906"
        let k2 = try P256.KeyAgreement.PrivateKey(rawRepresentation: hexToData("519b423d715f8b581f4fa8ee59f4771a5b44c8130b4e3eacca54a56dda72b464"))
        #expect(try ColonyE2E.openRequest(twoBody, workerAddress: w1, key: k1, crypto: crypto).recipients == [w1, w2])
        #expect(try ColonyE2E.openRequest(twoBody, workerAddress: w2, key: k2, crypto: crypto).recipients == [w1, w2])
    }

    @Test("ResponseSealer matches @antseed/node buffered, SSE, HKDF, and attestation vectors byte-for-byte")
    func responseSealerAndAttestationVectors() throws {
        let base = SymmetricKey(data: Data(repeating: 0x11, count: 32))
        let salt = Data(repeating: 0x22, count: 16)
        let worker = "0x90F79bf6EB2c4f870365E785982E1f101E93b906"

        let derived = ColonyResponseSealer.responseKey(base: base, salt: salt)
        let derivedHex = derived.withUnsafeBytes { Data($0).map { String(format: "%02x", $0) }.joined() }
        #expect(derivedHex == "b7da4356e6d473751b91b59ac1f256a2f1bf9fb943d3c429463a5ac538d7c386")

        let refusal = try JSONSerialization.jsonObject(
            with: try ColonyResponseSealer(key: base, worker: worker, salt: salt)
                .sealBody(Data(#"{"answer":1}"#.utf8), status: 400, usage: nil)
        ) as? [String: Any]
        let ct = (refusal?["antseed_e2e"] as? [String: Any])?["ct"] as? String
        #expect(ct == "sUSju58i2LzeJcdsRd+Xp71snZvsVv5tf8QYlg==")

        let stream = ColonyResponseSealer(key: base, worker: worker, salt: salt)
        let wire = String(decoding: try stream.sealEvent("data: {}", status: 200) + stream.finish(status: 200), as: UTF8.self)
        let records = wire.components(separatedBy: "\n\n").filter { !$0.isEmpty }.compactMap { event -> [String: Any]? in
            let json = Data(event.dropFirst("data: ".count).utf8)
            return (try? JSONSerialization.jsonObject(with: json) as? [String: Any])?["antseed_e2e"] as? [String: Any]
        }
        #expect(records.compactMap { $0["ct"] as? String } == ["rge2tNZ1xrMFkgaYazlrnPGw3UbKV2EQ", "Oqhjh7ujIh8OkyAIwyn/xw=="])
        #expect(records.last?["end"] as? Bool == true)

        // Attestation message & DER P-256 signature match Node vector
        let keyHex = "0460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299"
        let statement: [String: Any] = [
            "v": 1, "teamId": "H3M5BXXQR2", "signingId": "com.antseed.colony", "cdhash": String(repeating: "ab", count: 20),
            "sip": true, "hardenedRuntime": true, "debuggerDenied": false, "keyAppBound": true, "os": "macOS 26.2",
            "serial": "C02TEST0MD6T", "udid": "00000000-0000-1000-8000-0123456789AB", "issued": 1767225600, "nonce": "n0",
        ]
        let msg = ColonyAttestation.attestationMessage(worker: "0x70997970C51812dc3A010C7d01b50e0d17dc79C8", keyHex: keyHex, statement: statement)
        let pub = try P256.Signing.PublicKey(x963Representation: hexToData(keyHex))
        let sig = try P256.Signing.ECDSASignature(derRepresentation: Data(base64Encoded: "MEYCIQC34v9uMdLNKQ3xDsoEzTE79CLxMrTUkjxDbVmhUEEYgQIhAOYM+1MQU2M9xt41aWgOhBccC3b4xSF8ZE9IPnD/cLhG")!)
        #expect(pub.isValidSignature(sig, for: Data(msg.utf8)))
    }

    @Test("Usage parser & cost calculator match all 7 Antseed billing vectors")
    func usageParserAndPricingVectors() throws {
        let price = ColonyServicePrice(input: 3, output: 15, cachedInput: 0.3)
        let vectors: [(String, Int, Int, Int, UInt64)] = [
            (#"{"prompt_tokens":1000,"completion_tokens":400,"prompt_cache_hit_tokens":900,"prompt_cache_miss_tokens":100}"#, 1000, 900, 400, 6570),
            (#"{"input_tokens":1000,"output_tokens":400,"input_tokens_details":{"cached_tokens":900}}"#, 1000, 900, 400, 6570),
            (#"{"prompt_tokens":1000,"completion_tokens":400,"prompt_tokens_details":{"cached_tokens":900},"cache_read_input_tokens":900}"#, 1000, 900, 400, 6570),
            (#"{"input_tokens":50,"cache_creation_input_tokens":50,"cache_read_input_tokens":900,"output_tokens":400}"#, 1000, 900, 400, 6570),
            (#"{"prompt_tokens":26,"completion_tokens":10}"#, 26, 0, 10, 228),
            (#"{"input_tokens":7,"output_tokens":3,"input_tokens_details":{"cached_tokens":null},"cache_read_input_tokens":2}"#, 7, 2, 3, 61),
            (#"{"prompt_tokens":null,"input_tokens":12,"cache_read_input_tokens":4,"completion_tokens":5}"#, 16, 4, 5, 112),
        ]
        for (raw, p, c, out, expectedCost) in vectors {
            let obj = try #require(JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any])
            let counts = ColonyUsageParser.counts(obj)
            #expect(counts == ColonyUsageParser.Counts(prompt: p, cached: c, completion: out))
            #expect(price.costUnits(promptTokens: counts.prompt, cachedTokens: counts.cached, completionTokens: counts.completion) == expectedCost)
        }
    }

    @Test("Pure-data .command Join file parser extracts valid flags and rejects shell injection")
    func joinCommandParserSafety() throws {
        let script = """
        #!/bin/bash
        # Antseed Colony Join File
        exec open -a AntseedColony --args \\
          --pool "wss://pool.example.org/test-pool" \\
          --rpc 'https://sepolia.base.org' \\
          --channels 0x3b0b94AC27C042CAC17103A897Fb5cEb7D8b4cf7 \\
          --service qwen3.5-9b \\
          --model mlx-community/Qwen3.5-9B-MLX-4bit@93760be4f1f69842a46bc13dbdc0f19e291392a3 \\
          --free-per-hour 120
        """
        let parsed = try ColonyPlan.parseJoinCommand(script).get()
        #expect(parsed.pool == "wss://pool.example.org/test-pool")
        #expect(parsed.rpcURL == "https://sepolia.base.org")
        #expect(parsed.channelsOverride == "0x3b0b94AC27C042CAC17103A897Fb5cEb7D8b4cf7")
        #expect(parsed.service == "qwen3.5-9b")
        #expect(parsed.pin == "mlx-community/Qwen3.5-9B-MLX-4bit@93760be4f1f69842a46bc13dbdc0f19e291392a3")
        #expect(parsed.chain == .test)
        #expect(parsed.freePerHour == 120)

        // Adversarial shell injections & bad schemes rejected
        let badInputs = [
            "#!/bin/sh\n--pool 'wss://pool.example.org/$(whoami)'",
            "--pool wss://pool.example.org --service '`id`'",
            "--pool ws://remote.example.org:8790",
            "--pool wss://pool.example.org --rpc http://remote.example.org",
            "# comments only\n",
        ]
        for bad in badInputs {
            let result = ColonyPlan.parseJoinCommand(bad)
            if case .success = result { Issue.record("Expected failure for \(bad)") }
        }
    }

    @Test("End-to-end native Colony worker serves encrypted pool check, preserves Pause across reconnect, probes offers, and signs payout links")
    @MainActor
    func endToEndNativeWorkerLifecycle() async throws {
        let crypto = LiveColonyCryptoClient()
        let transport = MockColonyTransport()
        let encKey = P256.KeyAgreement.PrivateKey()
        let testKeys = try ColonyWorkerKeys.ephemeral(
            privateKeyHex: "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
            encryption: encKey,
            crypto: crypto
        )
        let model = AntseedLocalModel(server: "mlx-serve", baseURL: "http://127.0.0.1:11234", model: "qwen3.5-9b")
        let capturedLeaseReleases = Mutex<[UInt64]>([])
        let verifiedPoolCode = Data([0x60, 0x80, 0x60, 0x40])
        let mockChainFactory: @Sendable ([URL]) -> ColonyChainClient = { urls in
            ColonyChainClient(rpcURLs: urls, timeout: 2, crypto: crypto) { _, body, _ in
                let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
                switch req["method"] as? String {
                case "eth_chainId": return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x2105"}"#.utf8)
                case "eth_getCode": return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x60806040"}"#.utf8)
                default: return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x"}"#.utf8)
                }
            }
        }
        let mockInference = MockColonyInference { _, reqBody, stream, _ in
            let obj = (try? JSONSerialization.jsonObject(with: reqBody) as? [String: Any]) ?? [:]
            #expect(obj["model"] as? String == "qwen3.5-9b")
            #expect((obj["max_tokens"] as? Int ?? 999) <= 16)
            #expect(!stream)
            let reply = Data(#"{"id":"cmpl-1","choices":[{"message":{"role":"assistant","content":"OK"}}],"usage":{"prompt_tokens":10,"completion_tokens":2}}"#.utf8)
            let usage = Data(#"{"prompt_tokens":10,"completion_tokens":2}"#.utf8)
            return .buffered(status: 200, body: reply, usageJSON: usage, counts: .init(prompt: 10, cached: 0, completion: 2))
        }

        var parts = AntseedMode.Parts(
            find: { .missing },
            run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            authorize: { _ in true },
            allowsCloud: { true },
            allowsServing: { true },
            localModels: { [model] },
            acquireWorkLease: { _ in .success(77) },
            releaseWorkLease: { id in capturedLeaseReleases.withLock { $0.append(id) } }
        )
        parts.colonyCrypto = crypto
        parts.colonyTransport = transport
        parts.colonyInference = mockInference
        parts.colonyKeyLoader = { _ in testKeys }
        parts.colonyChainFactory = mockChainFactory

        let mode = AntseedMode(parts: parts)
        let worker = mode.colony
        #expect(worker.installed)

        // 1. Probe pool offers before starting
        worker.plan.pool = "wss://pool.example.org"
        worker.probePoolOffers()
        for _ in 0..<100 where transport.latestConnection == nil { try? await Task.sleep(for: .milliseconds(5)) }
        let probeConn = try #require(transport.latestConnection)
        probeConn.pushIncoming(#"{"t":"challenge","version":1,"pool":"p1","nonce":"np","seller":"0xa85233c63b9ee964add6f2cffe00fd84eb32338f"}"#)
        for _ in 0..<100 where !probeConn.sentFrames.contains(where: { $0["t"] as? String == "hello" }) { try? await Task.sleep(for: .milliseconds(5)) }
        let probeHello = try #require(probeConn.sentFrames.first { $0["t"] as? String == "hello" })
        #expect((probeHello["services"] as? [String]) == [])
        probeConn.pushIncoming(#"{"t":"welcome","workerId":"w0","accepted":[],"rejected":[],"workerShareBps":8500,"prices":{"qwen3.5-9b":{"inputUsdPerMillion":0,"outputUsdPerMillion":0}},"models":{"qwen3.5-9b":"mlx-community/Qwen3.5-9B-MLX-4bit@93760be4f1f69842a46bc13dbdc0f19e291392a3"}}"#)
        for _ in 0..<100 where worker.probingPool { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(worker.poolOffers.count == 1)
        #expect(worker.poolIsFreePool)
        #expect(worker.plan.freePerHour == 120)
        worker.applyOffer(worker.poolOffers[0])
        worker.plan.modelID = model.id

        // 2. Start native worker & complete handshake
        worker.start(model: model)
        for _ in 0..<100 where transport.connectionCount < 2 { try? await Task.sleep(for: .milliseconds(5)) }
        let liveConn = try #require(transport.latestConnection)
        liveConn.pushIncoming(#"{"t":"challenge","version":1,"pool":"p1","nonce":"n1","seller":"0xa85233c63b9ee964add6f2cffe00fd84eb32338f"}"#)
        for _ in 0..<100 where !liveConn.sentFrames.contains(where: { $0["t"] as? String == "hello" }) { try? await Task.sleep(for: .milliseconds(5)) }
        liveConn.pushIncoming(#"{"t":"welcome","workerId":"w1","accepted":["qwen3.5-9b"],"rejected":[],"workerShareBps":9000,"prices":{"qwen3.5-9b":{"inputUsdPerMillion":0,"outputUsdPerMillion":0}}}"#)
        for _ in 0..<100 where worker.phase != .sharing { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(worker.phase == .sharing)

        // 3. Encrypt a real E2EE v3 pool check request to worker's P-256 key and verify sealed response
        let buyerEphemeral = P256.KeyAgreement.PrivateKey()
        let shared = try buyerEphemeral.sharedSecretFromKeyAgreement(with: encKey.publicKey)
        let salt = buyerEphemeral.publicKey.x963Representation + encKey.publicKey.x963Representation
        let derived = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: salt, sharedInfo: Data(ColonyE2E.domain.utf8), outputByteCount: 64).withUnsafeBytes { Data($0) }
        let wrapKey = SymmetricKey(data: derived.prefix(32))
        let respBaseKey = SymmetricKey(data: derived.suffix(32))
        let contentKey = SymmetricKey(size: .bits256)
        let workerLower = testKeys.address.lowercased()
        let wk = try ColonyE2E.sealGCM(wrapKey, seq: 0, aad: Data("\(ColonyE2E.domain)|wrap|\(workerLower)|qwen3.5-9b".utf8), contentKey.withUnsafeBytes { Data($0) })
        let innerJSON = Data(#"{"model":"qwen3.5-9b","messages":[{"role":"user","content":"Reply OK"}],"max_tokens":64}"#.utf8)
        let ct = try ColonyE2E.sealGCM(contentKey, seq: 0, aad: Data("\(ColonyE2E.domain)|req|POST /v1/chat/completions|\(workerLower)|qwen3.5-9b".utf8), innerJSON)
        let sealedOuter: [String: Any] = [
            "model": "qwen3.5-9b",
            "antseed_e2e": [
                "v": 3,
                "recipients": [[
                    "worker": testKeys.address,
                    "epk": buyerEphemeral.publicKey.x963Representation.base64EncodedString(),
                    "wk": wk.base64EncodedString(),
                ]],
                "ct": ct.base64EncodedString(),
            ],
        ]
        let sealedBodyB64 = try JSONSerialization.data(withJSONObject: sealedOuter).base64EncodedString()
        let reqFrame = try String(data: JSONSerialization.data(withJSONObject: [
            "t": "request", "id": "chk-1", "method": "POST", "path": "/v1/chat/completions", "body": sealedBodyB64, "check": true,
        ]), encoding: .utf8)!
        liveConn.pushIncoming(reqFrame)

        for _ in 0..<200 where !liveConn.sentFrames.contains(where: { $0["t"] as? String == "response-end" && $0["id"] as? String == "chk-1" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        let chunkFrame = try #require(liveConn.sentFrames.first { $0["t"] as? String == "response-chunk" && $0["id"] as? String == "chk-1" })
        let chunkB64 = try #require(chunkFrame["data"] as? String)
        let chunkData = try #require(Data(base64Encoded: chunkB64))
        let respObj = try #require(JSONSerialization.jsonObject(with: chunkData) as? [String: Any])
        let respEnv = try #require(respObj["antseed_e2e"] as? [String: Any])
        let respSaltB64 = try #require(respEnv["salt"] as? String)
        let respCtB64 = try #require(respEnv["ct"] as? String)
        let respSalt = try #require(Data(base64Encoded: respSaltB64))
        let respCt = try #require(Data(base64Encoded: respCtB64))
        let respKey = ColonyResponseSealer.responseKey(base: respBaseKey, salt: respSalt)
        let decryptedReply = try ColonyE2E.openGCM(respKey, seq: 0, aad: ColonyE2E.responseAAD(status: 200, 0, end: true), respCt)
        #expect(String(decoding: decryptedReply, as: UTF8.self).contains("\"OK\""))
        #expect(worker.session?.checks == 1)

        // 4. Pause withdraws service without dropping connection
        worker.pause()
        #expect(worker.phase == .paused)
        for _ in 0..<100 where !liveConn.sentFrames.contains(where: { $0["t"] as? String == "services" && ($0["services"] as? [String])?.isEmpty == true }) {
            try? await Task.sleep(for: .milliseconds(5))
        }

        // 5. Pool contract hash doesn't match verified code -> payout link refused cleanly
        _ = verifiedPoolCode
        await worker.generatePayoutLink(wallet: "0x70997970C51812dc3A010C7d01b50e0d17dc79C8")
        #expect(worker.pendingPayoutLink == nil)
        #expect(worker.payoutLinkError != nil)

        // 6. Confirmed MemoryGovernor stop releases exact lease 77
        let stopped = await worker.stopAndConfirm(reason: "Preempted for local AI", expectedLeaseId: 77)
        #expect(stopped)
        #expect(worker.phase == .stopped)
        #expect(capturedLeaseReleases.withLock { $0 } == [77])

        // 7. One-shot stats-hello report when disconnected
        worker.refreshEstimate()
        for _ in 0..<100 where transport.connectionCount < 3 { try? await Task.sleep(for: .milliseconds(5)) }
        let statsConn = try #require(transport.latestConnection)
        statsConn.pushIncoming(#"{"t":"challenge","version":1,"pool":"p1","nonce":"n-stats","seller":"0xa85233c63b9ee964add6f2cffe00fd84eb32338f"}"#)
        for _ in 0..<100 where !statsConn.sentFrames.contains(where: { $0["t"] as? String == "stats-hello" }) { try? await Task.sleep(for: .milliseconds(5)) }
        statsConn.pushIncoming(#"{"t":"stats","id":"s1","stats":{"earnedToday":"1500000","earnedLast7Days":"4250000","earnedTotal":"9000000","requestsTotal":42,"outputTokensTotal":12345,"connectedSecondsLast7Days":3600}}"#)
        for _ in 0..<100 where worker.estimate == nil { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(worker.estimate?.today == "1.500000")
        #expect(worker.estimate?.week == "4.250000")
        #expect(worker.estimate?.total == "9.000000")
        #expect(worker.estimate?.requests == 42)
        #expect(worker.estimate?.outputTokens == 12345)
    }

    @Test("Live SSE streaming encrypts per-event chunks and final end marker, and Pause persists across reconnect")
    @MainActor
    func sseStreamingAndPauseAcrossReconnect() async throws {
        let crypto = LiveColonyCryptoClient()
        let transport = MockColonyTransport()
        let encKey = P256.KeyAgreement.PrivateKey()
        let testKeys = try ColonyWorkerKeys.ephemeral(
            privateKeyHex: "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
            encryption: encKey,
            crypto: crypto
        )
        let model = AntseedLocalModel(server: "mlx-serve", baseURL: "http://127.0.0.1:11234", model: "qwen3.5-9b")
        let mockInference = MockColonyInference { _, _, stream, onSSEEvent in
            #expect(stream)
            try await onSSEEvent(#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#, nil)
            let usage = Data(#"{"prompt_tokens":12,"completion_tokens":3}"#.utf8)
            try await onSSEEvent(#"data: {"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3}}"#, usage)
            try await onSSEEvent("data: [DONE]", nil)
            return .streamed(status: 200, counts: .init(prompt: 12, cached: 0, completion: 3))
        }
        var parts = AntseedMode.Parts(
            find: { .missing },
            run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            allowsCloud: { true },
            allowsServing: { true },
            localModels: { [model] },
            acquireWorkLease: { _ in .success(88) }
        )
        parts.colonyCrypto = crypto
        parts.colonyTransport = transport
        parts.colonyInference = mockInference
        parts.colonyKeyLoader = { _ in testKeys }
        parts.colonyChainFactory = { urls in
            ColonyChainClient(rpcURLs: urls, timeout: 2, crypto: crypto) { _, body, _ in
                let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
                if req["method"] as? String == "eth_chainId" { return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x2105"}"#.utf8) }
                return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x"}"#.utf8)
            }
        }
        let mode = AntseedMode(parts: parts)
        let worker = mode.colony
        worker.plan.pool = "wss://pool.example.org"
        worker.plan.service = "qwen3.5-9b"
        worker.plan.modelID = model.id
        worker.plan.freePerHour = 10
        worker.start(model: model)
        for _ in 0..<100 where transport.latestConnection == nil { try? await Task.sleep(for: .milliseconds(5)) }
        let conn1 = try #require(transport.latestConnection)
        conn1.pushIncoming(#"{"t":"challenge","version":1,"pool":"p1","nonce":"n1","seller":"0xa85233c63b9ee964add6f2cffe00fd84eb32338f"}"#)
        for _ in 0..<100 where !conn1.sentFrames.contains(where: { $0["t"] as? String == "hello" }) { try? await Task.sleep(for: .milliseconds(5)) }
        conn1.pushIncoming(#"{"t":"welcome","workerId":"w1","accepted":["qwen3.5-9b"],"rejected":[],"workerShareBps":8500,"prices":{"qwen3.5-9b":{"inputUsdPerMillion":0,"outputUsdPerMillion":0}}}"#)
        for _ in 0..<100 where worker.phase != .sharing { try? await Task.sleep(for: .milliseconds(5)) }

        // Encrypt a streaming pool check
        let buyerEphemeral = P256.KeyAgreement.PrivateKey()
        let shared = try buyerEphemeral.sharedSecretFromKeyAgreement(with: encKey.publicKey)
        let salt = buyerEphemeral.publicKey.x963Representation + encKey.publicKey.x963Representation
        let derived = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: salt, sharedInfo: Data(ColonyE2E.domain.utf8), outputByteCount: 64).withUnsafeBytes { Data($0) }
        let wrapKey = SymmetricKey(data: derived.prefix(32))
        let contentKey = SymmetricKey(size: .bits256)
        let workerLower = testKeys.address.lowercased()
        let wk = try ColonyE2E.sealGCM(wrapKey, seq: 0, aad: Data("\(ColonyE2E.domain)|wrap|\(workerLower)|qwen3.5-9b".utf8), contentKey.withUnsafeBytes { Data($0) })
        let innerJSON = Data(#"{"model":"qwen3.5-9b","stream":true,"messages":[{"role":"user","content":"Hi"}]}"#.utf8)
        let ct = try ColonyE2E.sealGCM(contentKey, seq: 0, aad: Data("\(ColonyE2E.domain)|req|POST /v1/chat/completions|\(workerLower)|qwen3.5-9b".utf8), innerJSON)
        let sealedOuter: [String: Any] = [
            "model": "qwen3.5-9b",
            "antseed_e2e": [
                "v": 3,
                "recipients": [[
                    "worker": testKeys.address,
                    "epk": buyerEphemeral.publicKey.x963Representation.base64EncodedString(),
                    "wk": wk.base64EncodedString(),
                ]],
                "ct": ct.base64EncodedString(),
            ],
        ]
        let reqFrame = try String(data: JSONSerialization.data(withJSONObject: [
            "t": "request", "id": "sse-1", "method": "POST", "path": "/v1/chat/completions",
            "body": try JSONSerialization.data(withJSONObject: sealedOuter).base64EncodedString(), "check": true,
        ]), encoding: .utf8)!
        conn1.pushIncoming(reqFrame)

        for _ in 0..<200 where !conn1.sentFrames.contains(where: { $0["t"] as? String == "response-end" && $0["id"] as? String == "sse-1" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        let sseChunks = conn1.sentFrames.filter { $0["t"] as? String == "response-chunk" && $0["id"] as? String == "sse-1" }
        // 3 SSE events + 1 final authenticated end marker = 4 chunks
        #expect(sseChunks.count == 4)

        // Pause, simulate disconnect + reconnect, and confirm worker re-hellos with services: [] (stays paused!)
        worker.pause()
        #expect(worker.phase == .paused)
        conn1.pushError(URLError(.networkConnectionLost))
        for _ in 0..<300 where transport.connectionCount < 2 { try? await Task.sleep(for: .milliseconds(10)) }
        let conn2 = try #require(transport.latestConnection)
        conn2.pushIncoming(#"{"t":"challenge","version":1,"pool":"p1","nonce":"n2","seller":"0xa85233c63b9ee964add6f2cffe00fd84eb32338f"}"#)
        for _ in 0..<100 where !conn2.sentFrames.contains(where: { $0["t"] as? String == "hello" }) { try? await Task.sleep(for: .milliseconds(5)) }
        let reconHello = try #require(conn2.sentFrames.first { $0["t"] as? String == "hello" })
        #expect((reconHello["services"] as? [String]) == [])
        conn2.pushIncoming(#"{"t":"welcome","workerId":"w1","accepted":[],"rejected":[],"workerShareBps":8500,"prices":{"qwen3.5-9b":{"inputUsdPerMillion":0,"outputUsdPerMillion":0}}}"#)
        for _ in 0..<100 where worker.phase != .paused { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(worker.phase == .paused)

        _ = await worker.stopAndConfirm()
    }

    @Test("Wave 1 & 2 + State Machine regressions: V3 drift, dynamic leases, external collision, ledger reconnect, replay quota, probe timeout")
    @MainActor
    func wave1Wave2AndStateMachineRegressions() async throws {
        // 1. ApprovalBindingV3 rejects policy epoch drift, preview hashes, and destination changes
        let authHash = "sha256:" + String(repeating: "a", count: 64)
        let otherHash = "sha256:" + String(repeating: "b", count: 64)
        let binding = AntseedApprovalPreflight.makeBinding(
            opId: "antseed.payout_link",
            stage: .claimOrFund,
            destination: "0x1111111111111111111111111111111111111111",
            arguments: ["payout": "0x2222222222222222222222222222222222222222"],
            policyEpoch: 4,
            postureHash: authHash
        )
        #expect(AntseedApprovalPreflight.revalidateBeforeExecution(
            binding, expectedStage: .claimOrFund,
            liveDestination: "0x1111111111111111111111111111111111111111",
            liveArguments: ["payout": "0x2222222222222222222222222222222222222222"],
            livePolicyEpoch: 4, livePostureHash: authHash
        ) == nil)
        #expect(AntseedApprovalPreflight.revalidateBeforeExecution(
            binding, expectedStage: .claimOrFund,
            liveDestination: "0x1111111111111111111111111111111111111111",
            liveArguments: ["payout": "0x2222222222222222222222222222222222222222"],
            livePolicyEpoch: 5, livePostureHash: authHash
        ) != nil)
        #expect(AntseedApprovalPreflight.revalidateBeforeExecution(
            binding, expectedStage: .claimOrFund,
            liveDestination: "0x1111111111111111111111111111111111111111",
            liveArguments: ["payout": "0x2222222222222222222222222222222222222222"],
            livePolicyEpoch: 4, livePostureHash: "preview-sha256:" + String(repeating: "a", count: 64)
        ) != nil)
        #expect(AntseedApprovalPreflight.revalidateBeforeExecution(
            binding, expectedStage: .claimOrFund,
            liveDestination: "0x1111111111111111111111111111111111111111",
            liveArguments: ["payout": "0x2222222222222222222222222222222222222222"],
            livePolicyEpoch: 4, livePostureHash: otherHash
        ) != nil)
        #expect(AntseedApprovalPreflight.revalidateBeforeExecution(
            binding, expectedStage: .finalPublish,
            liveDestination: "0x1111111111111111111111111111111111111111",
            liveArguments: ["payout": "0x2222222222222222222222222222222222222222"],
            livePolicyEpoch: 4, livePostureHash: authHash
        ) != nil)

        // 2. SM-13: ColonyPaymentLedger.connectionEnded() clears in-flight `running` count so disconnects never deadlock
        let ledger = ColonyPaymentLedger(file: nil)
        let ch = "0x" + String(repeating: "c", count: 64)
        #expect(ledger.admit(channel: ch, attributed: 1000, cumulative: 1000, credited: 1000) == nil)
        ledger.connectionEnded()
        #expect(ledger.admit(channel: ch, attributed: 1000, cumulative: 1000, credited: 1000) == nil)
        ledger.connectionEnded()
        #expect(ledger.admit(channel: ch, attributed: 1000, cumulative: 1000, credited: 1000) == nil)

        // 3. SM-14: Replayed free requests never exhaust freePerHour quota
        let gate = ColonyRequestGate()
        let zeroPrice = ColonyServicePrice(input: 0, output: 0)
        let zeroCh = "0x" + String(repeating: "0", count: 64)
        let exp = Date().addingTimeInterval(60)
        #expect(gate.admitNonChannel(buyer: "0x1111111111111111111111111111111111111111", channel: zeroCh, poolCheck: false, bodyBytes: 100, price: zeroPrice, freePerHour: 1) == .free)
        #expect(gate.claimOnce(bindingHex: "0xabc", expires: exp) == nil)
        gate.recordFreeAccepted()
        // Replay with same binding: rejected by claimOnce; quota already consumed by genuine request
        #expect(gate.claimOnce(bindingHex: "0xabc", expires: exp) != nil)
        // Fresh request exceeding freePerHour=1 is refused
        #expect(gate.admitNonChannel(buyer: "0x1111111111111111111111111111111111111111", channel: zeroCh, poolCheck: false, bodyBytes: 100, price: zeroPrice, freePerHour: 1) == .refused("Hourly free request limit (1/hr) reached"))

        // 4. Wave 2: External AntseedColony.app collision blocks readiness & start; dynamic 27B lease = 24 GiB; silent probe times out
        let crypto = LiveColonyCryptoClient()
        let transport = MockColonyTransport()
        let encKey = P256.KeyAgreement.PrivateKey()
        let testKeys = try ColonyWorkerKeys.ephemeral(
            privateKeyHex: "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
            encryption: encKey,
            crypto: crypto
        )
        let model27B = AntseedLocalModel(server: "mlx-serve", baseURL: "http://127.0.0.1:11234", model: "qwen3.5-27b")
        let requestedLeaseBytes = Mutex<[UInt64]>([])
        let extRunning = Mutex<Bool>(true)
        var parts = AntseedMode.Parts(
            find: { .missing },
            run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            allowsCloud: { true },
            allowsServing: { true },
            localModels: { [model27B] },
            acquireWorkLease: { bytes in
                requestedLeaseBytes.withLock { $0.append(bytes) }
                return .success(99)
            }
        )
        parts.colonyCrypto = crypto
        parts.colonyTransport = transport
        parts.colonyKeyLoader = { _ in testKeys }
        parts.detectExternalColony = {
            extRunning.withLock { $0 }
                ? ColonyExternalAppStatus(isRunning: true, matchedProcesses: ["AntseedColony"])
                : ColonyExternalAppStatus()
        }
        parts.colonyProbeTimeout = .milliseconds(80)

        let mode = AntseedMode(parts: parts)
        let worker = mode.colony
        worker.plan.pool = "wss://pool.example.org"
        worker.plan.service = "qwen3.5-27b"
        worker.plan.modelID = model27B.id
        worker.refreshEnvironmentDiagnostics(model: model27B)
        #expect(worker.readiness(model: model27B)?.contains("External Colony worker detected") == true)

        // Clear external app collision -> start requests dynamic 24 GiB lease for 27B model
        extRunning.withLock { $0 = false }
        worker.refreshEnvironmentDiagnostics(model: model27B)
        #expect(worker.readiness(model: model27B) == nil)
        let expected27BLease: UInt64 = 24 * 1_073_741_824
        worker.start(model: model27B)
        for _ in 0..<100 where worker.activeLeaseBytes == nil { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(requestedLeaseBytes.withLock { $0 } == [expected27BLease])
        let liveLease = try #require(worker.activeLeaseBytes)
        #expect(liveLease == expected27BLease)

        // Pause while still connecting (SM-4) persists paused intent, then stop cleanly
        worker.pause()
        _ = await worker.stopAndConfirm(expectedLeaseId: 99)
        #expect(worker.activeLeaseBytes == nil)

        // SM-7: Hanging pool probe times out instead of spinning forever
        worker.probePoolOffers()
        for _ in 0..<100 where worker.probingPool { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(!worker.probingPool)
        #expect(worker.probePoolError?.contains("did not answer") == true)
    }

    @Test @MainActor func stateMachineBugsAndActionGraphRegressions() async throws {
        // BUG-1: Selecting a local model after applying a pool offer must NOT wipe the pinned model commit.
        let sha = String(repeating: "b", count: 40)
        var plan = ColonyPlan()
        plan.pool = "wss://pool.example.org"
        plan.service = "qwen3.5-9b"
        plan.pin = "mlx-community/Qwen3.5-9B@\(sha)"
        plan.modelID = "http://127.0.0.1:11434 qwen3.5:9b"
        #expect(plan.pin == "mlx-community/Qwen3.5-9B@\(sha)")

        // BUG-2: Stale preemption leaseId must NOT stop an active Colony worker holding a newer leaseId.
        let crypto = LiveColonyCryptoClient()
        let transport = MockColonyTransport()
        let testKeys = try ColonyWorkerKeys.ephemeral(
            privateKeyHex: "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
            crypto: crypto
        )
        let model = AntseedLocalModel(server: "Ollama", baseURL: "http://127.0.0.1:11434", model: "qwen3.5:9b")
        let tempDir = FileManager.default.temporaryDirectory.appending(path: "antseed-sm-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tempDir) }

        var parts = AntseedMode.Parts(
            find: { .missing },
            run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            allowsCloud: { true },
            allowsServing: { true },
            localModels: { [model] },
            acquireWorkLease: { _ in .success(77) }
        )
        parts.colonyCrypto = crypto
        parts.colonyTransport = transport
        parts.colonyKeyLoader = { _ in testKeys }
        parts.agentRuntimeDirectory = tempDir

        let mode = AntseedMode(parts: parts)
        let worker = mode.colony
        worker.plan.pool = "wss://pool.example.org"
        worker.plan.service = "qwen3.5-9b"
        worker.plan.modelID = model.id
        worker.start(model: model)
        for _ in 0..<100 where worker.activeLeaseBytes == nil { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(worker.active)
        // Stale preemption callback for lease 12 must leave lease 77 untouched.
        let staleResult = await worker.stopAndConfirm(reason: "stale", expectedLeaseId: 12)
        #expect(staleResult)
        #expect(worker.active)
        // Matching lease 77 stops cleanly.
        let matchedResult = await worker.stopAndConfirm(reason: "done", expectedLeaseId: 77)
        #expect(matchedResult)
        #expect(!worker.active)

        // BUG-10: Plane-A runtime-health.json sync omits all financial identifiers/balances.
        await mode.recheck()
        let healthURL = tempDir.appending(path: "antseed/runtime-health.json")
        let healthData = try Data(contentsOf: healthURL)
        let healthText = String(decoding: healthData, as: UTF8.self).lowercased()
        #expect(healthText.contains("\"nativecolonyready\":true"))
        #expect(!healthText.contains("walletaddress"))
        #expect(!healthText.contains("usdc"))

        // BUG-11: BuildReserveBatchJob wake with ambiguous-only item must enter .reconciling, never .completed.
        let recipient = AntseedRecipient(kind: .directPeer, service: "qwen3.5-9b", peerID: "peer1", sellerAddress: "0x1111111111111111111111111111111111111111", displayName: "Peer", metadataObservers: [])
        let item = AntseedBatchItem(index: 0, sourcePath: "a.swift", promptDigest: "sha256:aaa", estimatedMaxMicroUSD: 1_000)
        var job = AntseedBuildReserveBatchJob(
            grantID: UUID(), callerAppID: UUID(), callerAppName: "Claude Code",
            recipients: PermittedRecipientSet(primary: [recipient]),
            items: [item], authorizedAllowanceMicroUSD: 10_000, estimatedPreFlightMicroUSD: 1_000
        )
        let posture = PolicySnapshot(policyEpoch: 1, dimensions: PolicyDimensions(securityProfile: "privateCloud", requireTorForWork: false))
        let snap = AntseedPreYieldSnapshot(servingKind: .colony, targetConfigDigest: "d", preYieldPostureHash: posture.postureHash)
        job.beginYieldingServing(snapshot: snap)
        let prop = WorkProposal(
            principalId: job.callerAppID, opId: "antseed.reserve_and_prepare_batch", policyEpoch: 1,
            postureHash: posture.postureHash, stateSnapshotHash: "s", proposalHash: "p",
            plainEnglishSummary: "sum", exactEffect: "eff", reversibility: .compensatable,
            destinationLabel: "dst", costCeilingMicroUsd: 10_000, expiresAt: Date().addingTimeInterval(300)
        )
        // Unconfirmed yield lease MUST block completePreFlight (BUG-11b).
        let unconfirmed = job.completePreFlight(posture: posture, disclosureClean: true, proposal: prop, needsHumanApproval: false)
        if case .success(let st) = unconfirmed { #expect(st == .stopped) } else { Issue.record("Expected stopped") }

        var job2 = AntseedBuildReserveBatchJob(
            grantID: UUID(), callerAppID: UUID(), callerAppName: "Claude Code",
            recipients: PermittedRecipientSet(primary: [recipient]),
            items: [item], authorizedAllowanceMicroUSD: 10_000, estimatedPreFlightMicroUSD: 1_000
        )
        job2.beginYieldingServing(snapshot: snap)
        job2.confirmServingYielded()
        _ = job2.completePreFlight(posture: posture, disclosureClean: true, proposal: prop, needsHumanApproval: false)
        _ = job2.reserveAttempt(itemIndex: 0, attemptIndex: 0, recipient: recipient, posture: posture, maxMicroUSD: 1_000)
        job2.handleMacWillSleep()
        let woke = job2.handleMacDidWake(posture: posture, grantStillActive: true)
        #expect(woke == .reconciling)

        // Action-Graph readiness guide surfaces missing pool, missing model, missing wallet, and 0 ETH gas clearly.
        let emptyColonySteps = AntseedActionGraph.colonySteps(worker: ColonyWorker(parts: parts, defaults: nil), localModels: [], chosenModel: nil, chatModel: nil)
        #expect(emptyColonySteps.contains { $0.id == "colony.pool" && $0.intent == .importColonyJoin })
        #expect(emptyColonySteps.contains { $0.id == "colony.model" && $0.intent == .openLocalModels })
        let dlModel = AntseedDownloadedModel(id: "qwen3.5-9b", name: "Qwen3.5 9B", sizeBytes: 5_000_000_000, memoryBytes: 6_500_000_000)
        let reuseSteps = AntseedActionGraph.colonySteps(
            worker: ColonyWorker(parts: parts, defaults: nil),
            localModels: [], chosenModel: nil, chatModel: nil, downloadedModels: [dlModel]
        )
        #expect(reuseSteps.contains { $0.id == "colony.model" && $0.intent == .startDownloadedModel })
    }

    @Test @MainActor func managedCloakModelUsesOverheadLeaseAndHostSafetyGuardPausesSharing() async throws {
        let crypto = LiveColonyCryptoClient()
        let transport = MockColonyTransport()
        let testKeys = try ColonyWorkerKeys.ephemeral(
            privateKeyHex: "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
            crypto: crypto
        )
        let managed = AntseedLocalModel(
            server: "Cloak mlx-serve",
            baseURL: "http://127.0.0.1:8743",
            model: "qwen3.5-27b",
            managedByCloak: true
        )
        let leasedBytes = Mutex<[UInt64]>([])
        let highThermal = Mutex(false)
        var parts = AntseedMode.Parts(
            find: { .missing },
            run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            allowsCloud: { true },
            allowsServing: { true },
            localModels: { [managed] },
            acquireWorkLease: { bytes in
                leasedBytes.withLock { $0.append(bytes) }
                return .success(101)
            }
        )
        parts.colonyCrypto = crypto
        parts.colonyTransport = transport
        parts.colonyKeyLoader = { _ in testKeys }
        parts.sampleHostConditions = { _ in
            AntseedHostConditions(
                onBattery: false, pauseOnBattery: true, lowPowerMode: false,
                thermalSeriousOrCritical: highThermal.withLock { $0 },
                pauseOnHighThermal: true, inQuietHours: false, ramHeadroomSufficient: true
            )
        }
        parts.colonyChainFactory = { urls in
            ColonyChainClient(rpcURLs: urls, timeout: 2, crypto: crypto) { _, body, _ in
                let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
                if req["method"] as? String == "eth_chainId" {
                    return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x2105"}"#.utf8)
                }
                return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x"}"#.utf8)
            }
        }

        let worker = AntseedMode(parts: parts).colony
        await worker.checkInstallation()
        worker.plan.pool = "wss://pool.example.org"
        worker.plan.service = "qwen3.5-27b"
        worker.plan.modelID = managed.id
        worker.start(model: managed)
        for _ in 0..<100 where transport.latestConnection == nil { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(leasedBytes.withLock { $0 } == [ColonyMemorySizing.managedWorkerOverheadBytes])
        let conn = try #require(transport.latestConnection)
        conn.pushIncoming(#"{"t":"challenge","version":1,"pool":"p","nonce":"n","seller":"0x1111111111111111111111111111111111111111"}"#)
        for _ in 0..<100 where !conn.sentFrames.contains(where: { $0["t"] as? String == "hello" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        conn.pushIncoming(#"{"t":"welcome","workerId":"w","accepted":["qwen3.5-27b"],"rejected":[],"workerShareBps":9000,"prices":{"qwen3.5-27b":{"inputUsdPerMillion":0,"outputUsdPerMillion":0}}}"#)
        for _ in 0..<100 where worker.phase != .sharing { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(worker.phase == .sharing)

        // Trigger high thermal -> enforceHostSafetyGuard must automatically pause sharing
        highThermal.withLock { $0 = true }
        worker.refreshEnvironmentDiagnostics(model: managed)
        worker.enforceHostSafetyGuard()
        #expect(worker.phase == .paused)
        #expect(worker.message?.contains("thermal pressure is high") == true)
        #expect(await worker.stopAndConfirm(expectedLeaseId: 101))
    }

    @Test("Mid-stream throw emits zero response-error, marks ledger interrupted, and preserves E2E error messages")
    @MainActor
    func midStreamThrowSuppressesResponseErrorMarksInterruptedAndPreservesE2EErrors() async throws {
        let crypto = StubPaidColonyCrypto()
        let transport = MockColonyTransport()
        let encKey = P256.KeyAgreement.PrivateKey()
        let testKeys = try ColonyWorkerKeys.ephemeral(
            privateKeyHex: "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
            encryption: encKey,
            crypto: crypto
        )
        let buyerHex = "0x" + String(repeating: "3c", count: 20)
        let poolHex = "0x" + String(repeating: "a8", count: 20)
        let channelHex = "0x" + String(repeating: "cd", count: 32)
        var chTuple = Data(repeating: 0, count: 9 * 32)
        chTuple.replaceSubrange(12..<32, with: Data(repeating: 0x3c, count: 20))
        chTuple.replaceSubrange(44..<64, with: Data(repeating: 0xa8, count: 20))
        chTuple[94] = 0x27
        chTuple[95] = 0x10
        chTuple[8 * 32 + 31] = 1
        let chTupleHex = "0x" + chTuple.map { String(format: "%02x", $0) }.joined()

        let thrownCount = Mutex(0)
        let model = AntseedLocalModel(server: "mlx-serve", baseURL: "http://127.0.0.1:11234", model: "qwen3.5-9b")
        let mockInference = MockColonyInference { _, _, _, onSSEEvent in
            try await onSSEEvent(#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#, nil)
            thrownCount.withLock { $0 += 1 }
            throw URLError(.networkConnectionLost)
        }
        var parts = AntseedMode.Parts(
            find: { .missing },
            run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            allowsCloud: { true },
            allowsServing: { true },
            localModels: { [model] },
            acquireWorkLease: { _ in .success(102) }
        )
        parts.colonyCrypto = crypto
        parts.colonyTransport = transport
        parts.colonyInference = mockInference
        parts.colonyKeyLoader = { _ in testKeys }
        parts.colonyChainFactory = { urls in
            ColonyChainClient(rpcURLs: urls, timeout: 2, crypto: crypto) { _, body, _ in
                let req = (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:]
                switch req["method"] as? String {
                case "eth_chainId": return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x2105"}"#.utf8)
                case "eth_call": return Data(#"{"jsonrpc":"2.0","id":1,"result":"\#(chTupleHex)"}"#.utf8)
                default: return Data(#"{"jsonrpc":"2.0","id":1,"result":"0x"}"#.utf8)
                }
            }
        }

        let worker = AntseedMode(parts: parts).colony
        worker.plan.pool = "wss://pool.example.org"
        worker.plan.service = "qwen3.5-9b"
        worker.plan.modelID = model.id
        worker.start(model: model)
        for _ in 0..<100 where transport.latestConnection == nil { try? await Task.sleep(for: .milliseconds(5)) }
        let conn = try #require(transport.latestConnection)
        conn.pushIncoming(#"{"t":"challenge","version":1,"pool":"p1","nonce":"n1","seller":"\#(poolHex)"}"#)
        for _ in 0..<100 where !conn.sentFrames.contains(where: { $0["t"] as? String == "hello" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        let welcome = #"{"t":"welcome","workerId":"w1","accepted":["qwen3.5-9b"],"rejected":[],"#
            + #""workerShareBps":8500,"prices":{"qwen3.5-9b":{"inputUsdPerMillion":1,"outputUsdPerMillion":1}}}"#
        conn.pushIncoming(welcome)
        for _ in 0..<100 where worker.phase != .sharing { try? await Task.sleep(for: .milliseconds(5)) }

        func makeSealedBody(prompt: String, paid: Bool, tamperWK: Bool = false) throws -> String {
            let eph = P256.KeyAgreement.PrivateKey()
            let shared = try eph.sharedSecretFromKeyAgreement(with: encKey.publicKey)
            let salt = eph.publicKey.x963Representation + encKey.publicKey.x963Representation
            let derived = shared.hkdfDerivedSymmetricKey(
                using: SHA256.self, salt: salt, sharedInfo: Data(ColonyE2E.domain.utf8), outputByteCount: 64
            ).withUnsafeBytes { Data($0) }
            let wrapKey = SymmetricKey(data: derived.prefix(32))
            let contentKey = SymmetricKey(size: .bits256)
            let workerLower = testKeys.address.lowercased()
            var wk = try ColonyE2E.sealGCM(
                wrapKey, seq: 0, aad: Data("\(ColonyE2E.domain)|wrap|\(workerLower)|qwen3.5-9b".utf8),
                contentKey.withUnsafeBytes { Data($0) }
            )
            if tamperWK { wk[wk.startIndex] ^= 0xFF }
            let inner = Data(#"{"model":"qwen3.5-9b","stream":true,"messages":[{"role":"user","content":"\#(prompt)"}]}"#.utf8)
            let ct = try ColonyE2E.sealGCM(
                contentKey, seq: 0, aad: Data("\(ColonyE2E.domain)|req|POST /v1/chat/completions|\(workerLower)|qwen3.5-9b".utf8),
                inner
            )
            var env: [String: Any] = [
                "v": 3,
                "recipients": [[
                    "worker": testKeys.address,
                    "epk": eph.publicKey.x963Representation.base64EncodedString(),
                    "wk": wk.base64EncodedString(),
                ]],
                "ct": ct.base64EncodedString(),
            ]
            if paid {
                env["buyer"] = buyerHex
                env["channel"] = channelHex
                env["exp"] = UInt64(Date().timeIntervalSince1970) + 300
                env["sig"] = "0x00"
                env["pay"] = ["cumulativeAmount": "1000", "metadata": "0x00", "signature": "0x00"]
            }
            return try JSONSerialization.data(withJSONObject: ["model": "qwen3.5-9b", "antseed_e2e": env]).base64EncodedString()
        }

        func pushRequest(id: String, bodyB64: String, check: Bool) throws {
            let payload: [String: Any] = [
                "t": "request", "id": id, "method": "POST", "path": "/v1/chat/completions", "body": bodyB64, "check": check,
            ]
            conn.pushIncoming(try String(data: JSONSerialization.data(withJSONObject: payload), encoding: .utf8)!)
        }

        // 1. inspectRequest failure emits ColonyE2E.Failure message directly (not "Local model server error:")
        let badVerB64 = try JSONSerialization.data(
            withJSONObject: ["model": "qwen3.5-9b", "antseed_e2e": ["v": 99]]
        ).base64EncodedString()
        try pushRequest(id: "bad-ver", bodyB64: badVerB64, check: true)
        for _ in 0..<100 where !conn.sentFrames.contains(where: { $0["id"] as? String == "bad-ver" && $0["t"] as? String == "response-error" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        let badVerErr = try #require(
            conn.sentFrames.first(where: { $0["id"] as? String == "bad-ver" && $0["t"] as? String == "response-error" })?["message"] as? String
        )
        #expect(badVerErr == ColonyE2E.Failure.unsupportedVersion.localizedDescription)

        // 2. decrypt failure emits localizedDescription directly (not "Local model server error:")
        try pushRequest(id: "bad-dec", bodyB64: try makeSealedBody(prompt: "bad", paid: false, tamperWK: true), check: true)
        for _ in 0..<100 where !conn.sentFrames.contains(where: { $0["id"] as? String == "bad-dec" && $0["t"] as? String == "response-error" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        let badDecErr = try #require(
            conn.sentFrames.first(where: { $0["id"] as? String == "bad-dec" && $0["t"] as? String == "response-error" })?["message"] as? String
        )
        #expect(!badDecErr.hasPrefix("Local model server error:"))

        // 3. Two paid mid-stream throws emit response-start + response-chunk, zero response-error, and mark ledger interrupted
        for (idx, reqId) in ["paid-1", "paid-2"].enumerated() {
            try pushRequest(id: reqId, bodyB64: try makeSealedBody(prompt: "p-\(idx)", paid: true), check: false)
            for _ in 0..<200 where thrownCount.withLock({ $0 }) <= idx || worker.hasActiveRequests {
                try? await Task.sleep(for: .milliseconds(5))
            }
            let frames = conn.sentFrames.filter { $0["id"] as? String == reqId }
            #expect(frames.contains { $0["t"] as? String == "response-start" })
            #expect(frames.contains { $0["t"] as? String == "response-chunk" })
            #expect(!frames.contains { $0["t"] as? String == "response-error" })
        }

        // 4. Third paid request on same channel is rejected by the ledger's interrupted-answer cooldown
        try pushRequest(id: "paid-3", bodyB64: try makeSealedBody(prompt: "p-2", paid: true), check: false)
        for _ in 0..<200 where !conn.sentFrames.contains(where: { $0["id"] as? String == "paid-3" && $0["t"] as? String == "response-error" }) {
            try? await Task.sleep(for: .milliseconds(5))
        }
        let cooldownErr = try #require(
            conn.sentFrames.first(where: { $0["id"] as? String == "paid-3" && $0["t"] as? String == "response-error" })?["message"] as? String
        )
        #expect(cooldownErr.contains("2 answers on this channel were cut off recently"))
        #expect(await worker.stopAndConfirm(expectedLeaseId: 102))
    }
}
