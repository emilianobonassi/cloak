@testable import CloakChat
import CloakControl
import Darwin
import Foundation
import Testing

@Suite("Area 9: NEAR AI, Phala, Orbio & Secrets Broker Hardening")
struct NearEnclavesBrokerHardeningTests {
    // MARK: - NEAR AI Attestation, Signatures & Catalog Parsing

    @Test("NearProof detects hybrid post-quantum TLS and formats TLS summary")
    func nearProofHybridPQAndSummary() {
        let pqProof = NearProof(
            passedAt: Date(timeIntervalSince1970: 1_795_200_000),
            modelServers: 3,
            gpus: 24,
            tlsProtocol: "TLSv1.3",
            tlsCipherSuite: "TLS_AES_256_GCM_SHA384",
            tlsKeyExchange: "X25519MLKEM768"
        )
        #expect(pqProof.isHybridPostQuantumTLS == true)
        #expect(pqProof.tlsSummary == "TLSv1.3 · X25519MLKEM768")

        let classical = NearProof(
            passedAt: Date(timeIntervalSince1970: 1_795_200_000),
            modelServers: 1,
            gpus: 8,
            tlsProtocol: "TLSv1.3",
            tlsCipherSuite: nil,
            tlsKeyExchange: "X25519"
        )
        #expect(classical.isHybridPostQuantumTLS == false)
        #expect(classical.tlsSummary == "TLSv1.3 · X25519")

        let partial = NearProof(
            passedAt: Date(timeIntervalSince1970: 1_795_200_000),
            modelServers: 1,
            gpus: 1,
            tlsProtocol: nil,
            tlsCipherSuite: nil,
            tlsKeyExchange: nil
        )
        #expect(partial.isHybridPostQuantumTLS == false)
        #expect(partial.tlsSummary == nil)

        #expect(ProofFreshness.everyMessage.rawValue == 0)
        #expect(ProofFreshness.tenMinutes.rawValue == 600)
        #expect(ProofFreshness.oneHour.rawValue == 3600)
    }

    @Test("NearProof decodes model_key and gateway_tls_key_sha256, formats hardwareSummary, and round-trips through Turn & SentCloudReceipt")
    func nearProofProvenanceAndReceiptRoundTrip() throws {
        let wireJSON = Data("""
        {
          "passed_at": 1795200000,
          "model_servers": 2,
          "gpus": 16,
          "model_key": "0123456789abcdef0123456789abcdef",
          "gateway_tls_key_sha256": "fedcba9876543210fedcba9876543210",
          "tls_protocol": "TLSv1.3",
          "tls_cipher_suite": "TLS_AES_256_GCM_SHA384",
          "tls_key_exchange": "X25519MLKEM768"
        }
        """.utf8)
        let dec = JSONDecoder()
        dec.keyDecodingStrategy = .convertFromSnakeCase
        dec.dateDecodingStrategy = .secondsSince1970
        let proof = try dec.decode(NearProof.self, from: wireJSON)
        #expect(proof.modelKey == "0123456789abcdef0123456789abcdef")
        #expect(proof.gatewayTlsKeySha256 == "fedcba9876543210fedcba9876543210")
        #expect(proof.modelKeyFingerprint == "0123456789abcdef…")
        #expect(proof.gatewayTlsFingerprint == "fedcba9876543210…")
        #expect(proof.hardwareSummary == "Intel TDX + GPU · 2 servers, 16 GPUs · E2EE v4 · PQ-TLS")

        let turn = Turn(original: "hi", reworded: nil, answer: "hello", nearProof: proof)
        let roundTripped = try JSONDecoder().decode(Turn.self, from: JSONEncoder().encode(turn))
        #expect(roundTripped.nearProof == proof)

        let prepared = PreparedCloudRequest(
            conversationID: UUID(), turnID: turn.id, providerName: "NEAR AI", modelName: "Qwen/Qwen3.8-27B",
            destination: "NEAR AI · Qwen/Qwen3.8-27B", transport: "Direct HTTPS · E2EE v4",
            outgoingText: "hi", wireMessages: [CloudWireMessage(index: 0, role: "user", content: "hi")],
            replacements: [], replacementCount: 0,
            includedContext: CloudIncludedContext(priorTurnCount: 0, projectName: nil, privateTermsCount: 0, localContextExcludedNote: "None"),
            spending: CloudSpendingSummary(method: "NEAR API key", detail: "Billed to NEAR"),
            rewrittenLocally: false, restoresInReply: false
        )
        let sig = NearResponseSignature(status: .verified, kind: .providerTee, chatId: "cmpl-1", signingAlgo: "ed25519")
        let receipt = SentCloudReceipt(from: prepared, nearSignature: sig, nearProof: proof)
        #expect(receipt.nearProof == proof)
        let entry = CloudReceiptBundle.Entry(from: receipt)
        let scope = try #require(entry.observationBounds?.verifiedExecutionScope)
        #expect(scope.contains("Intel TDX + NVIDIA GPU"))
        #expect(scope.contains("not model weights or host non-retention"))
    }

