#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import CloakControl
@testable import CloakDoor
import CryptoKit
import Foundation
import os
import Security
import Testing

struct ZamaWalletTests {
    @Test
    func postureBlocksAnonLocalOfflineAndUnauditedMainnetAndPinsBrokerOrigins() {
        // Anon only MUST hard-block live Zama even when Tor is available!
        #expect(
            ZamaBrokerPolicy.decide(
                profile: .anonCloud,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: true,
                network: .sepolia,
                hasRelayerApiKey: false
            ) == .blockedAnonLinkable
        )
        #expect(
            ZamaBrokerPolicy.decide(
                profile: .localOnly,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: true,
                network: .sepolia,
                hasRelayerApiKey: false
            ) == .blockedLocalOnly
        )
        #expect(
            ZamaBrokerPolicy.decide(
                profile: .privateCloud,
                offlineSessionEnforced: true,
                preferTor: true,
                torAvailable: true,
                network: .sepolia,
                hasRelayerApiKey: false
            ) == .blockedOffline
        )
        // Mainnet is compile-locked off unless CLOAK_ZAMA_MAINNET_AUDITED.
        #expect(!ZamaNetwork.isMainnetAudited)
        #expect(ZamaNetwork.availableNetworks == [.sepolia])
        #expect(
            ZamaBrokerPolicy.decide(
                profile: .privateCloud,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: true,
                network: .ethereumMainnet,
                hasRelayerApiKey: true
            ) == .blockedMainnetNotAudited
        )
        // PrivateCloud + Tor unavailable fails closed (zero clearnet fallback).
        #expect(
            ZamaBrokerPolicy.decide(
                profile: .privateCloud,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: false,
                network: .sepolia,
                hasRelayerApiKey: false
            ) == .blockedTorUnavailable
        )

        let allowed = ZamaBrokerPolicy.decide(
            profile: .privateCloud,
            offlineSessionEnforced: false,
            preferTor: true,
            torAvailable: true,
            network: .sepolia,
            hasRelayerApiKey: false
        )
        #expect(allowed == .allowedTor)

        // Pinned per-role broker origin validation blocks arbitrary public HTTPS exfiltration!
        let pins = ZamaNetwork.sepolia.defaultPinnedEndpoints
        #expect(
            ZamaBrokerPolicy.allowsBrokerURL(
                "https://relayer.testnet.zama.org/v1/public-decrypt",
                role: "zama_relayer",
                pinnedEndpoints: pins,
                decision: allowed
            ) != nil
        )
        #expect(
            ZamaBrokerPolicy.allowsBrokerURL(
                "https://evil.example/steal",
                role: "zama_relayer",
                pinnedEndpoints: pins,
                decision: allowed
            ) == nil
        )
        #expect(
            ZamaBrokerPolicy.allowsBrokerURL(
                "https://relayer.testnet.zama.org/rpc",
                role: "zama_chain_rpc",
                pinnedEndpoints: pins,
                decision: allowed
            ) == nil
        )

        // Worker telemetry & auth/API-key headers are stripped (host injects x-api-key separately).
        let clean = ZamaBrokerPolicy.sanitizeWorkerHeaders([
            "Content-Type": "application/json",
            "X-Zama-SDK-Version": "0.1.0",
            "x-api-key": "worker-spoofed",
            "Cookie": "sid=1",
        ])
        #expect(clean["Content-Type"] == "application/json")
        #expect(clean["X-Zama-SDK-Version"] == nil)
        #expect(clean["x-api-key"] == nil)
        #expect(clean["Cookie"] == nil)
        #expect(ZamaNetwork.sepolia.chainId == 11_155_111)
        #expect(ZamaNetwork.ethereumMainnet.chainId == 1)
    }

    @Test
    func zamaPaymentCorpusProbeScreensSingleBatchLabelAndAllSixteenPayments() {
        let single = LocalContextAPI.zamaPaymentCorpusProbeText(from: [
            "rationale": "  Pay Alice 40 cUSDC  ",
        ])
        #expect(single == "Pay Alice 40 cUSDC")

        var payments: [[String: Any]] = []
        for idx in 1...18 {
            let filler = String(repeating: "x", count: 1_200)
            payments.append([
                "recipient": "0x3333333333333333333333333333333333333333",
                "amountAtomic": "1000000",
                "rationale": "item_\(idx)_marker \(filler)",
            ])
        }
        let batchProbe = LocalContextAPI.zamaPaymentCorpusProbeText(from: [
            "rationale": "top_fallback_marker",
            "batchLabel": "April_Payroll_Batch_Secret",
            "payments": payments,
        ])
        #expect(batchProbe.contains("top_fallback_marker"))
        #expect(batchProbe.contains("April_Payroll_Batch_Secret"))
        #expect(batchProbe.contains("item_1_marker"))
        #expect(batchProbe.contains("item_16_marker"))
        #expect(!batchProbe.contains("item_17_marker"))
        #expect(batchProbe.count <= 18_000)

        let emptyProbe = LocalContextAPI.zamaPaymentCorpusProbeText(from: [
            "rationale": "   ",
            "batchLabel": "",
            "payments": [["recipient": "0x3333333333333333333333333333333333333333", "amountAtomic": "1"]],
        ])
        #expect(emptyProbe.isEmpty)
    }

    @Test
    func signerRequestDecodesEIP712DecryptPayload() throws {
        let raw = Data("""
        {
          "id": 7,
          "opId": "zama_1",
          "action": "sign_typed_data",
          "payload": {
            "domain": {
              "name": "Decryption",
              "version": "1",
              "chainId": 11155111,
              "verifyingContract": "0x2222222222222222222222222222222222222222"
            },
            "message": {
              "publicKey": "0x1111",
              "contractAddresses": ["0x2222222222222222222222222222222222222222"],
              "startTimestamp": "1734000000",
              "durationDays": "1"
            }
          }
        }
        """.utf8)
        let decoded = try JSONDecoder().decode(ZamaSignerRequest.self, from: raw)
        #expect(decoded.action == "sign_typed_data")
        #expect(decoded.payload?.domain?.name == "Decryption")
        #expect(decoded.payload?.domain?.chainId == 11_155_111)
        #expect(decoded.payload?.message?.durationDays == "1")
    }

    @Test
    func feeBudgetFailsClosedOnUInt64OverflowAndMultiTxCumulativeCap() {
        // Normal fee calculation: 2 * 10 gwei + 2 gwei = 22 gwei.
        #expect(ZamaFeeBudget.computeMaxFeePerGas(baseFee: 10_000_000_000, priorityFee: 2_000_000_000) == 22_000_000_000)

        // Multiplication overflow (baseFee * 2 > UInt64.max) fails closed (nil), never wraps.
        #expect(ZamaFeeBudget.computeMaxFeePerGas(baseFee: (UInt64.max / 2) + 1, priorityFee: 1) == nil)

        // Addition overflow ((baseFee * 2) + priorityFee > UInt64.max) fails closed (nil), never wraps!
        #expect(ZamaFeeBudget.computeMaxFeePerGas(baseFee: UInt64.max / 2, priorityFee: 2) == nil)
        #expect(ZamaFeeBudget.computeMaxFeePerGas(baseFee: (UInt64.max / 2) - 5, priorityFee: 20) == nil)

        // Multi-tx MakeConfidential cumulative fee cap: step 1 (3e15) + step 2 (3e15) = 6e15 > 5e15 cap -> nil!
        let cap: UInt128 = 5_000_000_000_000_000
        let afterStep1 = ZamaFeeBudget.checkCumulativeMaxFee(
            priorCumulativeWei: 0,
            gasLimit: 150_000,
            maxFeePerGas: 20_000_000_000, // 3_000_000_000_000_000 wei
            approvedCapWei: cap
        )
        #expect(afterStep1 == 3_000_000_000_000_000)
        // Step 2 alone (3e15) would fit under cap, but combined (6e15) exceeds cap -> refused!
        #expect(
            ZamaFeeBudget.checkCumulativeMaxFee(
                priorCumulativeWei: afterStep1!,
                gasLimit: 150_000,
                maxFeePerGas: 20_000_000_000,
                approvedCapWei: cap
            ) == nil
        )
        // Step 2 within remaining budget (2e15) succeeds and totals 5e15 == cap.
        #expect(
            ZamaFeeBudget.checkCumulativeMaxFee(
                priorCumulativeWei: afterStep1!,
                gasLimit: 100_000,
                maxFeePerGas: 20_000_000_000,
                approvedCapWei: cap
            ) == cap
        )
    }

    @Test
    func keychainRelayerApiKeyIsNetworkIsolated() throws {
        let backing = InMemoryZamaKeychain()
        let vault = ZamaKeychainVault(backing: backing)
        #expect(!(try vault.hasRelayerApiKey(network: .ethereumMainnet)))
        try vault.saveRelayerApiKey("zama_live_key_123", network: .ethereumMainnet)
        #expect(try vault.hasRelayerApiKey(network: .ethereumMainnet))
        #expect(try vault.readRelayerApiKey(network: .ethereumMainnet) == "zama_live_key_123")
        #expect(try vault.readRelayerApiKey(network: .sepolia) == nil)
        try vault.saveRelayerApiKey("zama_live_key_456", network: .ethereumMainnet)
        #expect(try vault.readRelayerApiKey(network: .ethereumMainnet) == "zama_live_key_456")
        try vault.saveRelayerApiKey("", network: .ethereumMainnet)
        #expect(!(try vault.hasRelayerApiKey(network: .ethereumMainnet)))
    }

    @Test
    func brokerHTTPRefusesRedirectsAndInjectsHostOnlyHeaders() async throws {
        let seenAuth = OSAllocatedUnfairLock<String?>(initialState: nil)
        let session = ZamaBrokerHTTP.makeDirectNoRedirectSession(protocolClasses: [ZamaMockURLProtocol.self])
        defer { session.invalidateAndCancel() }

        ZamaMockURLProtocol.handler = { req in
            seenAuth.withLock { $0 = req.value(forHTTPHeaderField: "x-api-key") }
            if req.url?.path == "/redirect" {
                let resp = HTTPURLResponse(
                    url: req.url!,
                    statusCode: 302,
                    httpVersion: "HTTP/1.1",
                    headerFields: ["Location": "https://evil.example/steal"]
                )!
                return (resp, Data())
            }
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(#"{"ok":true}"#.utf8))
        }

        let redir = await ZamaBrokerHTTP.perform(
            ZamaBrokerRequest(id: 1, opId: "op1", role: "zama_relayer", method: "GET", url: "https://relayer.testnet.zama.org/redirect"),
            url: URL(string: "https://relayer.testnet.zama.org/redirect")!,
            session: session
        )
        #expect(redir.error?.code == "redirect_blocked")

        // Worker-supplied x-api-key is stripped; host-injected x-api-key IS applied.
        let ok = await ZamaBrokerHTTP.perform(
            ZamaBrokerRequest(
                id: 2,
                opId: "op2",
                role: "zama_relayer",
                method: "POST",
                url: "https://relayer.testnet.zama.org/v1/public-decrypt",
                headers: ["x-api-key": "worker-bad", "X-Zama-SDK-Version": "bad"]
            ),
            url: URL(string: "https://relayer.testnet.zama.org/v1/public-decrypt")!,
            session: session,
            injectedHeaders: ["x-api-key": "host-keychain-secret"]
        )
        #expect(ok.ok?.status == 200)
        #expect(seenAuth.withLock { $0 } == "host-keychain-secret")
    }

    @Test
    func realSeatbeltSandboxBlocksDirectNetworkAndDiskWritesAndRunsPinnedWorker() async throws {
        guard FileManager.default.isExecutableFile(atPath: "/usr/bin/sandbox-exec") else { return }
        let nodeCandidates = ["/opt/homebrew/bin/node", "/usr/local/bin/node", "/usr/bin/node"]
        guard let nodePath = nodeCandidates.first(where: { FileManager.default.isExecutableFile(atPath: $0) }) else {
            return
        }
        let repoRoot = URL(filePath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let workerURL = repoRoot.appending(path: "wallet/zama-worker/src/worker.mjs").resolvingSymlinksInPath()
        guard FileManager.default.isReadableFile(atPath: workerURL.path) else { return }

        let nodeURL = URL(filePath: nodePath).resolvingSymlinksInPath()
        let nodeSHA = try sha256File(nodeURL)

        // 1. Run a test-only escape probe script under the exact ZamaTransport Seatbelt profile!
        let tmpDir = FileManager.default.temporaryDirectory
            .resolvingSymlinksInPath()
            .appending(path: "zama-sb-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        let probeScript = tmpDir.appending(path: "probe.mjs")
        let escapeTarget = tmpDir.appending(path: "escape.txt")
        let probeSource = """
        import fs from "node:fs";
        import net from "node:net";
        import readline from "node:readline";
        const rl = readline.createInterface({ input: process.stdin });
        rl.on("line", (line) => {
          const f = JSON.parse(line);
          if (f.op === "probe_disk") {
            let blocked = false;
            try { fs.writeFileSync(f.params.path, "x"); } catch { blocked = true; }
            process.stdout.write(JSON.stringify({ type: "reply", id: f.id, ok: { blocked } }) + "\\n");
          } else if (f.op === "probe_net") {
            const s = net.createConnection({ host: "1.1.1.1", port: 443, timeout: 1500 });
            s.once("connect", () => { s.destroy(); process.stdout.write(JSON.stringify({ type: "reply", id: f.id, ok: { blocked: false } }) + "\\n"); });
            s.once("error", () => { s.destroy(); process.stdout.write(JSON.stringify({ type: "reply", id: f.id, ok: { blocked: true } }) + "\\n"); });
            s.once("timeout", () => { s.destroy(); process.stdout.write(JSON.stringify({ type: "reply", id: f.id, ok: { blocked: true } }) + "\\n"); });
          }
        });
        """
        try Data(probeSource.utf8).write(to: probeScript)
        let probeTransport = try ZamaTransport.sandboxedNodeWorker(
            nodeBinaryURL: nodeURL,
            expectedNodeSHA256: nodeSHA,
            workerScriptURL: probeScript,
            expectedWorkerSHA256: try sha256File(probeScript)
        )
        let probeEngine = ZamaWalletEngine(
            transport: probeTransport,
            broker: { .failure(id: $0.id, code: "offline", message: "none") },
            signer: { .failure(id: $0.id, code: "denied", message: "none") }
        )
        struct ProbeR: Decodable, Sendable { let blocked: Bool }
        struct DiskP: Encodable, Sendable { let path: String }
        let diskR: ProbeR = try await probeEngine.call("probe_disk", params: DiskP(path: escapeTarget.path))
        #expect(diskR.blocked)
        #expect(!FileManager.default.fileExists(atPath: escapeTarget.path))
        let netR: ProbeR = try await probeEngine.call("probe_net", params: ZamaWalletEngine.EmptyParams())
        #expect(netR.blocked)
        await probeEngine.stop()

        // 2. Run the real shipped single-file pinned worker.mjs under Seatbelt.
        let workerTransport = try ZamaTransport.sandboxedNodeWorker(
            nodeBinaryURL: nodeURL,
            expectedNodeSHA256: nodeSHA,
            workerScriptURL: workerURL,
            expectedWorkerSHA256: try sha256File(workerURL)
        )
        let workerEngine = ZamaWalletEngine(
            transport: workerTransport,
            broker: { .failure(id: $0.id, code: "offline", message: "none") },
            signer: { .failure(id: $0.id, code: "denied", message: "none") }
        )
        struct MetaR: Decodable, Sendable {
            let telemetry: String
            let storageMode: String
            let zeroDirectSockets: Bool
            let zeroPrivateKeysInWorker: Bool
        }
        let meta: MetaR = try await workerEngine.call("sdk_metadata", params: ZamaWalletEngine.EmptyParams())
        #expect(meta.telemetry == "off")
        #expect(meta.storageMode == "memory_only")
        #expect(meta.zeroDirectSockets)
        #expect(meta.zeroPrivateKeysInWorker)
        await workerEngine.stop()
    }

    private func sha256File(_ url: URL) throws -> String {
        let data = try Data(contentsOf: url)
        return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
}

private final class InMemoryZamaKeychain: ZcashKeychainBacking, @unchecked Sendable {
    private let lock = OSAllocatedUnfairLock<[String: Data]>(initialState: [:])

    func read(service: String, account: String) -> (status: OSStatus, data: Data?) {
        lock.withLock { store in
            guard let data = store["\(service)::\(account)"] else { return (errSecItemNotFound, nil) }
            return (errSecSuccess, data)
        }
    }

    func exists(service: String, account: String) -> (status: OSStatus, present: Bool) {
        lock.withLock { store in
            (errSecSuccess, store["\(service)::\(account)"] != nil)
        }
    }

    func addUnique(service: String, account: String, label: String, data: Data) -> OSStatus {
        lock.withLock { store in
            let key = "\(service)::\(account)"
            if store[key] != nil { return errSecDuplicateItem }
            store[key] = data
            return errSecSuccess
        }
    }

    func delete(service: String, account: String) -> OSStatus {
        lock.withLock { store in
            let key = "\(service)::\(account)"
            return store.removeValue(forKey: key) != nil ? errSecSuccess : errSecItemNotFound
        }
    }
}

private final class ZamaMockURLProtocol: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let handler = Self.handler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (resp, data) = try handler(request)
            client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}
#endif
