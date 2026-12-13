@testable import CloakChat
import CloakControl
@testable import CloakSupervisor
import CryptoKit
import Foundation
import os
import Security
import Testing

@Suite("Aztec Stage 1 macOS Adapter — Compile Locks, Posture, Vault Isolation, Broker IPC, DM-1 Sandbox & Pack Policy", .serialized)
struct AztecWalletTests {
    @Test("AztecNetwork compile-locks mainnet off and AztecBrokerURLPolicy blocks SSRF & non-sandbox HTTP")
    func networkCompileLocksAndURLPolicy() {
        #expect(!AztecNetwork.isMainnetEnabled)
        #expect(AztecNetwork.sandbox.allowsLoopbackHTTP)
        #expect(!AztecNetwork.testnet.allowsLoopbackHTTP)
        #expect(!AztecNetwork.mainnet.allowsLoopbackHTTP)

        #expect(AztecBrokerPolicy.validateURL("https://testnet-node.aztec.network/rpc", allowLoopbackHTTP: false) != nil)
        #expect(AztecBrokerPolicy.validateURL("http://127.0.0.1:8080", allowLoopbackHTTP: true) != nil)
        #expect(AztecBrokerPolicy.validateURL("http://127.0.0.1:8080", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("http://testnet-node.aztec.network/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://127.0.0.2/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0.0.0.0/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://169.254.169.254/latest/meta-data", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://10.0.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://172.16.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://172.31.255.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://192.168.1.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[fc00::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[fe80::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://user:pass@testnet-node.aztec.network/rpc", allowLoopbackHTTP: false) == nil)
    }

    @Test("AztecBrokerPolicy fails closed on LocalOnly & offlineSessionEnforced and enforces Tor-only in Stage 1")
    func posturePolicyFailClosedAndTorOnly() {
        #expect(AztecBrokerPolicy.decide(profile: .localOnly, offlineSessionEnforced: false) == .offline)
        #expect(AztecBrokerPolicy.decide(profile: .anonCloud, offlineSessionEnforced: false) == .torRequired)
        #expect(AztecBrokerPolicy.decide(profile: .privateCloud, offlineSessionEnforced: false) == .torRequired)
        #expect(AztecBrokerPolicy.decide(profile: .anonCloud, offlineSessionEnforced: true) == .offline)
        #expect(AztecBrokerPolicy.decide(profile: .privateCloud, offlineSessionEnforced: true) == .offline)

        #expect(AztecBrokerPolicy.allowsBrokerURL("https://testnet-node.aztec.network/rpc", network: .testnet, decision: .offline) == nil)
        #expect(AztecBrokerPolicy.allowsBrokerURL("http://127.0.0.1:8080", network: .sandbox, decision: .offline) == nil)
        #expect(AztecBrokerPolicy.allowsBrokerURL("https://testnet-node.aztec.network/rpc", network: .testnet, decision: .torRequired) != nil)
        #expect(AztecBrokerPolicy.allowsBrokerURL("http://127.0.0.1:8080", network: .sandbox, decision: .torRequired) != nil)
    }