    @Test("NearStop distinguishes signature verification failures, HTTP 401/403 key rejection, and Keychain errors")
    func nearStopClassification() {
        let invalidSig = NearStop(
            kind: .reply,
            sent: true,
            text: "the reply was refused: response signature failed verification: bad ed25519"
        )
        #expect(invalidSig.signatureFailure == .invalid)

        let missingSig = NearStop(
            kind: .reply,
            sent: true,
            text: "the reply was refused: required response signature unavailable: header absent"
        )
        #expect(missingSig.signatureFailure == .requiredButUnavailable)

        let nonReply = NearStop(
            kind: .status,
            code: 401,
            sent: true,
            text: "the reply was refused: response signature failed verification: spoofed"
        )
        #expect(nonReply.signatureFailure == nil)
        #expect([401, 403].contains(nonReply.code))

        let keychainErr = NearStop(kind: .key, sent: false, text: "errSecInteractionNotAllowed")
        #expect(keychainErr.kind == .key)
        #expect(keychainErr.code == nil)
        #expect(keychainErr.sent == false)
    }

    @Test("NearResponseSignature labels verified provider TEE, verified gateway, and unavailable cleanly")
    func nearResponseSignatureLabels() {
        let providerTee = NearResponseSignature(status: .verified, kind: .providerTee, signingAlgo: "ed25519")
        #expect(providerTee.isVerified == true)
        #expect(providerTee.badgeLabel == "Model TEE signed")

        let gateway = NearResponseSignature(status: .verified, kind: .gateway, signingAlgo: "ecdsa")
        #expect(gateway.isVerified == true)
        #expect(gateway.badgeLabel == "Gateway signed")

        // A verified status without a concrete kind must fail closed to unavailable.
        let malformedVerified = NearResponseSignature(status: .verified, kind: nil)
        #expect(malformedVerified.isVerified == false)
        #expect(malformedVerified.badgeLabel == "Signature unavailable")

        let unavailable = NearResponseSignature(status: .unavailable, kind: nil)
        #expect(unavailable.isVerified == false)
        #expect(unavailable.badgeLabel == "Signature unavailable")
    }

    @Test("NearModel.parseConfidentialTEEModels filters non-TEE/utility/unready models and orders Red models last")
    func nearModelCatalogFiltering() {
        let json = Data("""
        {
          "data": [
            {"id": "Qwen/Qwen3.8-27B-abliterated", "owned_by": "nearai", "is_ready": true, "input_modalities": ["text"], "output_modalities": ["text"]},
            {"id": "Qwen/Qwen3.8-27B", "owned_by": "nearai", "is_ready": true, "input_modalities": ["text", "image"], "output_modalities": ["text"], "supported_features": ["tools", "reasoning"]},
            {"id": "openai/whisper-large", "owned_by": "nearai", "is_ready": true, "input_modalities": ["text"], "output_modalities": ["text"]},
            {"id": "nearai/bge-embedding", "owned_by": "nearai", "is_ready": true},
            {"id": "nearai/not-ready-model", "owned_by": "nearai", "is_ready": false},
            {"id": "thirdparty/unattested", "owned_by": "other", "is_ready": true},
            {"id": "nearai/vision-only", "owned_by": "nearai", "is_ready": true, "input_modalities": ["image"], "output_modalities": ["image"]},
            {"id": "Qwen/Qwen3.8-27B", "owned_by": "nearai", "is_ready": true}
          ]
        }
        """.utf8)
        let parsed = NearModel.parseConfidentialTEEModels(from: json)
        #expect(parsed.map(\.id) == ["Qwen/Qwen3.8-27B", "Qwen/Qwen3.8-27B-abliterated"])
        #expect(parsed[0].isRedTeam == false)
        #expect(parsed[0].supportsImages == true)
        #expect(parsed[0].supportsTools == true)
        #expect(parsed[0].supportsReasoning == true)
        #expect(parsed[1].isRedTeam == true)
        #expect(parsed[1].name.contains("Red"))
    }

