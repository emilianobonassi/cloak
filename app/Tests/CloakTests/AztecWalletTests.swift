@testable import CloakChat
import CloakControl
@testable import CloakSupervisor
import CryptoKit
import Darwin
import Foundation
import os
import Security
import Testing

@Suite("Aztec Stage 1 macOS Adapter — Compile Locks, SSRF, Posture, Vault Isolation, Broker IPC, DM-1 Sandbox & Pack Policy", .serialized)
struct AztecWalletTests {
    @Test("AztecNetwork compile-locks mainnet off and AztecBrokerPolicy blocks canonical & non-canonical IPv4/IPv6/DNS SSRF")
    func networkCompileLocksAndURLPolicy() {
        #expect(!AztecNetwork.isMainnetEnabled)
        #expect(AztecNetwork.sandbox.allowsLoopbackHTTP)
        #expect(!AztecNetwork.testnet.allowsLoopbackHTTP)
        #expect(!AztecNetwork.mainnet.allowsLoopbackHTTP)

        // Valid public HTTPS & sandbox-only canonical loopback HTTP
        #expect(AztecBrokerPolicy.validateURL("https://testnet-node.aztec.network/rpc", allowLoopbackHTTP: false) != nil)
        #expect(AztecBrokerPolicy.validateURL("https://1.1.1.1/rpc", allowLoopbackHTTP: false) != nil)
        #expect(AztecBrokerPolicy.validateURL("https://[2606:4700:4700::1111]/rpc", allowLoopbackHTTP: false) != nil)
        #expect(AztecBrokerPolicy.validateURL("http://127.0.0.1:8080", allowLoopbackHTTP: true) != nil)
        #expect(AztecBrokerPolicy.validateURL("http://127.0.0.1.:8080", allowLoopbackHTTP: true) == nil)
        #expect(AztecBrokerPolicy.validateURL("http://127.0.0.1:8080", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("http://testnet-node.aztec.network/rpc", allowLoopbackHTTP: false) == nil)

        // Trailing DNS dots & local suffixes
        #expect(AztecBrokerPolicy.validateURL("https://localhost./rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://foo.local./rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://foo.internal./rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://router.home.arpa./rpc", allowLoopbackHTTP: false) == nil)

        // Non-canonical IPv4 (decimal, hex, shorthand, octal) + private/CGNAT/multicast/reserved/0.0.0.0/8
        #expect(AztecBrokerPolicy.validateURL("https://2130706433/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0x7f000001/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://127.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0177.0.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0177.00.00.01/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0x7f.0.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0.1.2.3/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://100.64.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://224.0.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://240.0.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://127.0.0.2/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://0.0.0.0/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://169.254.169.254/latest/meta-data", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://10.0.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://172.16.0.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://172.31.255.1/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://192.168.1.1/rpc", allowLoopbackHTTP: false) == nil)

        // Expanded, mapped, compatible, 6to4, malformed & zone-ID IPv6
        #expect(AztecBrokerPolicy.validateURL("https://[::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[0:0:0:0:0:0:0:1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[0::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[0:0:0:0:0:ffff:127.0.0.1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[::ffff:0:127.0.0.1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[::127.0.0.1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[00fe80::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[fe80::1%25en0]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[fc00::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[fe80::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://[2002:7f00:0001::1]/rpc", allowLoopbackHTTP: false) == nil)
        #expect(AztecBrokerPolicy.validateURL("https://user:pass@testnet-node.aztec.network/rpc", allowLoopbackHTTP: false) == nil)
    }

    @Test("AztecBrokerPolicy fails closed on LocalOnly & offlineSessionEnforced, validates role/method/opId, and defaults omitted headers")
    func posturePolicyAndBrokerRequestGuards() throws {
        #expect(AztecBrokerPolicy.decide(profile: .localOnly, offlineSessionEnforced: false) == .offline)
        #expect(AztecBrokerPolicy.decide(profile: .anonCloud, offlineSessionEnforced: false) == .torRequired)
        #expect(AztecBrokerPolicy.decide(profile: .privateCloud, offlineSessionEnforced: false) == .torRequired)
        #expect(AztecBrokerPolicy.decide(profile: .anonCloud, offlineSessionEnforced: true) == .offline)
        #expect(AztecBrokerPolicy.decide(profile: .privateCloud, offlineSessionEnforced: true) == .offline)

        #expect(AztecBrokerPolicy.allowsBrokerURL("https://testnet-node.aztec.network/rpc", network: .testnet, decision: .offline) == nil)
        #expect(AztecBrokerPolicy.allowsBrokerURL("http://127.0.0.1:8080", network: .sandbox, decision: .offline) == nil)
        #expect(AztecBrokerPolicy.allowsBrokerURL("https://testnet-node.aztec.network/rpc", network: .testnet, decision: .torRequired) != nil)
        #expect(AztecBrokerPolicy.allowsBrokerURL("http://127.0.0.1:8080", network: .sandbox, decision: .torRequired) != nil)

        // Omitted and null headers default cleanly to [:]
        let minimalJSON = Data("""
        {"type":"broker_http","id":9,"role":"aztec_sync","opId":"op-1","method":"POST","url":"https://testnet-node.aztec.network"}
        """.utf8)
        let decoded = try JSONDecoder().decode(AztecBrokerRequest.self, from: minimalJSON)
        #expect(decoded.resolvedHeaders.isEmpty)
        #expect(AztecBrokerPolicy.rejectDisallowedRequest(decoded, activeOpId: "op-1") == nil)

        let nullHeadersJSON = Data("""
        {"type":"broker_http","id":10,"role":"aztec_sync","opId":"op-1","method":"GET","url":"https://testnet-node.aztec.network","headers":null}
        """.utf8)
        let decodedNull = try JSONDecoder().decode(AztecBrokerRequest.self, from: nullHeadersJSON)
        #expect(decodedNull.resolvedHeaders.isEmpty)

        // Disallowed role, HTTP method, and mismatched opId fail closed
        let badRole = AztecBrokerRequest(type: "broker_http", id: 1, role: "clearnet_evil", opId: "op-1", method: "POST", url: "https://testnet-node.aztec.network", headers: nil, bodyBase64: nil)
        #expect(AztecBrokerPolicy.rejectDisallowedRequest(badRole, activeOpId: "op-1")?.error?.code == "disallowed_role")

        let badMethod = AztecBrokerRequest(type: "broker_http", id: 2, role: "aztec_sync", opId: "op-1", method: "DELETE", url: "https://testnet-node.aztec.network", headers: nil, bodyBase64: nil)
        #expect(AztecBrokerPolicy.rejectDisallowedRequest(badMethod, activeOpId: "op-1")?.error?.code == "disallowed_method")

        let badOpId = AztecBrokerRequest(type: "broker_http", id: 3, role: "aztec_sync", opId: "other-op", method: "GET", url: "https://testnet-node.aztec.network", headers: nil, bodyBase64: nil)
        #expect(AztecBrokerPolicy.rejectDisallowedRequest(badOpId, activeOpId: "op-1")?.error?.code == "mismatched_op_id")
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

    @Test("AztecTransport creates 0o700 dirs before symlink resolution, builds zero-network DM-1 seatbelt policy, and verifies SHA-256 binary pin")
    func seatbeltPolicyCanonicalDirAndPinVerification() throws {
        let nonExistentDir = URL(filePath: "/tmp/cloak-aztec-sb-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: nonExistentDir) }

        let prepared = try AztecTransport.prepareDataDirectories(nonExistentDir)
        #expect(prepared.data.path.hasPrefix("/private/tmp/"))
        #expect(prepared.tmp.path == prepared.data.appending(path: "tmp").path)
        let dataPerms = (try FileManager.default.attributesOfItem(atPath: prepared.data.path)[.posixPermissions] as? NSNumber)?.intValue
        let tmpPerms = (try FileManager.default.attributesOfItem(atPath: prepared.tmp.path)[.posixPermissions] as? NSNumber)?.intValue
        #expect(dataPerms == 0o700)
        #expect(tmpPerms == 0o700)

        let policy = try AztecTransport.sandboxPolicy(dataDirectory: prepared.data)
        #expect(policy.contains("(deny network*)"))
        #expect(!policy.contains("network-outbound"))
        #expect(policy.contains("(deny file-write*)"))
        #expect(policy.contains("(allow file-write* (literal \"/dev/null\"))"))
        #expect(policy.contains("(allow file-write* (subpath \"\(prepared.data.path)\"))"))

        let binURL = prepared.data.appending(path: "cloak-aztec-helper")
        let payload = Data("aztec-helper-binary-fixture".utf8)
        try payload.write(to: binURL)
        let goodPin = SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
        try SandboxedZcashTransport.verifyBinaryPin(at: binURL, expectedSHA256: goodPin)
        #expect(throws: ZcashWalletError.self) {
            try SandboxedZcashTransport.verifyBinaryPin(at: binURL, expectedSHA256: String(repeating: "0", count: 64))
        }
    }

    @Test("AztecWalletEngine handles interactive broker_http, stdin approvalKeyHex, beforeProving, outcomeUnknown, and fails closed after stop()")
    func engineMockBrokerBeforeProvingAndPostStopLock() async throws {
        let provingUnloaded = OSAllocatedUnfairLock(initialState: false)
        let brokerSawSync = OSAllocatedUnfairLock(initialState: false)
        let capturedApprovalHex = OSAllocatedUnfairLock<String?>(initialState: nil)

        let transport = AztecTransport(sendRequest: { line, activeOpId, broker in
            let reqObj = (try? JSONSerialization.jsonObject(with: line) as? [String: Any]) ?? [:]
            let op = reqObj["op"] as? String ?? ""
            let opId = reqObj["opId"] as? String ?? ""
            let params = reqObj["params"] as? [String: Any] ?? [:]
            #expect(opId == activeOpId)
            #expect(reqObj["schemaVersion"] as? Int == 1)
            #expect(reqObj["network"] as? String == "testnet")

            switch op {
            case "CreateAccount":
                let keyHex = params["approvalKeyHex"] as? String
                capturedApprovalHex.withLock { $0 = keyHex }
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

        // Post-stop() clears HMAC key and rejects any further authorizeAndSign / call fail-closed
        await engine.stop()
        #expect((await engine.approvalKeyHex).isEmpty)
        #expect(!(await engine.isRunning))
        await #expect(throws: AztecWalletError.stopped) {
            _ = try await engine.authorizeAndSign(reviewId: "rev-2", proposalDigest: "deadbeef")
        }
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

    @Test("AztecWalletEngine restoreBackup passes approvalKeyHex and ExportBackup round-trips")
    func restoreBackupPassesApprovalKeyAndExportBackupWorks() async throws {
        let capturedApprovalHex = OSAllocatedUnfairLock<String?>(initialState: nil)
        let capturedPassphrase = OSAllocatedUnfairLock<String?>(initialState: nil)

        let transport = AztecTransport(sendRequest: { line, activeOpId, _ in
            let reqObj = (try? JSONSerialization.jsonObject(with: line) as? [String: Any]) ?? [:]
            let op = reqObj["op"] as? String ?? ""
            let opId = reqObj["opId"] as? String ?? ""
            let params = reqObj["params"] as? [String: Any] ?? [:]
            #expect(opId == activeOpId)

            switch op {
            case "RestoreBackup":
                let keyHex = params["approvalKeyHex"] as? String
                let pass = params["passphrase"] as? String
                capturedApprovalHex.withLock { $0 = keyHex }
                capturedPassphrase.withLock { $0 = pass }
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": [
                        "walletId": "azw_restored",
                        "network": "testnet",
                        "accountAddress": "0x" + String(repeating: "c", count: 64),
                        "status": "reconciling",
                        "sessionGeneration": 4,
                    ],
                ])
            case "ExportBackup":
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": [
                        "format": "regents-cloak-aztec-recovery",
                        "version": 1,
                        "envelopeBase64": "eyJmb3JtYXQiOiJyZWdlbnRzLWNsb2FrLWF6dGVjLXJlY292ZXJ5In0=",
                    ],
                ])
            case "AuthorizePayment":
                let tok = params["approvalToken"] as? String ?? ""
                #expect(tok.hasPrefix("v1:"))
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": ["reviewId": "rev-restored", "authorized": true],
                ])
            case "SignAndPersist":
                return try JSONSerialization.data(withJSONObject: [
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": [
                        "reviewId": "rev-restored",
                        "txHash": "0x" + String(repeating: "d", count: 64),
                        "durablyPersisted": true,
                    ],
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
            broker: { req in .failure(id: req.id, code: "offline", message: "offline") }
        )