    @Test("AztecWalletVault isolates Keychain namespace from EVM & Zcash and blocks Mainnet")
    func vaultNamespaceIsolationAndMainnetBlock() throws {
        let backing = InMemoryAztecKeychain()
        let vault = AztecWalletVault(supportDirectory: URL(filePath: "/tmp/cloak-aztec-test-profile"), backing: backing)
        let testSvc = vault.serviceName(for: .testnet)
        #expect(testSvc.contains("sh.regents.cloak.aztec-wallet.testnet"))
        #expect(!testSvc.contains("sh.regents.cloak.zcash-wallet"))
        #expect(!testSvc.contains("sh.regents.cloak.shielded-wallet"))

        #expect(throws: AztecWalletError.mainnetDisabled) {
            _ = try vault.ensureDBKeyHex(network: .mainnet)
        }
        #expect(try !vault.exists(network: .testnet))
        let k1 = try vault.ensureDBKeyHex(network: .testnet)
        #expect(k1.count == 64)
        #expect(try vault.exists(network: .testnet))
        #expect(try vault.ensureDBKeyHex(network: .testnet) == k1)
        try vault.delete(network: .testnet)
        #expect(try !vault.exists(network: .testnet))
    }

    @Test("AztecApprovalToken matches cloak-aztec-helper HMAC-SHA256 v1 format bit-for-bit")
    func approvalTokenMatchesHelperSpec() {
        let key = Data(repeating: 0x42, count: 32)
        let token = AztecApprovalToken.compute(
            hmacKey: key,
            reviewId: "rev_test_1",
            proposalDigest: "deadbeef",
            expiresAt: 1_800_000_000
        )
        let expectedMsg = Data("cloak-aztec-approval-v1:rev_test_1|deadbeef|1800000000".utf8)
        let expectedMac = HMAC<SHA256>.authenticationCode(for: expectedMsg, using: SymmetricKey(data: key))
            .map { String(format: "%02x", $0) }
            .joined()
        #expect(token == "v1:1800000000:\(expectedMac)")
    }

    @Test("AztecTransport builds strict zero-network DM-1 seatbelt policy and verifies SHA-256 binary pin")
    func seatbeltPolicyAndPinVerification() throws {
        let tmpDir = FileManager.default.temporaryDirectory.appending(path: "cloak-aztec-sb-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let policy = try AztecTransport.sandboxPolicy(dataDirectory: tmpDir)
        #expect(policy.contains("(deny network*)"))
        #expect(!policy.contains("network-outbound"))
        #expect(policy.contains("(deny file-write*)"))
        #expect(policy.contains("(allow file-write* (literal \"/dev/null\"))"))

        let binURL = tmpDir.appending(path: "cloak-aztec-helper")
        let payload = Data("aztec-helper-binary-fixture".utf8)
        try payload.write(to: binURL)
        let goodPin = SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
        try SandboxedZcashTransport.verifyBinaryPin(at: binURL, expectedSHA256: goodPin)
        #expect(throws: ZcashWalletError.self) {
            try SandboxedZcashTransport.verifyBinaryPin(at: binURL, expectedSHA256: String(repeating: "0", count: 64))
        }
    }

    @Test("AztecWalletEngine handles interactive broker_http SHA-256 replies, stdin approvalKeyHex, authorization check, and beforeProving")
    func engineMockBrokerAndBeforeProving() async throws {
        let provingUnloaded = OSAllocatedUnfairLock(initialState: false)
        let brokerSawSync = OSAllocatedUnfairLock(initialState: false)
        let capturedApprovalHex = OSAllocatedUnfairLock<String?>(initialState: nil)

        let transport = AztecTransport(sendRequest: { line, broker in
            let reqObj = (try? JSONSerialization.jsonObject(with: line) as? [String: Any]) ?? [:]
            let op = reqObj["op"] as? String ?? ""
            let opId = reqObj["opId"] as? String ?? ""
            let params = reqObj["params"] as? [String: Any] ?? [:]
            #expect(reqObj["schemaVersion"] as? Int == 1)
            #expect(reqObj["network"] as? String == "testnet")

            switch op {
            case "CreateAccount":
                capturedApprovalHex.withLock { $0 = params["approvalKeyHex"] as? String }
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": [
                        "walletId": "azw_test",
                        "network": "testnet",
                        "accountAddress": "0x" + String(repeating: "a", count: 64),
                        "status": "ready",
                        "sessionGeneration": 2,
                    ],
                ])
            case "SyncState":
                let brokerReq = AztecBrokerRequest(
                    type: "broker_http",
                    id: 7,
                    role: "aztec_sync",
                    opId: opId,
                    method: "POST",
                    url: "https://testnet-node.aztec.network",
                    headers: ["content-type": "application/json"],
                    bodyBase64: Data("{}".utf8).base64EncodedString()
                )
                let reply = await broker(brokerReq)
                #expect(reply.ok?.status == 200)
                #expect(reply.ok?.sha256Hex.count == 64)
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": ["ok": true],
                ])
            case "AuthorizePayment":
                let tok = params["approvalToken"] as? String ?? ""
                #expect(tok.hasPrefix("v1:"))
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": ["reviewId": "rev-1", "authorized": true],
                ])
            case "SignAndPersist":
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": ["reviewId": "rev-1", "txHash": "0x" + String(repeating: "b", count: 64), "durablyPersisted": true],
                ])
            case "Submit":
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": ["submitted": [], "outcomeUnknown": ["0x" + String(repeating: "b", count: 64)]],
                ])
            default:
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": ["ok": true],
                ])
            }
        })

        let engine = try AztecWalletEngine(
            transport: transport,
            network: .testnet,
            broker: { req in
                brokerSawSync.withLock { $0 = (req.role == "aztec_sync") }
                return .success(id: req.id, status: 200, body: Data("{\"result\":123}".utf8))
            },
            beforeProving: {
                provingUnloaded.withLock { $0 = true }
            }
        )

        let created = try await engine.openOrCreate(create: true, dbPath: "/tmp/custody.sqlite", dbKeyHex: String(repeating: "1", count: 64))
        #expect(created.walletId == "azw_test")
        #expect(capturedApprovalHex.withLock { $0 } == (await engine.approvalKeyHex))
        #expect((await engine.approvalKeyHex).count == 64)

        struct SyncParams: Encodable { let nodeRpcUrl: String }
        let _: AztecAck = try await engine.call(.SyncState, params: SyncParams(nodeRpcUrl: "https://testnet-node.aztec.network"))
        #expect(brokerSawSync.withLock { $0 })
        #expect(!provingUnloaded.withLock { $0 })

        let signed = try await engine.authorizeAndSign(reviewId: "rev-1", proposalDigest: "abcd1234")
        #expect(signed.durablyPersisted)
        #expect(provingUnloaded.withLock { $0 })

        struct SubmitParams: Encodable { let txHash, nodeRpcUrl: String }
        let submitted: AztecSubmitResult = try await engine.call(.Submit, params: SubmitParams(txHash: signed.txHash, nodeRpcUrl: "https://testnet-node.aztec.network"))
        #expect(submitted.outcomeUnknown == [signed.txHash])
    }

    @Test("RuntimePackManager enforces offline refusal for anon_funds_aztec")
    @MainActor
    func runtimePackManagerRefusesOfflineAztecDownload() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "aztec-pack-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root.appending(path: "bundle"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: root.appending(path: "support"), withIntermediateDirectories: true)
        let pin = Manifest.Pin(part: .aztecHelper, path: "anon_funds_aztec/cloak-aztec-helper", sha256: String(repeating: "a", count: 64))
        let pack = Manifest.RuntimePack(
            id: .aztec,
            title: "Aztec Private Runtime",
            summary: "Sandboxed Aztec helper",
            archiveURL: URL(string: "https://example.invalid/aztec.tar.gz")!,
            archiveSize: 1024,
            archiveSHA256: String(repeating: "b", count: 64),
            parts: [.aztecHelper]
        )
        let manifest = Manifest(
            release: "0.10.9",
            build: "test",
            cloakMemory: 12 << 30,
            model: "qwen35-9b",
            answerModels: [Manifest.Model(name: "qwen35-9b", label: "Qwen", engine: .llama, memory: 8 << 30, files: [])],
            pins: [pin],
            runtimePacks: [pack]
        )
        let layout = Layout(bundle: root.appending(path: "bundle"), support: root.appending(path: "support"))
        let offlineMgr = RuntimePackManager(manifest: manifest, layout: layout, fundsTransportProvider: { _ in .offline })
        do {
            try await offlineMgr.ensureInstalled(.aztec)
            Issue.record("Expected offline refusal for anon_funds_aztec")
        } catch {
            #expect(error.reason == .partMissing)
        }
        #expect(Manifest.RuntimePackID.aztec.isDirectoryPack)
        #expect(Manifest.RuntimePackID.aztec.isFundsPack)
    }
}

private final class InMemoryAztecKeychain: ZcashKeychainBacking, @unchecked Sendable {
    private let lock = OSAllocatedUnfairLock<[String: Data]>(initialState: [:])
    private func key(_ s: String, _ a: String) -> String { "\(s)::\(a)" }
    func read(service: String, account: String) -> (status: OSStatus, data: Data?) {
        lock.withLock { $0[key(service, account)].map { (errSecSuccess, $0) } ?? (errSecItemNotFound, nil) }
    }
    func exists(service: String, account: String) -> (status: OSStatus, present: Bool) {
        lock.withLock { $0[key(service, account)] != nil ? (errSecSuccess, true) : (errSecSuccess, false) }
    }
    func addUnique(service: String, account: String, label: String, data: Data) -> OSStatus {
        lock.withLock { map in
            let k = key(service, account)
            if map[k] != nil { return errSecDuplicateItem }
            map[k] = data
            return errSecSuccess
        }
    }
    func delete(service: String, account: String) -> OSStatus {
        lock.withLock { $0.removeValue(forKey: key(service, account)) != nil ? errSecSuccess : errSecItemNotFound }
    }
}