    @Test("Near.sanitizedChatPayload enforces allowlist, forces stream=false, strips unknown keys, and rejects invalid bodies")
    func nearSanitizedChatPayload() throws {
        let raw = Data("""
        {
          "model": "untrusted/model",
          "stream": true,
          "user": "leaked-user-id",
          "metadata": {"trace": "drop-me"},
          "messages": [
            {"role": "user", "content": "hello", "extra_secret": "drop-me"}
          ],
          "tools": [
            {"type": "function", "function": {"name": "search", "description": "Find docs", "parameters": {"type": "object"}, "strict": true, "extra_fn": 1}},
            {"type": "code_interpreter"}
          ],
          "tool_choice": {"type": "function", "function": {"name": "search", "bogus": 1}}
        }
        """.utf8)
        let clean = try Near.sanitizedChatPayload(
            from: raw,
            defaultModel: "Qwen/Qwen3.8-27B",
            allowedModels: ["Qwen/Qwen3.8-27B"]
        )
        #expect(clean["model"] as? String == "Qwen/Qwen3.8-27B")
        #expect(clean["stream"] as? Bool == false)
        #expect(clean["user"] == nil)
        #expect(clean["metadata"] == nil)
        let msgs = try #require(clean["messages"] as? [[String: Any]])
        #expect(msgs.count == 1)
        #expect(msgs[0]["extra_secret"] == nil)
        let tools = try #require(clean["tools"] as? [[String: Any]])
        #expect(tools.count == 1)
        let fn = try #require(tools[0]["function"] as? [String: Any])
        #expect(fn["strict"] as? Bool == true)
        #expect(fn["extra_fn"] == nil)

        // Empty messages must fail closed with sent == false.
        let emptyMessages = Data(#"{"model":"Qwen/Qwen3.8-27B","messages":[]}"#.utf8)
        do {
            _ = try Near.sanitizedChatPayload(from: emptyMessages)
            Issue.record("Expected NearStop for empty messages")
        } catch let stop {
            #expect(stop.kind == .request)
            #expect(stop.sent == false)
        }

        // Non-JSON payload must fail closed with sent == false.
        do {
            _ = try Near.sanitizedChatPayload(from: Data("not-json".utf8))
            Issue.record("Expected NearStop for invalid JSON")
        } catch let stop {
            #expect(stop.kind == .request)
            #expect(stop.sent == false)
        }
    }

    // MARK: - Phala & CloudReceiptBundle Attestation Scope + Integrity

    private static func makePrepared(
        turnID: UUID = UUID(),
        provider: String,
        model: String,
        destination: String
    ) -> PreparedCloudRequest {
        PreparedCloudRequest(
            conversationID: UUID(),
            turnID: turnID,
            providerName: provider,
            modelName: model,
            destination: destination,
            transport: "Tor + TLS 1.3",
            outgoingText: "redacted prompt",
            wireMessages: [CloudWireMessage(index: 0, role: "user", content: "redacted prompt")],
            replacements: [],
            replacementCount: 0,
            includedContext: CloudIncludedContext(priorTurnCount: 0),
            spending: CloudSpendingSummary(method: "API Key", detail: provider),
            rewrittenLocally: false,
            restoresInReply: false
        )
    }

    @Test("PhalaModel converts per-token decimal pricing to per-million and marks uncensored models")
    func phalaModelDecodingAndOpenAIJSON() throws {
        let json = Data("""
        {
          "id": "phala/llama-uncensored",
          "name": "Llama Uncensored",
          "contextLength": 131072,
          "pricing": {"prompt": "0.00000040", "completion": "0.00000120"}
        }
        """.utf8)
        let model = try JSONDecoder().decode(PhalaModel.self, from: json)
        #expect(model.isUncensored == true)
        #expect(model.inputPerMillion == Decimal(string: "0.40"))
        #expect(model.outputPerMillion == Decimal(string: "1.20"))

        let listData = try PhalaModel.openAIModelsJSON(for: [model])
        let obj = try #require(try JSONSerialization.jsonObject(with: listData) as? [String: Any])
        let items = try #require(obj["data"] as? [[String: Any]])
        #expect(items.count == 1)
        #expect(items[0]["owned_by"] as? String == "phala")
    }

    @Test("CloudReceiptBundle deduplicates turns, distinguishes NEAR/Phala/unverified execution scopes, rejects tampered/unsupported bundles, and saves 0600")
    func cloudReceiptBundleHardening() throws {
        let proofJSON = Data(#"{"passed_at":1795125440,"keyset_digest":"ks-1","not_after":1795211840,"tls_key_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","app_id":"app-phala-9","compose_sha256":"comp-abc","repo_url":"https://github.com/phala/gw","repo_commit":"deadbeef12345678","tls_protocol":"TLSv1.3","tls_key_exchange":"X25519"}"#.utf8)
        let receiptJSON = Data(#"{"id":"rcpt-101","served_at":1795125441,"key_id":"kid-9","request_sha256":"req-h","response_sha256":"res-h","upstream":[{"session_id":"s1","model_id":"qwen/qwen3.8-27b","host":"gpu02.phala.example","tee_source":"intel-tdx"}]}"#.utf8)
        let dec = JSONDecoder()
        dec.keyDecodingStrategy = .convertFromSnakeCase
        dec.dateDecodingStrategy = .secondsSince1970
        let phalaProof = try dec.decode(PhalaProof.self, from: proofJSON)
        let phalaReceipt = try dec.decode(PhalaReceipt.self, from: receiptJSON)
        #expect(phalaProof.commit == "deadbee")
        #expect(phalaProof.tlsKeyPrint == "0123456789abcdef")

        let sharedTurnID = UUID()
        var phalaOlder = SentCloudReceipt(
            from: Self.makePrepared(turnID: sharedTurnID, provider: "Phala", model: "qwen/qwen3.8-27b", destination: "inference.phala.com"),
            sentAt: Date(timeIntervalSince1970: 1_795_125_442)
        )
        phalaOlder.phala = PhalaEvidence(proof: phalaProof, receipt: phalaReceipt)
        var phalaNewerDup = SentCloudReceipt(
            from: Self.makePrepared(turnID: sharedTurnID, provider: "Phala", model: "qwen/qwen3.8-27b", destination: "inference.phala.com"),
            sentAt: Date(timeIntervalSince1970: 1_795_125_450)
        )
        phalaNewerDup.phala = PhalaEvidence(proof: phalaProof, receipt: phalaReceipt)

        let nearSent = SentCloudReceipt(
            from: Self.makePrepared(provider: "NEAR AI", model: "Qwen/Qwen3.8-27B", destination: "cloud-api.near.ai"),
            sentAt: Date(timeIntervalSince1970: 1_795_125_460),
            nearSignature: NearResponseSignature(status: .verified, kind: .providerTee, signingAlgo: "ed25519", signingAddress: "0xabc")
        )
        let plainSent = SentCloudReceipt(
            from: Self.makePrepared(provider: "Orbio Gateway", model: "gpt-4.1", destination: "api.orbio.example"),
            sentAt: Date(timeIntervalSince1970: 1_795_125_440)
        )

        let bundle = CloudReceiptBundleExporter.makeBundle(
            receipts: [phalaOlder, plainSent, nearSent, phalaNewerDup],
            build: CloudReceiptBundle.BuildPosture(release: "0.11.0-1188", securityProfile: "Offline Session"),
            exportedAt: Date(timeIntervalSince1970: 1_795_125_500)
        )
        // Duplicate turnID collapsed to newest; sorted descending by sentAt.
        #expect(bundle.entries.count == 3)
        #expect(bundle.entries[0].providerName == "NEAR AI")
        #expect(bundle.entries[1].providerName == "Phala")
        #expect(bundle.entries[2].providerName == "Orbio Gateway")
        #expect(bundle.build.securityProfile == "Offline Session")

        // Honest execution scope attribution per provider.
        #expect(bundle.entries[0].observationBounds?.verifiedExecutionScope?.contains("NEAR response signature") == true)
        #expect(bundle.entries[1].observationBounds?.verifiedExecutionScope?.contains("gateway hardware attestation") == true)
        #expect(bundle.entries[2].observationBounds?.verifiedExecutionScope == nil)

        let encoded = try CloudReceiptBundleExporter.encodeJSON(bundle)
        let verified = try CloudReceiptBundleExporter.decodeAndVerify(data: encoded)
        #expect(verified.isValid == true)
        #expect(verified.verifiedNearSignatureCount == 1)

        // Tampering build.securityProfile invalidates bundleSHA256.
        let tamperedProfile = Data(
            String(decoding: encoded, as: UTF8.self)
                .replacingOccurrences(of: "Offline Session", with: "All modes")
                .utf8
        )
        let tamperedProfileResult = try CloudReceiptBundleExporter.decodeAndVerify(data: tamperedProfile)
        #expect(tamperedProfileResult.isValid == false)
        #expect(tamperedProfileResult.digestMatches == false)

        // Unsupported schemaVersion must fail validation cleanly (formatting-independent JSON mutation).
        var rawObj = try #require(try JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        rawObj["schemaVersion"] = 99
        let badSchema = try JSONSerialization.data(withJSONObject: rawObj, options: [.sortedKeys])
        let badSchemaResult = try CloudReceiptBundleExporter.decodeAndVerify(data: badSchema)
        #expect(badSchemaResult.unsupportedSchemaVersion == true)
        #expect(badSchemaResult.isValid == false)

        // Owner-only save enforces 0600 permissions and verifies via verifyFile.
        let dir = FileManager.default.temporaryDirectory.appending(path: "cloak-rcpt-\(UUID().uuidString.prefix(8))", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let outURL = dir.appending(path: "bundle.json")
        try CloudReceiptBundleExporter.saveOwnerOnly(bundle, to: outURL)
        let perms = (try FileManager.default.attributesOfItem(atPath: outURL.path)[.posixPermissions] as? NSNumber)?.intValue
        #expect(perms == 0o600)
        let diskVerified = try CloudReceiptBundleExporter.verifyFile(at: outURL)
        #expect(diskVerified.isValid == true)
    }

    // MARK: - Security Profile Matrix for NEAR, Phala & Orbio

    @Test("SecurityProfile gates NEAR, Phala, and Orbio consistently across localOnly, anonCloud, and privateCloud")
    func securityProfileEnclaveAndOrbioMatrix() {
        #expect(SecurityProfile.localOnly.allowsNear == false)
        #expect(SecurityProfile.localOnly.allowsTokenInference == false)
        #expect(SecurityProfile.localOnly.allowsCloudIntegrations == false)

        #expect(SecurityProfile.anonCloud.allowsNear == false)
        #expect(SecurityProfile.anonCloud.allowsTokenInference == false)
        #expect(SecurityProfile.anonCloud.allowsCloudIntegrations == false)
        #expect(SecurityProfile.anonCloud.allowsAnyCloud == true)

        #expect(SecurityProfile.privateCloud.allowsNear == true)
        #expect(SecurityProfile.privateCloud.allowsTokenInference == true)
        #expect(SecurityProfile.privateCloud.allowsCloudIntegrations == true)
    }

    // MARK: - Secrets & SSH Broker FFI Edge Cases

    private static func makeShortTempDir(prefix: String) throws -> URL {
        // Keep path short under /tmp so Unix domain sockets stay well under macOS SUN_LEN (104 bytes).
        let url = URL(filePath: "/tmp/\(prefix)-\(UUID().uuidString.prefix(8))", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    @Test("SecretsBroker fails closed on corrupt policy, blocks unallowed vaults, never logs secrets, and short-circuits hung-up clients")
    func secretsBrokerPolicyAuditAndHangup() throws {
        let dir = try Self.makeShortTempDir(prefix: "sb-pol")
        defer { try? FileManager.default.removeItem(at: dir) }

        final class Counter: @unchecked Sendable {
            private let lock = NSLock()
            private var value = 0
            func inc() { lock.lock(); value += 1; lock.unlock() }
            var count: Int { lock.lock(); defer { lock.unlock() }; return value }
        }
        let approveCalls = Counter()

        let secretValue = "super-sensitive-token-987654321"
        let broker = SecretsBroker(
            baseDir: dir,
            approver: { _, _ in
                approveCalls.inc()
                return (true, "approved")
            },
            opRead: { _, _ in .success(secretValue) }
        )

        // 1. Corrupt policy.json must fail closed with error and zero allowed vaults.
        try Data("{not valid json".utf8).write(to: broker.policyURL)
        let badPolicy = broker.loadPolicy()
        #expect(badPolicy.error != nil)
        #expect(badPolicy.allowedVaults.isEmpty)
        #expect(badPolicy.sshApprovalMaxMinutes == 0)

        let corruptResp = broker.processSecretsRequest([
            "action": "read",
            "refs": ["op://Agents/demo/token"],
        ])
        #expect(corruptResp["ok"] as? Bool == false)
        #expect((corruptResp["error"] as? String)?.contains("requests blocked until fixed") == true)
        #expect(approveCalls.count == 0)

        // 2. Valid policy allowing only "Agents" rejects other vaults without prompting.
        try broker.savePolicy(.starter(hostLabel: "devbox"))
        let blockedVault = broker.processSecretsRequest([
            "action": "read",
            "refs": ["op://Personal/bank/pin"],
        ])
        #expect(blockedVault["ok"] as? Bool == false)
        #expect((blockedVault["error"] as? String)?.contains("not allowed") == true)
        #expect(approveCalls.count == 0)

        // 3. Hung-up client socket must abort before invoking the approver.
        var fds: [Int32] = [-1, -1]
        #expect(Darwin.socketpair(AF_UNIX, SOCK_STREAM, 0, &fds) == 0)
        Darwin.close(fds[1]) // peer hung up
        defer { Darwin.close(fds[0]) }
        let hungResp = broker.processSecretsRequest(
            ["action": "read", "refs": ["op://Agents/demo/token"]],
            clientFD: fds[0]
        )
        #expect(hungResp["ok"] as? Bool == false)
        #expect(approveCalls.count == 0)

        // 4. Approved request returns the secret but NEVER writes it to audit.log.
        let okResp = broker.processSecretsRequest([
            "action": "read",
            "refs": ["op://Agents/demo/token"],
            "why": "unit test read",
        ])
        #expect(okResp["ok"] as? Bool == true)
        let values = try #require(okResp["values"] as? [String: String])
        #expect(values["op://Agents/demo/token"] == secretValue)
        #expect(approveCalls.count == 1)

        let rawAudit = try String(contentsOf: broker.auditURL, encoding: .utf8)
        #expect(!rawAudit.contains(secretValue))
        let entries = broker.recentAuditEntries(limit: 10)
        #expect(entries.contains(where: { $0.decision == "blocked-vault" }))
        #expect(entries.contains(where: { $0.decision == "approved" }))
    }

    @Test("SecretsBroker records cancelled/timeout denials, sanitizes BiDi prompts, and parses SSHSIG + hostbound login targets")
    func secretsBrokerDenialSanitizationAndWireParsing() throws {
        let dir = try Self.makeShortTempDir(prefix: "sb-deny")
        defer { try? FileManager.default.removeItem(at: dir) }

        let broker = SecretsBroker(
            baseDir: dir,
            approver: { _, _ in (false, "cancelled by user") }
        )
        try broker.savePolicy(.starter(hostLabel: "devbox"))
        let denied = broker.processSecretsRequest([
            "action": "read",
            "refs": ["op://Agents/ci/api_key"],
        ])
        #expect(denied["ok"] as? Bool == false)
        #expect((denied["error"] as? String)?.contains("cancelled by user") == true)
        let latest = try #require(broker.recentAuditEntries(limit: 5).first)
        #expect(latest.decision == "denied")
        #expect(latest.detail == "cancelled by user")

        // BiDi override & control-char stripping via FFI clean().
        let dirty = "dev\u{202E}box\u{200B}\n\tname"
        #expect(SecretsBroker.clean(dirty, limit: 40) == "dev box name")

        // SSHSIG "git" namespace extraction.
        let keyBlob = Data("ssh-ed25519-pub-key-blob".utf8)
        var sshsigData = Data("SSHSIG".utf8)
        sshsigData.append(SecretsBroker.putSSHString(Data("git".utf8)))
        var signReq = Data([13]) // SSH_AGENTC_SIGN_REQUEST
        signReq.append(SecretsBroker.putSSHString(keyBlob))
        signReq.append(SecretsBroker.putSSHString(sshsigData))
        #expect(SecretsBroker.sshsigNamespace(signReq) == "git")
        #expect(SecretsBroker.loginTarget(signReq) == nil)

        // OpenSSH 8.9+ publickey-hostbound-v00@openssh.com login target extraction.
        let hostKeyBlob = Data("host-ed25519-pub-key-blob".utf8)
        var userauth = Data()
        userauth.append(SecretsBroker.putSSHString(Data("session-id-123".utf8)))
        userauth.append(50) // SSH2_MSG_USERAUTH_REQUEST
        userauth.append(SecretsBroker.putSSHString(Data("deploy".utf8)))
        userauth.append(SecretsBroker.putSSHString(Data("ssh-connection".utf8)))
        userauth.append(SecretsBroker.putSSHString(Data("publickey-hostbound-v00@openssh.com".utf8)))
        userauth.append(1)
        userauth.append(SecretsBroker.putSSHString(Data("ssh-ed25519".utf8)))
        userauth.append(SecretsBroker.putSSHString(keyBlob))
        userauth.append(SecretsBroker.putSSHString(hostKeyBlob))
        var hostboundReq = Data([13])
        hostboundReq.append(SecretsBroker.putSSHString(keyBlob))
        hostboundReq.append(SecretsBroker.putSSHString(userauth))

        let target = try #require(SecretsBroker.loginTarget(hostboundReq))
        #expect(target.user == "deploy")
        #expect(target.hostFingerprint == SecretsBroker.fingerprint(hostKeyBlob))
        #expect(SecretsBroker.sshsigNamespace(hostboundReq) == nil)
    }

    @Test("SecretsBroker.start tightens loose directory permissions, sweeps orphaned .sock.tmp files, and recovers from stale sockets")
    func secretsBrokerSocketRecoveryFFI() throws {
        let dir = try Self.makeShortTempDir(prefix: "sb-rec")
        defer { try? FileManager.default.removeItem(at: dir) }

        // Loosen dir permissions and seed orphaned temp socket + stale regular file at secrets.sock.
        #expect(Darwin.chmod(dir.path, 0o755) == 0)
        let orphanTmp = dir.appending(path: "secrets.sock.tmp.999999")
        let staleSock = dir.appending(path: "secrets.sock")
        try Data().write(to: orphanTmp)
        try Data().write(to: staleSock)

        let broker = SecretsBroker(baseDir: dir, approver: { _, _ in (false, "denied") })
        try broker.start(starterHostLabel: "devbox")
        defer { broker.stop() }

        #expect(broker.isRunning == true)
        #expect(FileManager.default.fileExists(atPath: orphanTmp.path) == false)

        let dirPerms = (try FileManager.default.attributesOfItem(atPath: dir.path)[.posixPermissions] as? NSNumber)?.intValue
        #expect(dirPerms == 0o700)
        let sockPerms = (try FileManager.default.attributesOfItem(atPath: broker.secretsSocketURL.path)[.posixPermissions] as? NSNumber)?.intValue
        #expect(sockPerms == 0o600)
    }
}