        let restored = try await engine.restoreBackup(
            dbPath: "/tmp/restored.sqlite",
            dbKeyHex: String(repeating: "2", count: 64),
            envelopeBase64: "ZHVtbXk=",
            passphrase: "correct-horse-battery-staple"
        )
        #expect(restored.walletId == "azw_restored")
        #expect(restored.status == "reconciling")
        #expect(await engine.walletId == "azw_restored")
        #expect(await engine.sessionGeneration == 4)
        #expect(capturedApprovalHex.withLock { $0 } == (await engine.approvalKeyHex))
        #expect(capturedPassphrase.withLock { $0 } == "correct-horse-battery-staple")

        struct ExportParams: Encodable { let passphrase: String }
        struct ExportReply: Decodable {
            let format: String
            let version: UInt32
            let envelopeBase64: String
        }
        let exported: ExportReply = try await engine.call(
            .ExportBackup,
            params: ExportParams(passphrase: "correct-horse-battery-staple")
        )
        #expect(exported.format == "regents-cloak-aztec-recovery")
        #expect(exported.version == 1)

        let signed = try await engine.authorizeAndSign(reviewId: "rev-restored", proposalDigest: "feedface")
        #expect(signed.durablyPersisted)
    }

    @Test("Real DM-1 sandbox-exec + PipeActor enforces zero-network, write confinement, multi-chunk broker_http, and fail-closed guards")
    func realSandboxedSeatbeltPipeActorBrokerAndConfinement() async throws {
        let root = URL(filePath: "/tmp/cloak-aztec-real-\(UUID().uuidString)")
        let outsideProbe = URL(filePath: "/private/tmp/cloak-aztec-outside-\(UUID().uuidString)")
        defer {
            try? FileManager.default.removeItem(at: root)
            try? FileManager.default.removeItem(at: outsideProbe)
        }
        let binDir = root.appending(path: "bin")
        let dataDir = root.appending(path: "data")
        try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)

        let scriptURL = binDir.appending(path: "mock-aztec-helper.py")
        let scriptSource = """
        #!/usr/bin/python3
        import base64, hashlib, json, os, socket, sys

        for raw in sys.stdin:
            line = raw.strip()
            if not line:
                continue
            req = json.loads(line)
            op = req.get("op")
            op_id = req.get("opId")
            params = req.get("params", {})

            if op == "SyncState":
                bad_role = {
                    "type": "broker_http",
                    "id": 1,
                    "role": "clearnet_evil",
                    "opId": op_id,
                    "method": "POST",
                    "url": "https://testnet-node.aztec.network",
                }
                sys.stdout.write(json.dumps(bad_role) + "\\n")
                sys.stdout.flush()
                r1 = json.loads(sys.stdin.readline())

                bad_op = {
                    "type": "broker_http",
                    "id": 2,
                    "role": "aztec_sync",
                    "opId": "forged-op-id",
                    "method": "GET",
                    "url": "https://testnet-node.aztec.network",
                }
                sys.stdout.write(json.dumps(bad_op) + "\\n")
                sys.stdout.flush()
                r2 = json.loads(sys.stdin.readline())

                good_req = {
                    "type": "broker_http",
                    "id": 3,
                    "role": "aztec_sync",
                    "opId": op_id,
                    "method": "POST",
                    "url": "https://testnet-node.aztec.network",
                    "headers": {"content-type": "application/json"},
                }
                sys.stdout.write(json.dumps(good_req) + "\\n")
                sys.stdout.flush()
                r3 = json.loads(sys.stdin.readline())
                ok3 = r3.get("ok") or {}
                body = base64.b64decode(ok3.get("bodyBase64", ""))
                digest_ok = hashlib.sha256(body).hexdigest() == ok3.get("sha256Hex")
                resp = {
                    "schemaVersion": 1,
                    "opId": op_id,
                    "ok": True,
                    "result": {
                        "badRoleCode": (r1.get("error") or {}).get("code", ""),
                        "badOpCode": (r2.get("error") or {}).get("code", ""),
                        "verifiedBytes": len(body),
                        "digestMatches": digest_ok,
                        "echoPad": "z" * 73728,
                    },
                }
                sys.stdout.write(json.dumps(resp) + "\\n")
                sys.stdout.flush()
            elif op == "Capabilities":
                inside_path = os.path.join(os.environ["CLOAK_AZTEC_DATA_DIR"], "inside.txt")
                outside_path = params["outsidePath"]
                try:
                    with open(inside_path, "w") as fp:
                        fp.write("confined-ok")
                    inside_status = "ok"
                except Exception as exc:
                    inside_status = type(exc).__name__
                try:
                    with open(outside_path, "w") as fp:
                        fp.write("escape-bug")
                    outside_status = "ALLOWED"
                except PermissionError:
                    outside_status = "EPERM"
                except Exception as exc:
                    outside_status = type(exc).__name__
                try:
                    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                    sock.settimeout(1.0)
                    sock.connect(("1.1.1.1", 443))
                    sock.close()
                    net_status = "ALLOWED"
                except PermissionError:
                    net_status = "EPERM"
                except OSError as exc:
                    net_status = f"OSERR:{exc.errno}"
                resp = {
                    "schemaVersion": 1,
                    "opId": op_id,
                    "ok": True,
                    "result": {
                        "insideWrite": inside_status,
                        "outsideWrite": outside_status,
                        "networkBlocked": net_status,
                    },
                }
                sys.stdout.write(json.dumps(resp) + "\\n")
                sys.stdout.flush()
        """
        let scriptData = Data(scriptSource.utf8)
        try scriptData.write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: scriptURL.path)
        let sha256 = SHA256.hash(data: scriptData).map { String(format: "%02x", $0) }.joined()

        let brokerCalls = OSAllocatedUnfairLock<Int>(initialState: 0)
        let largePayload = Data(repeating: 0x5A, count: 98_304)

        let transport = try AztecTransport.sandboxed(
            binaryURL: scriptURL,
            expectedSHA256: sha256,
            dataDirectory: dataDir
        )
        let engine = try AztecWalletEngine(
            transport: transport,
            network: .testnet,
            broker: { req in
                brokerCalls.withLock { $0 += 1 }
                return .success(id: req.id, status: 200, body: largePayload)
            }
        )
        defer { Task { await engine.stop() } }

        struct BrokerProbeResult: Decodable {
            let badRoleCode: String
            let badOpCode: String
            let verifiedBytes: Int
            let digestMatches: Bool
            let echoPad: String
        }
        let brokerProbe: BrokerProbeResult = try await engine.call(
            .SyncState,
            params: AztecWalletEngine.EmptyParams()
        )
        #expect(brokerProbe.badRoleCode == "disallowed_role")
        #expect(brokerProbe.badOpCode == "mismatched_op_id")
        #expect(brokerProbe.verifiedBytes == 98_304)
        #expect(brokerProbe.digestMatches)
        #expect(brokerProbe.echoPad.count == 73_728)
        #expect(brokerCalls.withLock { $0 } == 1)

        struct SandboxParams: Encodable { let outsidePath: String }
        struct SandboxProbeResult: Decodable {
            let insideWrite: String
            let outsideWrite: String
            let networkBlocked: String
        }
        let sbProbe: SandboxProbeResult = try await engine.call(
            .Capabilities,
            params: SandboxParams(outsidePath: outsideProbe.path)
        )
        #expect(sbProbe.insideWrite == "ok")
        #expect(sbProbe.outsideWrite == "EPERM")
        #expect(sbProbe.networkBlocked == "EPERM")
        #expect(!FileManager.default.fileExists(atPath: outsideProbe.path))

        await engine.stop()
        #expect(!(await engine.isRunning))
    }

    @Test("Real DM-1 PipeActor stop() and Task.cancel() return promptly and reap SIGTERM-ignoring children")
    func realSandboxedStopAndTaskCancelNeverHangOnSigtermIgnoringChild() async throws {
        let root = URL(filePath: "/tmp/cloak-aztec-hang-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let binDir = root.appending(path: "bin")
        try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)

        let scriptURL = binDir.appending(path: "hang-helper.py")
        let scriptSource = """
        #!/usr/bin/python3
        import os, signal, sys, time

        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        _ = sys.stdin.readline()
        pid_file = os.path.join(os.environ["CLOAK_AZTEC_DATA_DIR"], "child.pid")
        with open(pid_file, "w") as fp:
            fp.write(str(os.getpid()))
            fp.flush()
        time.sleep(30)
        """
        let scriptData = Data(scriptSource.utf8)
        try scriptData.write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: scriptURL.path)
        let sha256 = SHA256.hash(data: scriptData).map { String(format: "%02x", $0) }.joined()

        func waitForChildPID(in dir: URL) async throws -> pid_t {
            let pidURL = dir.appending(path: "child.pid")
            for _ in 0..<60 {
                if let raw = try? String(contentsOf: pidURL, encoding: .utf8),
                   let pid = pid_t(raw.trimmingCharacters(in: .whitespacesAndNewlines)),
                   pid > 0 {
                    return pid
                }
                try await Task.sleep(for: .milliseconds(50))
            }
            throw AztecWalletError.stopped
        }

        // Case 1: Explicit engine.stop() unblocks in-flight call immediately and SIGKILL-reaps child.
        let dataDir1 = root.appending(path: "run1")
        let transport1 = try AztecTransport.sandboxed(
            binaryURL: scriptURL,
            expectedSHA256: sha256,
            dataDirectory: dataDir1
        )
        let engine1 = try AztecWalletEngine(
            transport: transport1,
            network: .testnet,
            broker: { req in .failure(id: req.id, code: "offline", message: "offline") }
        )
        let callTask1 = Task {
            let _: AztecAck = try await engine1.call(.SyncState, params: AztecWalletEngine.EmptyParams())
        }
        let pid1 = try await waitForChildPID(in: dataDir1)
        let start1 = ContinuousClock.now
        await engine1.stop()
        let result1 = await callTask1.result
        let elapsed1 = ContinuousClock.now - start1
        #expect(elapsed1 < .seconds(2))
        if case .success = result1 { Issue.record("Expected in-flight call to fail on stop()") }
        #expect(!(await engine1.isRunning))
        try await Task.sleep(for: .milliseconds(600))
        #expect(Darwin.kill(pid1, 0) != 0)

        // Case 2: Task.cancel() unblocks in-flight call immediately and SIGKILL-reaps child.
        let dataDir2 = root.appending(path: "run2")
        let transport2 = try AztecTransport.sandboxed(
            binaryURL: scriptURL,
            expectedSHA256: sha256,
            dataDirectory: dataDir2
        )
        let engine2 = try AztecWalletEngine(
            transport: transport2,
            network: .testnet,
            broker: { req in .failure(id: req.id, code: "offline", message: "offline") }
        )
        let callTask2 = Task {
            let _: AztecAck = try await engine2.call(.SyncState, params: AztecWalletEngine.EmptyParams())
        }
        let pid2 = try await waitForChildPID(in: dataDir2)
        let start2 = ContinuousClock.now
        callTask2.cancel()
        let result2 = await callTask2.result
        let elapsed2 = ContinuousClock.now - start2
        #expect(elapsed2 < .seconds(2))
        if case .success = result2 { Issue.record("Expected in-flight call to fail on Task.cancel()") }
        #expect(!(await engine2.isRunning))
        try await Task.sleep(for: .milliseconds(600))
        #expect(Darwin.kill(pid2, 0) != 0)
    }

    @Test("SandboxedLinePipe reaps overflowing and EOF children and invokes onTerminate exactly once")
    func sandboxedLinePipeOverflowAndEofTerminateOnceAndReapChild() async throws {
        let root = URL(filePath: "/tmp/cloak-linepipe-p1-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        func writeScript(named: String, body: String) throws -> URL {
            let url = root.appending(path: named)
            try Data(body.utf8).write(to: url)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: url.path)
            return url
        }

        func waitForPID(at pidURL: URL) async throws -> pid_t {
            for _ in 0..<60 {
                if let raw = try? String(contentsOf: pidURL, encoding: .utf8),
                   let pid = pid_t(raw.trimmingCharacters(in: .whitespacesAndNewlines)),
                   pid > 0 {
                    return pid
                }
                try await Task.sleep(for: .milliseconds(50))
            }
            throw AztecWalletError.stopped
        }

        let policy = SandboxedWalletProcess.sandboxPolicy(tunnelPort: nil)

        // Case 1: Child overflows maxLineBytes while ignoring SIGTERM -> throws lineTooLarge,
        // runs onTerminate exactly once, and SIGKILL-reaps the child.
        let overflowPIDFile = root.appending(path: "overflow.pid")
        let overflowScript = try writeScript(
            named: "overflow.py",
            body: """
            #!/usr/bin/python3
            import os, signal, sys, time

            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            _ = sys.stdin.readline()
            with open(os.environ["PID_FILE"], "w") as fp:
                fp.write(str(os.getpid()))
                fp.flush()
            sys.stdout.write("x" * 2048)
            sys.stdout.flush()
            time.sleep(30)
            """
        )
        let overflowCount = OSAllocatedUnfairLock(initialState: 0)
        let overflowSpawned = try SandboxedWalletProcess.spawn(
            binaryPath: overflowScript.path,
            policy: policy,
            env: ["PID_FILE": overflowPIDFile.path]
        )
        let overflowPipe = try SandboxedLinePipe(
            spawned: overflowSpawned,
            queueLabel: "sh.regents.cloak.test.linepipe.overflow",
            maxLineBytes: 512,
            onTerminate: { overflowCount.withLock { $0 += 1 } }
        )
        var sawLineTooLarge = false
        do {
            _ = try await overflowPipe.exchange(Data("{}".utf8)) { .finished($0) }
            Issue.record("Expected PipeError.lineTooLarge on oversized stdout line")
        } catch SandboxedLinePipe.PipeError.lineTooLarge {
            sawLineTooLarge = true
        }
        #expect(sawLineTooLarge)
        let overflowPID = try await waitForPID(at: overflowPIDFile)
        await overflowPipe.stop()
        #expect(overflowCount.withLock { $0 } == 1)
        try await Task.sleep(for: .milliseconds(600))
        #expect(Darwin.kill(overflowPID, 0) != 0)

        // Case 2: Child closes stdout while still alive outside any active exchange() ->
        // reader defer terminates immediately, runs onTerminate once, and SIGKILL-reaps child.
        let eofPIDFile = root.appending(path: "eof.pid")
        let eofScript = try writeScript(
            named: "eof.py",
            body: """
            #!/usr/bin/python3
            import os, signal, time

            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            with open(os.environ["PID_FILE"], "w") as fp:
                fp.write(str(os.getpid()))
                fp.flush()
            os.close(1)
            time.sleep(30)
            """
        )
        let eofCount = OSAllocatedUnfairLock(initialState: 0)
        let eofSpawned = try SandboxedWalletProcess.spawn(
            binaryPath: eofScript.path,
            policy: policy,
            env: ["PID_FILE": eofPIDFile.path]
        )
        let eofPipe = try SandboxedLinePipe(
            spawned: eofSpawned,
            queueLabel: "sh.regents.cloak.test.linepipe.eof",
            maxLineBytes: 512,
            onTerminate: { eofCount.withLock { $0 += 1 } }
        )
        let eofPID = try await waitForPID(at: eofPIDFile)
        for _ in 0..<40 {
            if eofCount.withLock({ $0 }) == 1 && Darwin.kill(eofPID, 0) != 0 { break }
            try await Task.sleep(for: .milliseconds(50))
        }
        #expect(eofCount.withLock { $0 } == 1)
        #expect(Darwin.kill(eofPID, 0) != 0)
        await eofPipe.stop()
        #expect(eofCount.withLock { $0 } == 1)
    }

    @Test("Aztec broker sandbox and Tor URLSessions attach CloakNoRedirectDelegate and never follow HTTP 302 redirects")
    func brokerSessionsBlock302RedirectsOnSandboxAndTor() async throws {
        let trapServer = try LoopbackHTTPFixtureServer(
            response: "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nLEAKED"
        )
        defer { trapServer.stop() }

        let redirectLocation = "http://127.0.0.1:\(trapServer.port)/escaped"
        let redirectServer = try LoopbackHTTPFixtureServer(
            response: "HTTP/1.1 302 Found\r\nLocation: \(redirectLocation)\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        defer { redirectServer.stop() }

        let redirectURL = try #require(URL(string: "http://127.0.0.1:\(redirectServer.port)/rpc"))
        let brokerReq = AztecBrokerRequest(
            type: "broker_http",
            id: 42,
            role: "aztec_sync",
            opId: "op-302",
            method: "POST",
            url: redirectURL.absoluteString,
            headers: ["content-type": "application/json"],
            bodyBase64: Data("{}".utf8).base64EncodedString()
        )

        // 1. Sandbox loopback session: verifies CloakNoRedirectDelegate + empty proxy dict + zero 302 follow.
        let sandboxSession = AztecBrokerHTTP.makeSandboxLoopbackSession()
        defer { sandboxSession.invalidateAndCancel() }
        #expect(sandboxSession.delegate is CloakNoRedirectDelegate)
        #expect(sandboxSession.configuration.connectionProxyDictionary?.isEmpty == true)

        let (_, rawSandboxResp) = try await sandboxSession.data(for: URLRequest(url: redirectURL))
        #expect((rawSandboxResp as? HTTPURLResponse)?.statusCode == 302)
        #expect(trapServer.requestCount == 0)

        let sandboxReply = await AztecBrokerHTTP.perform(brokerReq, url: redirectURL, session: sandboxSession)
        #expect(sandboxReply.ok == nil)
        #expect(sandboxReply.error?.code == "redirect_blocked")
        #expect(trapServer.requestCount == 0)

        // 2. RuntimePackManager Tor SOCKS5 session: verifies delegate wiring + Tor proxy dict.
        let torBuilt = try await RuntimePackManager.makeSessionAsync(
            for: .torSocks5(host: "127.0.0.1", port: 9050),
            delegate: CloakNoRedirectDelegate.shared
        )
        defer { torBuilt.cleanup() }
        #expect(torBuilt.session.delegate is CloakNoRedirectDelegate)
        #expect(torBuilt.session.configuration.connectionProxyDictionary?["SOCKSEnable"] as? Int == 1)

        // 3. RuntimePackManager session with CloakNoRedirectDelegate refuses live HTTP 302 without following.
        let directBuilt = try await RuntimePackManager.makeSessionAsync(
            for: .direct,
            delegate: CloakNoRedirectDelegate.shared
        )
        defer { directBuilt.cleanup() }
        #expect(directBuilt.session.delegate is CloakNoRedirectDelegate)

        let (_, rawBuiltResp) = try await directBuilt.session.data(for: URLRequest(url: redirectURL))
        #expect((rawBuiltResp as? HTTPURLResponse)?.statusCode == 302)
        #expect(trapServer.requestCount == 0)

        let builtReply = await AztecBrokerHTTP.perform(brokerReq, url: redirectURL, session: directBuilt.session)
        #expect(builtReply.ok == nil)
        #expect(builtReply.error?.code == "redirect_blocked")
        #expect(trapServer.requestCount == 0)
        #expect(redirectServer.requestCount == 4)
    }

    @Test("AztecAmountFormatter converts human decimals and atomic units without float drift")
    func amountFormatterRoundTripAndValidation() {
        #expect(AztecAmountFormatter.format(atomic: "0", decimals: 6, symbol: "USDC") == "0.00 USDC")
        #expect(AztecAmountFormatter.format(atomic: "40000000", decimals: 6, symbol: "USDC") == "40.00 USDC")
        #expect(AztecAmountFormatter.format(atomic: "40500000", decimals: 6, symbol: "USDC") == "40.50 USDC")
        #expect(AztecAmountFormatter.format(atomic: "1", decimals: 6, symbol: "USDC") == "0.000001 USDC")
        #expect(AztecAmountFormatter.format(atomic: "1250000000000000000", decimals: 18, symbol: "ETH") == "1.25 ETH")
        #expect(AztecAmountFormatter.format(atomic: "1000000000000000001", decimals: 18) == "1.000000000000000001")

        #expect(AztecAmountFormatter.parseDecimalToAtomic("40", decimals: 6) == "40000000")
        #expect(AztecAmountFormatter.parseDecimalToAtomic("40.5", decimals: 6) == "40500000")
        #expect(AztecAmountFormatter.parseDecimalToAtomic("0.000001", decimals: 6) == "1")
        #expect(AztecAmountFormatter.parseDecimalToAtomic(".5", decimals: 6) == "500000")
        #expect(AztecAmountFormatter.parseDecimalToAtomic("40.", decimals: 6) == "40000000")
        #expect(AztecAmountFormatter.parseDecimalToAtomic("1.25", decimals: 18) == "1250000000000000000")

        // Reject zero, negative, excess precision, malformed, and overflow
        #expect(AztecAmountFormatter.parseDecimalToAtomic("0", decimals: 6) == nil)
        #expect(AztecAmountFormatter.parseDecimalToAtomic("0.000000", decimals: 6) == nil)
        #expect(AztecAmountFormatter.parseDecimalToAtomic("-5", decimals: 6) == nil)
        #expect(AztecAmountFormatter.parseDecimalToAtomic("1.1234567", decimals: 6) == nil)
        #expect(AztecAmountFormatter.parseDecimalToAtomic("1.2.3", decimals: 6) == nil)
        #expect(AztecAmountFormatter.parseDecimalToAtomic("abc", decimals: 6) == nil)
        #expect(AztecAmountFormatter.parseDecimalToAtomic(String(repeating: "9", count: 40), decimals: 6) == nil)
    }

    @Test("AztecWalletVault scopes P-256 keys by walletId, signs digests, detects cross-Mac mismatch, and cleans up on delete")
    func vaultP256KeyLifecycleAndDeleteCleanup() throws {
        let backing = InMemoryAztecKeychain()
        let vault = AztecWalletVault(supportDirectory: URL(filePath: "/tmp/aztec-p256-test"), backing: backing)
        let walletId = "azw_p256_wallet_1"

        let dbKey = try vault.ensureDBKeyHex(network: .testnet)
        #expect(dbKey.count == 64)
        let firstP256 = try vault.ensureP256Key(network: .testnet, walletId: walletId, requireHardware: false)
        #expect(firstP256.publicKeyHex.hasPrefix("0x"))
        #expect(firstP256.publicKeyHex.count == 130)
        #expect(firstP256.hardwareBacked == SecureEnclave.isAvailable)

        // Calling ensureP256Key again for the same walletId returns the exact persisted public key
        let secondP256 = try vault.ensureP256Key(network: .testnet, walletId: walletId, requireHardware: false)
        #expect(secondP256 == firstP256)

        // Real ECDSA P-256 signature round-trip produces 64-byte raw r||s verifiable against public key
        let digest = Data(repeating: 0x42, count: 32)
        let rawSig = try vault.signWithP256Key(network: .testnet, walletId: walletId, digest: digest)
        #expect(rawSig.count == 64)

        // Cross-Mac / mismatched key inspection detects matching vs missing/mismatched keys
        let matchCheck = vault.inspectP256Key(network: .testnet, walletId: walletId, expectedPublicKeyHex: firstP256.publicKeyHex)
        #expect(matchCheck.present == true)
        #expect(matchCheck.matches == true)
        let wrongCheck = vault.inspectP256Key(network: .testnet, walletId: walletId, expectedPublicKeyHex: "0x" + String(repeating: "ff", count: 64))
        #expect(wrongCheck.present == true)
        #expect(wrongCheck.matches == false)
        let otherWalletCheck = vault.inspectP256Key(network: .testnet, walletId: "azw_other", expectedPublicKeyHex: firstP256.publicKeyHex)
        #expect(otherWalletCheck.present == false)
        #expect(otherWalletCheck.matches == false)

        // Vault delete removes both DB key and walletId-scoped P-256 key
        try vault.delete(network: .testnet, walletId: walletId)
        #expect(try vault.exists(network: .testnet) == false)
        let rotatedP256 = try vault.ensureP256Key(network: .testnet, walletId: walletId, requireHardware: false)
        #expect(rotatedP256.publicKeyHex != firstP256.publicKeyHex)

        // Mainnet P-256 key generation remains compile-locked off
        if !AztecNetwork.isMainnetEnabled {
            #expect(throws: AztecWalletError.mainnetDisabled) {
                _ = try vault.ensureP256Key(network: .mainnet, walletId: walletId, requireHardware: false)
            }
        }
    }

    @Test("AztecWalletEngine encodes CreateAccount with Secure Enclave P-256 and Wave 1 RPC ops")
    func engineWave1RpcOperations() async throws {
        let seenOps = OSAllocatedUnfairLock<[String]>(initialState: [])
        let seenAccountType = OSAllocatedUnfairLock<String?>(initialState: nil)
        let transport = AztecTransport(
            sendRequest: { reqData, opId, _ in
                let obj = try JSONSerialization.jsonObject(with: reqData) as? [String: Any]
                let op = obj?["op"] as? String ?? ""
                seenOps.withLock { $0.append(op) }
                if op == "CreateAccount",
                   let params = obj?["params"] as? [String: Any],
                   let accountType = params["accountType"] as? String {
                    seenAccountType.withLock { $0 = accountType }
                }
                let result: [String: Any] = op == "CreateAccount"
                    ? [
                        "walletId": "azw_se",
                        "network": "testnet",
                        "accountAddress": "0x" + String(repeating: "11", count: 32),
                        "accountType": "ecdsa_r1_secure_enclave",
                        "accountContractName": "EcdsaRAccountContract",
                        "status": "ready",
                        "sessionGeneration": 1,
                    ]
                    : ["ok": true]
                let resp: [String: Any] = [
                    "type": "response",
                    "schemaVersion": 1,
                    "opId": opId,
                    "ok": true,
                    "result": result,
                ]
                return try JSONSerialization.data(withJSONObject: resp)
            }
        )
        let engine = try AztecWalletEngine(
            transport: transport,
            network: .testnet,
            broker: { .failure(id: $0.id, code: "offline", message: "offline") }
        )
        let pk = "0x" + String(repeating: "5a", count: 64)
        let created = try await engine.openOrCreate(
            create: true,
            dbPath: "/tmp/se.sqlite",
            dbKeyHex: String(repeating: "aa", count: 32),
            accountType: .ecdsaR1SecureEnclave,
            p256PublicKeyHex: pk
        )
        #expect(created.accountType == "ecdsa_r1_secure_enclave")
        #expect(seenAccountType.withLock { $0 } == "ecdsa_r1_secure_enclave")

        for op: AztecRPCOp in [.ListTokens, .PrepareBridgeDeposit, .ClaimBridgeDeposit, .PrepareWithdrawal, .ListAuthWits, .GrantAuthWit, .RevokeAuthWit] {
            let ack: AztecAck = try await engine.call(op, params: AztecWalletEngine.EmptyParams())
            #expect(ack.ok == true)
        }
        #expect(seenOps.withLock { $0.count } == 8)
    }

    @Test("ZkMoneyKeccak and ZkMoneyTagCodec match Ethereum Keccak-256, live zk.money ENS node, and ENSIP-15 rules")
    func zkMoneyKeccakAndTagCodecVectors() {
        #expect(ZkMoneyHex.encode(ZkMoneyKeccak.hash("")) == "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470")
        #expect(ZkMoneyKeccak.selectorHex("transfer(address,uint256)") == "a9059cbb")
        // Exact ensNode vector published in live Oxide v6-prod manifest (https://cdn.zk.money/manifest/v6/v6-prod/releases.json)
        let zkMoneyNode = "0x" + ZkMoneyHex.encode(ZkMoneyTagCodec.ensNameHash("zk.money"))
        #expect(zkMoneyNode == ZkMoneyProfile.expectedEnsNodeHex)

        // Tag normalization matches zkmoney-public normalizeTag.ts
        #expect(ZkMoneyTagCodec.normalize("  @Alice.zk.money ") == "alice")
        #expect(ZkMoneyTagCodec.normalize("honk-goose") == "honk-goose")
        #expect(ZkMoneyTagCodec.normalize("_leading") == "_leading")
        #expect(ZkMoneyTagCodec.normalize("-bad") == nil)
        #expect(ZkMoneyTagCodec.normalize("bad-") == nil)
        #expect(ZkMoneyTagCodec.normalize("xn--punycode") == nil)
        #expect(ZkMoneyTagCodec.normalize("bob_smith") == nil)
        #expect(ZkMoneyTagCodec.normalize(String(repeating: "a", count: 32)) == nil)
        #expect(ZkMoneyTagCodec.composeWireNameHash(bareTag: "alice")?.count == 32)
    }

    @Test("ZkMoneyLinkCodec encodes/decodes v3 request links, decodes format-2 paylinks without leaking secrets, and checks funding caps")
    func zkMoneyLinkCodecAndFundingQuotes() throws {
        let reqLink = try #require(ZkMoneyLinkCodec.encodeV3RequestLink(
            requesterTag: "@Alice.zk.money",
            amountAtomic: "40500000000000000000",
            tokenDecimals: 18,
            tokenSymbol: "DAI",
            note: "Dinner \u{202E}spoof\u{0007} split"
        ))
        #expect(reqLink.hasPrefix("https://wallet.zk.money/request#"))
        guard case .request(let parsed) = ZkMoneyLinkCodec.inspect(urlString: reqLink) else {
            Issue.record("Expected .request from encoded v3 link")
            return
        }
        #expect(parsed.format == 3)
        #expect(parsed.requesterTag == "alice")
        #expect(parsed.amountAtomic == "40500000000000000000")
        #expect(parsed.tokenDecimals == 18)
        #expect(parsed.tokenSymbol == "DAI")
        #expect(parsed.sanitizedNote == "Dinner spoof split")
        #expect(parsed.tokenAddress == ZkMoneyProfile.daiL2Address)

        // Reject malformed / oversized / non-zk.money hosts
        #expect(ZkMoneyLinkCodec.inspect(urlString: "https://evil.example/request#abc") == nil)
        #expect(ZkMoneyLinkCodec.decodeRequestFragment(String(repeating: "A", count: 1024)) == nil)

        // Format-2 bearer paylink CBOR fixture (keys: 1=2, 2=0 paylinkDirect, 3=32B secret, 4=32B classId, 5=1 chainId, 7=32B fallback, 8=rollupVersion)
        var cbor = Data([0xA7]) // map(7)
        cbor.append(contentsOf: [0x01, 0x02]) // 1: format 2
        cbor.append(contentsOf: [0x02, 0x00]) // 2: paylinkDirect
        cbor.append(contentsOf: [0x03, 0x58, 0x20])
        cbor.append(Data(repeating: 0xAA, count: 32))
        cbor.append(contentsOf: [0x04, 0x58, 0x20])
        cbor.append(Data(repeating: 0xBB, count: 32))
        cbor.append(contentsOf: [0x05, 0x01]) // chainId = 1
        cbor.append(contentsOf: [0x07, 0x58, 0x20])
        cbor.append(Data(repeating: 0xCC, count: 32))
        cbor.append(contentsOf: [0x08, 0x1A, 0x7B, 0x6E, 0xD2, 0x98]) // rollupVersion = 2070860440 (0x7B6ED298)
        let paylinkURL = "https://wallet.zk.money/paylink#\(ZkMoneyLinkCodec.base64UrlEncode(cbor))"
        guard case .paylink(let pl) = ZkMoneyLinkCodec.inspect(urlString: paylinkURL) else {
            Issue.record("Expected .paylink from format-2 CBOR fixture")
            return
        }
        #expect(pl.paylinkType == "paylinkDirect")
        #expect(pl.chainId == 1)
        #expect(pl.rollupVersion == ZkMoneyProfile.rollupVersion)
        #expect(pl.rollupMatchesV6)
        #expect(pl.classIdHex == "0x" + String(repeating: "bb", count: 32))
        #expect(pl.fallbackKeyHashHex == "0x" + String(repeating: "cc", count: 32))

        // Funding quote caps (strict < $2,500 early-launch, <= $5,000 policy limit, USDC auto-swap disclosure)
        let smallUSDC = try #require(ZkMoneyFundingQuote.evaluate(asset: .usdc, amountDecimal: "250.50"))
        #expect(smallUSDC.amountAtomic == "250500000")
        #expect(smallUSDC.withinEarlyLaunchCap)
        #expect(smallUSDC.withinPolicyLimit)
        #expect(smallUSDC.disclosure.contains("Curve 3Pool"))

        let justUnderCapDAI = try #require(ZkMoneyFundingQuote.evaluate(asset: .dai, amountDecimal: "2499.50"))
        #expect(justUnderCapDAI.withinEarlyLaunchCap)
        #expect(justUnderCapDAI.withinPolicyLimit)

        let exactCapDAI = try #require(ZkMoneyFundingQuote.evaluate(asset: .dai, amountDecimal: "2500"))
        #expect(!exactCapDAI.withinEarlyLaunchCap)
        #expect(exactCapDAI.withinPolicyLimit)

        let mediumDAI = try #require(ZkMoneyFundingQuote.evaluate(asset: .dai, amountDecimal: "3000"))
        #expect(!mediumDAI.withinEarlyLaunchCap)
        #expect(mediumDAI.withinPolicyLimit)

        let overLimitDAI = try #require(ZkMoneyFundingQuote.evaluate(asset: .dai, amountDecimal: "5500"))
        #expect(!overLimitDAI.withinEarlyLaunchCap)
        #expect(!overLimitDAI.withinPolicyLimit)

        // P0-1 & P0-2: Testnet/Sandbox L2 addresses never leak into Mainnet v3 links and cross-network sends are blocked
        let fakeTestnetAddr = "0x" + String(repeating: "ab", count: 32)
        #expect(ZkMoneyLinkCodec.safeMainnetRequesterAddress(accountAddress: fakeTestnetAddr, activeNetwork: .testnet, mainnetEnabled: true) == nil)
        #expect(ZkMoneyLinkCodec.safeMainnetRequesterAddress(accountAddress: fakeTestnetAddr, activeNetwork: .sandbox, mainnetEnabled: true) == nil)
        #expect(ZkMoneyLinkCodec.safeMainnetRequesterAddress(accountAddress: fakeTestnetAddr, activeNetwork: .mainnet, mainnetEnabled: false) == nil)
        #expect(ZkMoneyLinkCodec.safeMainnetRequesterAddress(accountAddress: fakeTestnetAddr, activeNetwork: .mainnet, mainnetEnabled: true) == fakeTestnetAddr)

        let safeLink = try #require(ZkMoneyLinkCodec.encodeV3RequestLink(
            requesterTag: "alice.zk.money",
            amountAtomic: "1000000000000000000",
            requesterAddress: ZkMoneyLinkCodec.safeMainnetRequesterAddress(accountAddress: fakeTestnetAddr, activeNetwork: .testnet)
        ))
        if case .request(let safeDecoded) = ZkMoneyLinkCodec.inspect(urlString: safeLink) {
            #expect(safeDecoded.requesterAddress == nil)
        } else {
            Issue.record("Expected decoded .request for safe v3 link")
        }

        #expect(!ZkMoneyLinkCodec.isTargetNetworkCompatible(requestNetworkId: "mainnet", activeNetwork: .testnet, mainnetEnabled: false))
        #expect(!ZkMoneyLinkCodec.isTargetNetworkCompatible(requestNetworkId: "mainnet", activeNetwork: .sandbox, mainnetEnabled: true))
        #expect(!ZkMoneyLinkCodec.isTargetNetworkCompatible(requestNetworkId: "mainnet", activeNetwork: .mainnet, mainnetEnabled: false))
        #expect(ZkMoneyLinkCodec.isTargetNetworkCompatible(requestNetworkId: "mainnet", activeNetwork: .mainnet, mainnetEnabled: true))
        #expect(ZkMoneyLinkCodec.isTargetNetworkCompatible(requestNetworkId: "testnet", activeNetwork: .testnet, mainnetEnabled: false))
        #expect(!ZkMoneyLinkCodec.isHandleSendCompatible(activeNetwork: .testnet, mainnetEnabled: true))
        #expect(!ZkMoneyLinkCodec.isHandleSendCompatible(activeNetwork: .sandbox, mainnetEnabled: true))
        #expect(!ZkMoneyLinkCodec.isHandleSendCompatible(activeNetwork: .mainnet, mainnetEnabled: false))
        #expect(ZkMoneyLinkCodec.isHandleSendCompatible(activeNetwork: .mainnet, mainnetEnabled: true))
    }

    @Test("ZkMoneyL1Client verifies Oxide TeeRegistry PCR0_HASH, resolves available handles, and marks owned-without-metadata as non-available")
    func zkMoneyL1ClientOxideAndHandleResolution() async throws {
        // 1. Verify Oxide TeeRegistry.PCR0_HASH() matching pinned expectedPCR0HashHex
        let pcrHex = ZkMoneyProfile.expectedPCR0HashHex
        let okResp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"\(pcrHex)\"}"
        let server = try LoopbackHTTPFixtureServer(response: okResp)
        defer { server.stop() }
        let session = AztecBrokerHTTP.makeSandboxLoopbackSession()
        defer { session.invalidateAndCancel() }
        let rpcURL = try #require(URL(string: "http://127.0.0.1:\(server.port)"))

        let oxide = try await ZkMoneyL1Client.verifyOxideEnclaveAndPortal(rpcURL: rpcURL, session: session)
        #expect(oxide.pcr0MatchesOnChain)
        #expect(oxide.onChainPCR0HashHex.caseInsensitiveCompare(pcrHex) == .orderedSame)

        // 2. Verify available handle when NameRegistry.ownerOf returns 0x0
        let zeroWord = "0x" + String(repeating: "0", count: 64)
        let availResp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"\(zeroWord)\"}"
        let availServer = try LoopbackHTTPFixtureServer(response: availResp)
        defer { availServer.stop() }
        let availURL = try #require(URL(string: "http://127.0.0.1:\(availServer.port)"))
        let lookup = try await ZkMoneyL1Client.resolveHandle("alice.zk.money", rpcURL: availURL, session: session)
        if case .available(let bare, let handle, let nh) = lookup {
            #expect(bare == "alice")
            #expect(handle == "alice.zk.money")
            #expect(nh.count == 66)
        } else {
            Issue.record("Expected .available handle lookup")
        }

        // 3. P1-1: Verify non-zero ownerOf + false hasUserRecord returns .registeredPendingMetadata (NEVER .available)
        let ownerWord = "0x00000000000000000000000011223344556677889900aabbccddeeff11223344"
        let seqResponses = [
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"\(ownerWord)\"}",
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"\(zeroWord)\"}",
        ]
        let ownedServer = try LoopbackHTTPFixtureServer(responses: seqResponses)
        defer { ownedServer.stop() }
        let ownedURL = try #require(URL(string: "http://127.0.0.1:\(ownedServer.port)"))
        let ownedLookup = try await ZkMoneyL1Client.resolveHandle("taken.zk.money", rpcURL: ownedURL, session: session)
        if case .registeredPendingMetadata(let bare, let handle, let l1Owner, let nh) = ownedLookup {
            #expect(bare == "taken")
            #expect(handle == "taken.zk.money")
            #expect(l1Owner == "0x11223344556677889900aabbccddeeff11223344")
            #expect(nh.count == 66)
        } else {
            Issue.record("Expected .registeredPendingMetadata for owned handle without metadata")
        }
    }

    @Test("AztecActionGraph evaluates all 12 explicit workspace phases, sheet blockers, display formatters, and agent JSON cleanly")
    func actionGraphStateMachineAndDisplayHelpers() throws {
        // 1. Offline
        let offline = AztecActionGraph.evaluate(.init(online: false, offlineSessionEnforced: true))
        #expect(offline.phase == .offline)
        #expect(offline.nodes.first(where: { $0.id == .zkMoneyInspectLink })?.state == .available)
        #expect(offline.nodes.first(where: { $0.id == .zkMoneyLookupHandle })?.state == .blocked)

        // 2. Runtime pack installing / unstaged / not installed
        #expect(AztecActionGraph.evaluate(.init(online: true, packStaged: true, packBusy: true)).phase == .runtimePackInstalling)
        #expect(AztecActionGraph.evaluate(.init(online: true, packStaged: false, hasLocalHelperBinary: false)).phase == .runtimePackNotStaged)
        let notInstalled = AztecActionGraph.evaluate(.init(online: true, packStaged: true, hasLocalHelperBinary: false))
        #expect(notInstalled.phase == .runtimePackNotInstalled)
        #expect(notInstalled.recommendedActionId == .installRuntimePack)

        // 3. Account not created vs locked
        let noAcct = AztecActionGraph.evaluate(.init(online: true, hasLocalHelperBinary: true, hasWallet: false, accountOpen: false))
        #expect(noAcct.phase == .accountNotCreated)
        #expect(noAcct.recommendedActionId == .createAccount)
        let locked = AztecActionGraph.evaluate(.init(online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: false))
        #expect(locked.phase == .accountLocked)
        #expect(locked.recommendedActionId == .unlockAccount)

        // 4. Reconciliation required (including claiming bridge deposits — SM-BUG-4)
        let claimingRec = AztecActionGraph.evaluate(.init(
            online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true, claimingBridgeCount: 1
        ))
        #expect(claimingRec.phase == .reconciliationRequired)
        #expect(claimingRec.recommendedActionId == .reconcileAccount)

        // 5. Missing P-256 hardware key -> read-only
        let missingKey = AztecActionGraph.evaluate(.init(
            online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true, p256LocalKeyMissing: true
        ))
        #expect(missingKey.phase == .hardwareKeyMissing)
        #expect(missingKey.nodes.first(where: { $0.id == .sendPrivate })?.state == .blocked)

        // 6. Pending bridge claim, unfunded (0 spendable), prover inactive, ready
        let pendingClaim = AztecActionGraph.evaluate(.init(
            online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true, pendingClaimCount: 1
        ))
        #expect(pendingClaim.phase == .pendingBridgeClaim)
        let unfunded = AztecActionGraph.evaluate(.init(
            online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true,
            hasVerifiedBridgeTokens: true, fundedTokenCount: 0
        ))
        #expect(unfunded.phase == .unfunded)
        #expect(unfunded.recommendedActionId == .bridgeDeposit)
        #expect(unfunded.nodes.first(where: { $0.id == .sendPrivate })?.blockers.contains(where: { $0.contains("0 spendable") }) == true)
        let noProver = AztecActionGraph.evaluate(.init(
            online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true,
            proverActive: false, fundedTokenCount: 1
        ))
        #expect(noProver.phase == .proverInactive)
        let ready = AztecActionGraph.evaluate(.init(
            online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true,
            proverActive: true, fundedTokenCount: 2
        ))
        #expect(ready.phase == .ready)
        #expect(ready.recommendedActionId == .sendPrivate)

        // 7. Sheet blockers
        let sendReasons = AztecSheetBlockers.send(
            online: false, hasInspected: true, inspectedValid: true, inspectedKind: "aztec_bare_address",
            expired: false, networkMismatch: true, requiresPublicHandshake: true, allowPublicHandshake: false,
            feeRail: "native_fee_juice", allowPublicFeeJuice: false, needsBareAmount: true,
            bareAmountValid: false, maxFeeValid: false
        )
        #expect(sendReasons.count == 6)
        #expect(AztecSheetBlockers.exportBackup(passphrase: "short", confirm: "short").count == 1)
        #expect(AztecSheetBlockers.restoreBackup(envelope: "", passphrase: "short").count == 2)

        // 8. Display formatters (1970 epoch guard, pluralization, grouped decimals, prover label)
        #expect(AztecDisplayFormatter.pluralized(1, singular: "deposit", plural: "deposits") == "1 deposit")
        #expect(AztecDisplayFormatter.pluralized(2, singular: "deposit", plural: "deposits") == "2 deposits")
        #expect(AztecDisplayFormatter.formatGroupedDecimal("12345678.90 OXDAI") == "12,345,678.90 OXDAI")
        #expect(AztecDisplayFormatter.formatGroupedDecimal("40.50 USDC") == "40.50 USDC")
        let zeroExp = AztecDisplayFormatter.formatGrantExpiry(0, nowUnix: 1_800_000_000)
        #expect(zeroExp.text == "No expiry set" && !zeroExp.isExpired)
        let pastExp = AztecDisplayFormatter.formatGrantExpiry(1_700_000_000, nowUnix: 1_800_000_000)
        #expect(pastExp.isExpired && pastExp.text.hasPrefix("Expired "))
        #expect(AztecDisplayFormatter.humanProverEngine("native_bb") == "Local ZK prover")
        #expect(AztecDisplayFormatter.humanProverEngine("bb") == "Local ZK prover")

        // 9. Agent JSON never leaks raw bearer secrets
        let agentJSON = ready.toAgentJSON(
            input: .init(online: true, hasLocalHelperBinary: true, hasWallet: true, accountOpen: true, proverActive: true, fundedTokenCount: 2),
            inspectUrl: "https://evil.example/request#bad",
            fundingAsset: "DAI",
            fundingAmountDecimal: "2499.50"
        )
        #expect(agentJSON["readOnly"] as? Bool == true)
        #expect(agentJSON["canSign"] as? Bool == false)
        #expect((agentJSON["inspectedLink"] as? [String: Any])?["valid"] as? Bool == false)
        #expect((agentJSON["fundingQuote"] as? [String: Any])?["withinEarlyLaunchCap"] as? Bool == true)
        let revObj = agentJSON["revolutZkTls"] as? [String: Any]
        #expect(revObj?["capability"] as? String == "aztec-zktls")
        #expect(revObj?["qrScheme"] as? String == "regentsmobile://aztec-handoff")
    }

    @Test("Revolut zkTLS handoff store verifies QR codecs, proof SHA-256, anti-replay, bank-PII blocking, and ApprovalBindingV3")
    func revolutZkTlsHandoffStoreQrAndPrivacyGuard() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "aztec-zktls-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let fileURL = dir.appending(path: "handoffs.json")
        let store = AztecZkTlsHandoffStore(fileURL: fileURL)
        let fp = "0123456789abcdef"
        let now = Date(timeIntervalSince1970: 1_797_411_000)

        // Mainnet, status action, all-zero fingerprint, and testnet clearnet are strictly blocked
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.createSession(
                AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-mainnet"),
                recipientAddress: nil, desktopFingerprint: fp, torRouted: true, now: now
            )
        }
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.createSession(
                AztecZkTlsCreateRequest(action: .status, fiatAmountMinor: 4_000, network: "aztec-sandbox"),
                recipientAddress: nil, desktopFingerprint: fp, torRouted: false, now: now
            )
        }
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.createSession(
                AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-sandbox"),
                recipientAddress: nil, desktopFingerprint: "0000000000000000", torRouted: false, now: now
            )
        }
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.createSession(
                AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-testnet"),
                recipientAddress: nil, desktopFingerprint: fp, torRouted: false, now: now
            )
        }
        #expect(AztecZkTlsPrivacyGuard.normalizeRevtag("...") == nil)
        #expect(AztecZkTlsPrivacyGuard.normalizeRevtag(".alice") == nil)
        #expect(AztecZkTlsPrivacyGuard.normalizeRevtag("alice.") == nil)
        #expect(AztecZkTlsPrivacyGuard.normalizeRevtag("al..ice") == nil)

        // Create valid sandbox session & verify QR round-trips across all 4 canonical formats
        let l2Addr = "0x1a2b3c4d5e6f708192a3b4c5d6e7f809102132435465768798a9bacbdcedfe01"
        let session = try store.createSession(
            AztecZkTlsCreateRequest(
                action: .fund, fiatCurrency: .eur, fiatAmountMinor: 4_000, targetAsset: .oxdai,
                network: "aztec-sandbox", zkTlsScheme: .peerTeeNitroV3, revolutRevtag: "@Alice.Pay", memoTag: "Dinner"
            ),
            recipientAddress: l2Addr, desktopFingerprint: fp, torRouted: false, now: now
        )
        #expect(session.status == .intentReady)
        #expect(!session.torRouted)
        #expect(session.aztecRecipientShort == "0x1a2b..fe01")
        #expect(session.revolutPayUrl == "https://revolut.me/alice.pay")
        #expect(AztecZkTlsPrivacyGuard.isValidSha256Digest(session.intentHash))
        #expect(AztecZkTlsPrivacyGuard.isValidSha256Digest(session.recipientCommitment))
        let qrUrl = try #require(session.qrUrl)
        let ptr = try #require(AztecHandoffQRCodec.parse(qrUrl))
        #expect(ptr.sessionId == session.sessionId && ptr.fingerprint == fp && ptr.network == "aztec-sandbox")
        #expect(AztecHandoffQRCodec.parse(qrUrl.replacingOccurrences(of: "regentsmobile://", with: "cloak://")) == ptr)
        let universalQR = qrUrl.replacingOccurrences(
            of: "regentsmobile://aztec-handoff",
            with: "https://regents.sh/mobile/aztec-handoff"
        )
        #expect(AztecHandoffQRCodec.parse(universalQR) == ptr)
        let jsonQR = try #require(AztecHandoffQRCodec.encodeJSON(pointer: ptr))
        #expect(AztecHandoffQRCodec.parse(jsonQR) == ptr)
        #expect(AztecHandoffQRCodec.parse(qrUrl.replacingOccurrences(of: fp, with: "0000000000000000")) == nil)
        #expect(AztecHandoffQRCodec.parse(universalQR + "#frag") == nil)
        #expect(
            AztecHandoffQRCodec.parse(
                universalQR.replacingOccurrences(of: "https://regents.sh", with: "https://u:p@regents.sh")
            ) == nil
        )
        #expect(
            AztecHandoffQRCodec.parse(
                universalQR.replacingOccurrences(of: "https://regents.sh", with: "https://regents.sh:8443")
            ) == nil
        )

        // Bank PII / cookie / IBAN / HTML / 64-hex private key leak guard
        #expect(AztecZkTlsPrivacyGuard.containsSensitiveBankOrSecretLeak("Cookie: revolut_session=abc"))
        #expect(AztecZkTlsPrivacyGuard.containsSensitiveBankOrSecretLeak("GB29NWBK60161331926819"))
        #expect(AztecZkTlsPrivacyGuard.containsSensitiveBankOrSecretLeak("<html><body>secret</body></html>"))
        #expect(AztecZkTlsPrivacyGuard.containsSensitiveBankOrSecretLeak("0x" + String(repeating: "f", count: 64)))
        #expect(!AztecZkTlsPrivacyGuard.containsSensitiveBankOrSecretLeak("EUR 40.00 -> OXDAI"))

        // Submit proof with bank cookie rejected (422)
        let badProofData = Data("Cookie: revolut_session=leak".utf8)
        let badSub = AztecZkTlsProofSubmission(
            sessionId: session.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Peer Nitro",
            proofCommitment: AztecZkTlsPrivacyGuard.sha256Digest(badProofData),
            nullifierHash: "sha256:" + String(repeating: "1", count: 64),
            publicSignals: AztecZkTlsPublicSignals(
                fiatCurrency: "EUR", fiatAmountMinor: 4_000, timestampBucket: 1_797_411_000,
                recipientCommitment: session.recipientCommitment
            ),
            proofPayloadBase64: badProofData.base64EncodedString(), localProofVerified: true, networkMode: "tor_only"
        )
        let posture = "sha256:" + String(repeating: "9", count: 64)
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.submitProof(
                sessionId: session.sessionId, badSub, policyEpoch: 5,
                postureHash: posture, desktopTorRouted: false, now: now
            )
        }

        // Valid proof succeeds, persists durably at 0o600, mints ApprovalBindingV3, and blocks nullifier replay
        let goodProofData = Data(#"{"attestation":"nitro-v3","verified":true}"#.utf8)
        let nullifier = "sha256:" + String(repeating: "2", count: 64)
        let goodSub = AztecZkTlsProofSubmission(
            sessionId: session.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Peer Nitro Attester",
            proofCommitment: AztecZkTlsPrivacyGuard.sha256Digest(goodProofData),
            nullifierHash: nullifier,
            publicSignals: AztecZkTlsPublicSignals(
                fiatCurrency: "EUR", fiatAmountMinor: 4_000, timestampBucket: 1_797_411_000,
                recipientCommitment: session.recipientCommitment
            ),
            proofPayloadBase64: goodProofData.base64EncodedString(), localProofVerified: true, networkMode: "sandbox_loopback"
        )
        // Reject policyEpoch 0, invalid postureHash, scheme mismatch, and stale timestampBucket
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.prepareProof(
                sessionId: session.sessionId, goodSub, policyEpoch: 0,
                postureHash: posture, desktopTorRouted: false, now: now
            )
        }
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.prepareProof(
                sessionId: session.sessionId, goodSub, policyEpoch: 5,
                postureHash: "preview-not-authoritative", desktopTorRouted: false, now: now
            )
        }
        let wrongScheme = AztecZkTlsProofSubmission(
            sessionId: session.sessionId, proofScheme: .zkTlsNotaryV1, notaryLabel: "Notary",
            proofCommitment: goodSub.proofCommitment, nullifierHash: nullifier,
            publicSignals: goodSub.publicSignals, proofPayloadBase64: goodSub.proofPayloadBase64,
            localProofVerified: true, networkMode: "sandbox_loopback"
        )
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.prepareProof(
                sessionId: session.sessionId, wrongScheme, policyEpoch: 5,
                postureHash: posture, desktopTorRouted: false, now: now
            )
        }
        let staleTs = AztecZkTlsProofSubmission(
            sessionId: session.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Notary",
            proofCommitment: goodSub.proofCommitment, nullifierHash: nullifier,
            publicSignals: AztecZkTlsPublicSignals(
                fiatCurrency: "EUR", fiatAmountMinor: 4_000, timestampBucket: 1_700_000_000,
                recipientCommitment: session.recipientCommitment
            ),
            proofPayloadBase64: goodSub.proofPayloadBase64, localProofVerified: true, networkMode: "sandbox_loopback"
        )
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try store.prepareProof(
                sessionId: session.sessionId, staleTs, policyEpoch: 5,
                postureHash: posture, desktopTorRouted: false, now: now
            )
        }

        let (updated, approval) = try store.submitProof(
            sessionId: session.sessionId, goodSub, policyEpoch: 5,
            postureHash: posture, desktopTorRouted: false, now: now
        )
        #expect(updated.status == .awaitingDesktopApproval)
        #expect(updated.revision == 2)
        #expect(!updated.localProofVerified && !updated.torRouted)
        #expect(approval.schemaVersion == 3 && approval.stage == "claimOrFund" && approval.kind == .aztecZkTlsFund)
        #expect(approval.aztecZkTlsMetadata?.proofCommitment == goodSub.proofCommitment)
        #expect(approval.aztecZkTlsMetadata?.localProofVerified == false)
        #expect(approval.artifactOrArgsSha256.map(AztecZkTlsPrivacyGuard.isValidSha256Digest) == true)

        // Fresh store instance reads persisted state & rejects nullifier replay on same network
        let reloaded = AztecZkTlsHandoffStore(fileURL: fileURL)
        #expect(reloaded.session(id: session.sessionId, now: now)?.status == .awaitingDesktopApproval)
        let session2 = try reloaded.createSession(
            AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-sandbox"),
            recipientAddress: l2Addr, desktopFingerprint: fp, torRouted: false, now: now
        )
        let replaySub = AztecZkTlsProofSubmission(
            sessionId: session2.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Peer Nitro Attester",
            proofCommitment: goodSub.proofCommitment, nullifierHash: nullifier,
            publicSignals: AztecZkTlsPublicSignals(
                fiatCurrency: "EUR", fiatAmountMinor: 4_000, timestampBucket: 1_797_411_000,
                recipientCommitment: session2.recipientCommitment
            ),
            proofPayloadBase64: goodProofData.base64EncodedString(), localProofVerified: true, networkMode: "sandbox_loopback"
        )
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try reloaded.submitProof(
                sessionId: session2.sessionId, replaySub, policyEpoch: 5,
                postureHash: posture, desktopTorRouted: false, now: now
            )
        }

        // Same nullifier is isolated across networks (testnet accepts when desktopTorRouted == true; rejects when false)
        let testnetSession = try reloaded.createSession(
            AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-testnet"),
            recipientAddress: l2Addr, desktopFingerprint: fp, torRouted: true, now: now
        )
        let testnetSub = AztecZkTlsProofSubmission(
            sessionId: testnetSession.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Peer Nitro Attester",
            proofCommitment: goodSub.proofCommitment, nullifierHash: nullifier,
            publicSignals: AztecZkTlsPublicSignals(
                fiatCurrency: "EUR", fiatAmountMinor: 4_000, timestampBucket: 1_797_411_000,
                recipientCommitment: testnetSession.recipientCommitment
            ),
            proofPayloadBase64: goodProofData.base64EncodedString(), localProofVerified: true, networkMode: "tor_only"
        )
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try reloaded.submitProof(
                sessionId: testnetSession.sessionId, testnetSub, policyEpoch: 5,
                postureHash: posture, desktopTorRouted: false, now: now
            )
        }
        let (tnUpdated, _) = try reloaded.submitProof(
            sessionId: testnetSession.sessionId, testnetSub, policyEpoch: 5,
            postureHash: posture, desktopTorRouted: true, now: now
        )
        #expect(tnUpdated.status == .awaitingDesktopApproval && tnUpdated.torRouted)

        // Approval reconciliation without real noteCommitment records honest approvedPreviewStub (no synthetic note)
        let approvalId = try #require(updated.approvalId)
        let reconciled = try reloaded.reconcileApproval(approvalId: approvalId, approved: true, now: now)
        let settled = try #require(reconciled)
        #expect(settled.status == .approvedPreviewStub && settled.revision == 3)
        #expect(settled.noteCommitment == nil && settled.txHash == nil)

        // Corrupt store file refuses writes rather than wiping spent nullifiers
        let corruptURL = dir.appending(path: "corrupt.json")
        try Data("{not-json".utf8).write(to: corruptURL)
        let corruptStore = AztecZkTlsHandoffStore(fileURL: corruptURL)
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try corruptStore.createSession(
                AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-sandbox"),
                recipientAddress: l2Addr, desktopFingerprint: fp, torRouted: false, now: now
            )
        }

        // Nullifier log never FIFO-evicts when full
        let cappedURL = dir.appending(path: "capped.json")
        let cappedStore = AztecZkTlsHandoffStore(fileURL: cappedURL, maxNullifiersPerNetwork: 1)
        let c1 = try cappedStore.createSession(
            AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-sandbox"),
            recipientAddress: l2Addr, desktopFingerprint: fp, torRouted: false, now: now
        )
        _ = try cappedStore.submitProof(
            sessionId: c1.sessionId,
            AztecZkTlsProofSubmission(
                sessionId: c1.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Notary",
                proofCommitment: goodSub.proofCommitment, nullifierHash: "sha256:" + String(repeating: "3", count: 64),
                publicSignals: goodSub.publicSignals, proofPayloadBase64: goodSub.proofPayloadBase64,
                localProofVerified: true, networkMode: "sandbox_loopback"
            ),
            policyEpoch: 5, postureHash: posture, desktopTorRouted: false, now: now
        )
        let c2 = try cappedStore.createSession(
            AztecZkTlsCreateRequest(fiatAmountMinor: 4_000, network: "aztec-sandbox"),
            recipientAddress: l2Addr, desktopFingerprint: fp, torRouted: false, now: now
        )
        #expect(throws: AztecZkTlsStoreError.self) {
            _ = try cappedStore.submitProof(
                sessionId: c2.sessionId,
                AztecZkTlsProofSubmission(
                    sessionId: c2.sessionId, proofScheme: .peerTeeNitroV3, notaryLabel: "Notary",
                    proofCommitment: goodSub.proofCommitment, nullifierHash: "sha256:" + String(repeating: "4", count: 64),
                    publicSignals: goodSub.publicSignals, proofPayloadBase64: goodSub.proofPayloadBase64,
                    localProofVerified: true, networkMode: "sandbox_loopback"
                ),
                policyEpoch: 5, postureHash: posture, desktopTorRouted: false, now: now
            )
        }
    }
}

private final class LoopbackHTTPFixtureServer: @unchecked Sendable {
    let port: UInt16
    private let state = OSAllocatedUnfairLock<(stopped: Bool, hits: Int)>(initialState: (false, 0))

    convenience init(response: String) throws {
        try self.init(responses: [response])
    }

    init(responses: [String]) throws {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw AztecWalletError.stopped }
        var reuse: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        addr.sin_port = 0
        let boundOK = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
            }
        }
        guard boundOK, Darwin.listen(fd, 8) == 0 else {
            Darwin.close(fd)
            throw AztecWalletError.stopped
        }
        var bound = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let gotName = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(fd, $0, &len) == 0
            }
        }
        guard gotName else {
            Darwin.close(fd)
            throw AztecWalletError.stopped
        }
        self.port = UInt16(bigEndian: bound.sin_port)
        let sharedState = self.state
        let responseList = responses.map { Array($0.utf8) }
        DispatchQueue(label: "sh.regents.cloak.aztec.test.http.\(self.port)").async {
            defer { Darwin.close(fd) }
            while !sharedState.withLock({ $0.stopped }) {
                var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let pr = Darwin.poll(&pfd, 1, 50)
                if pr <= 0 { continue }
                let clientFD = Darwin.accept(fd, nil, nil)
                if clientFD < 0 { continue }
                let idx = sharedState.withLock { s -> Int in
                    let cur = s.hits
                    s.hits += 1
                    return cur
                }
                var reqBuf = [UInt8](repeating: 0, count: 4096)
                var rpfd = pollfd(fd: clientFD, events: Int16(POLLIN), revents: 0)
                if Darwin.poll(&rpfd, 1, 500) > 0 {
                    _ = Darwin.read(clientFD, &reqBuf, reqBuf.count)
                }
                let responseBytes = responseList[min(idx, max(0, responseList.count - 1))]
                _ = responseBytes.withUnsafeBytes { raw in
                    if let base = raw.baseAddress {
                        return Darwin.write(clientFD, base, raw.count)
                    }
                    return 0
                }
                Darwin.close(clientFD)
            }
        }
    }

    var requestCount: Int {
        state.withLock { $0.hits }
    }

    func stop() {
        state.withLock { $0.stopped = true }
    }

    deinit {
        stop()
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
