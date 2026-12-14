import CloakChat
import CloakControl
import CloakEVMSignerCore
import Foundation
import Security
import Testing

@Suite("EVM Signer XPC Boundary & Policy")
struct EVMSignerXPCTests {
    private static let testKeyHex = "4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318"
    private static let testAddress = "0x2c7536E3605D9C16a7a3D7b1898e529396a65c23"

    private static func hexBytes(_ hex: String) -> Data {
        var out = Data(capacity: hex.count / 2)
        var idx = hex.startIndex
        while idx < hex.endIndex {
            let next = hex.index(idx, offsetBy: 2)
            out.append(UInt8(hex[idx..<next], radix: 16)!)
            idx = next
        }
        return out
    }

    @Test("Service bundle identifiers derive strictly from host bundle ID and reject unauthorized hosts")
    func bundleIdentifierDerivationAndPinning() {
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "sh.regents.cloak") == "sh.regents.cloak.evm-signer")
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "sh.regents.cloak.dev") == "sh.regents.cloak.dev.evm-signer")
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "sh.regents.cloak.dev.l") == "sh.regents.cloak.dev.l.evm-signer")
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "sh.regents.cloak.dev.wallet-preview.a") == "sh.regents.cloak.dev.wallet-preview.a.evm-signer")

        #expect(EVMSignerXPCConstants.hostBundleIdentifier(fromServiceBundleID: "sh.regents.cloak.evm-signer") == "sh.regents.cloak")
        #expect(EVMSignerXPCConstants.hostBundleIdentifier(fromServiceBundleID: "sh.regents.cloak.dev.l.evm-signer") == "sh.regents.cloak.dev.l")

        // Unauthorized / malformed bundle IDs must fail closed
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "com.evil.app") == nil)
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "sh.regents.cloak.dev.L") == nil)
        #expect(EVMSignerXPCConstants.serviceName(forHostBundleID: "sh.regents.cloak.dev.ab") == nil)
        #expect(EVMSignerXPCConstants.hostBundleIdentifier(fromServiceBundleID: "sh.regents.cloak") == nil)
        #expect(EVMSignerXPCConstants.hostBundleIdentifier(fromServiceBundleID: "com.evil.app.evm-signer") == nil)

        let req = EVMSignerXPCConstants.codeSigningRequirement(forBundleID: "sh.regents.cloak.dev.l")
        #expect(req.contains(#"identifier "sh.regents.cloak.dev.l""#))
        #expect(req.contains(#"subject.OU] = "367G3Z7G3J""#))
    }

    @Test("Execution mode enforces XPC isolation inside bundled .app and falls back cleanly under swift test")
    func executionModeResolution() throws {
        let tempDir = FileManager.default.temporaryDirectory.appending(path: "cloak-xpc-mode-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let fakeApp = tempDir.appending(path: "Cloak Dev L.app")
        let fakeXPC = fakeApp.appending(path: "Contents/XPCServices/CloakEVMSigner.xpc")
        try FileManager.default.createDirectory(at: fakeXPC, withIntermediateDirectories: true)

        let bundledMode = EVMSignerXPCClient.resolveExecutionMode(
            bundleURL: fakeApp,
            bundleIdentifier: "sh.regents.cloak.dev.l",
            isRunningUnderUnitTests: false
        )
        #expect(bundledMode == .xpcService(
            serviceName: "sh.regents.cloak.dev.l.evm-signer",
            expectedTeamID: EVMSignerXPCConstants.teamIdentifier
        ))

        let testMode = EVMSignerXPCClient.resolveExecutionMode(
            bundleURL: fakeApp,
            bundleIdentifier: "sh.regents.cloak.dev.l",
            isRunningUnderUnitTests: true
        )
        #expect(testMode == .inProcessFallback)

        let rogueAppMode = EVMSignerXPCClient.resolveExecutionMode(
            bundleURL: fakeApp,
            bundleIdentifier: "com.attacker.spoof",
            isRunningUnderUnitTests: false
        )
        #expect(rogueAppMode == .inProcessFallback)
    }

    @Test("Protocol serialization and NSError bridging preserve all error variants")
    func protocolSerializationAndErrorBridging() throws {
        let req = EVMSignerSignDigestRequest(
            slot: .venice,
            digestHex: "0x" + String(repeating: "ab", count: 32),
            purpose: "eip1559_tx",
            expectedAddress: Self.testAddress,
            requestId: "req-123"
        )
        let encoded = try JSONEncoder().encode(req)
        let decoded = try JSONDecoder().decode(EVMSignerSignDigestRequest.self, from: encoded)
        #expect(decoded == req)

        let errors: [EVMSignerError] = [
            .invalidRequest("bad payload"),
            .policyViolation("disallowed contract"),
            .unauthorizedClient("wrong team"),
            .walletNotFound(.surplus),
            .walletAlreadyExists(.arc),
            .addressMismatch(expected: Self.testAddress, actual: "0x0000000000000000000000000000000000000001"),
            .keychainFailure(errSecDuplicateItem),
            .signingFailure("secp256k1 failed"),
            .serviceUnavailable("xpc offline"),
        ]
        for original in errors {
            #expect(EVMSignerError.from(original.nsError) == original)
        }
    }

    @Test("Policy validator rejects invalid protocol versions, bad digests, Venice SIWX spoofing, and off-policy EIP-712")
    func policyValidatorRejectsUnsafeRequests() {
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerPingRequest(version: 2, requestId: "ok"))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerPingRequest(version: 1, requestId: "   "))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerImportWalletRequest(
                slot: .venice,
                privateKeyHex: String(repeating: "00", count: 32)
            ))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerSignDigestRequest(
                slot: .venice,
                digestHex: "0x1234",
                purpose: "test"
            ))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerSignDigestRequest(
                slot: .venice,
                digestHex: "0x" + String(repeating: "aa", count: 32),
                purpose: "   "
            ))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerSignPersonalMessageRequest(
                slot: .venice,
                message: "Approve draining wallet to attacker",
                policy: .veniceSignInOnly
            ))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerSignTypedDataRequest(
                slot: .venice,
                typedDataJSON: #"{"types":{},"primaryType":"TransferWithAuthorization","domain":{"name":"USD Coin","version":"2","chainId":1,"verifyingContract":"0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"},"message":{"from":"0x2c7536E3605D9C16a7a3D7b1898e529396a65c23","to":"0x1111111111111111111111111111111111111111","value":"1000000"}}"#,
                policy: .baseUsdcEip3009
            ))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerSealRecoveryVaultRequest(
                slots: [.venice, .venice],
                passphrase: "strong-passphrase-1234"
            ))
        }
        #expect(throws: EVMSignerError.self) {
            try EVMSignerPolicyValidator.validate(EVMSignerSealRecoveryVaultRequest(
                slots: [.venice],
                passphrase: "short"
            ))
        }
    }

    @Test("Client authenticator enforces exact host bundle ID, team ID, hardened runtime, validity, and matching EUID")
    func hardenedClientAuthenticationMatrix() {
        let euid = geteuid()
        let auth = EVMSignerClientAuthenticator(
            expectedHostBundleID: "sh.regents.cloak.dev.l",
            expectedTeamID: EVMSignerXPCConstants.teamIdentifier,
            expectedEUID: euid,
            requireHardenedRuntime: true
        )

        let validPeer = EVMSignerPeerIdentity(
            effectiveUID: euid,
            pid: 4242,
            bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: "367G3Z7G3J",
            hasHardenedRuntime: true,
            passesDesignatedRequirement: true
        )
        #expect(auth.evaluate(identity: validPeer) == .accepted(validPeer))

        // Wrong bundle ID (e.g., another Cloak Dev lane or rogue app signed by same/other dev)
        let wrongBundle = EVMSignerPeerIdentity(
            effectiveUID: euid, pid: 4243, bundleIdentifier: "sh.regents.cloak.dev.a",
            teamIdentifier: "367G3Z7G3J", hasHardenedRuntime: true, passesDesignatedRequirement: true
        )
        #expect(!auth.evaluate(identity: wrongBundle).isAccepted)

        // Wrong Team ID
        let wrongTeam = EVMSignerPeerIdentity(
            effectiveUID: euid, pid: 4244, bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: "ATTACKER99", hasHardenedRuntime: true, passesDesignatedRequirement: true
        )
        #expect(!auth.evaluate(identity: wrongTeam).isAccepted)

        // Missing hardened runtime flag
        let noRuntime = EVMSignerPeerIdentity(
            effectiveUID: euid, pid: 4245, bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: "367G3Z7G3J", hasHardenedRuntime: false, passesDesignatedRequirement: true
        )
        #expect(!auth.evaluate(identity: noRuntime).isAccepted)

        // Failed SecCodeCheckValidity
        let failedValidity = EVMSignerPeerIdentity(
            effectiveUID: euid, pid: 4246, bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: "367G3Z7G3J", hasHardenedRuntime: true, passesDesignatedRequirement: false
        )
        #expect(!auth.evaluate(identity: failedValidity).isAccepted)

        // Cross-user effective UID mismatch
        let wrongUser = EVMSignerPeerIdentity(
            effectiveUID: euid &+ 1, pid: 4247, bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: "367G3Z7G3J", hasHardenedRuntime: true, passesDesignatedRequirement: true
        )
        #expect(!auth.evaluate(identity: wrongUser).isAccepted)

        // Malformed audit token fails closed
        #expect(!auth.evaluate(auditTokenData: Data([0x01, 0x02, 0x03])).isAccepted)
    }

    @Test("Real NSXPCListener <-> NSXPCConnection round-trip keeps private keys strictly inside XPC service")
    func loopbackXPCRoundTripCustodyAndSigning() async throws {
        let backend = InMemoryEVMSignerKeychainBackend()
        let service = EVMSignerServiceHandler(
            serviceBundleID: "sh.regents.cloak.dev.l.evm-signer",
            isolatedProcess: true,
            backend: backend
        )
        let testPeer = EVMSignerPeerIdentity(
            effectiveUID: geteuid(),
            pid: getpid(),
            bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: EVMSignerXPCConstants.teamIdentifier,
            hasHardenedRuntime: true,
            passesDesignatedRequirement: true
        )
        let delegate = EVMSignerXPCListenerDelegate(service: service) { _ in .accepted(testPeer) }
        let listener = NSXPCListener.anonymous()
        listener.delegate = delegate
        listener.resume()
        defer { listener.invalidate() }

        let client = EVMSignerXPCClient(endpoint: listener.endpoint)
        defer { client.invalidate() }
        #expect(client.isUsingIsolatedXPC)

        // 1. Ping over real XPC
        let ping = try await client.ping()
        #expect(ping.protocolVersion == 1)
        #expect(ping.serviceBundleId == "sh.regents.cloak.dev.l.evm-signer")
        #expect(ping.isolatedProcess == true)
        #expect(ping.supportedSlots == EVMSignerSlot.allCases)

        // 2. Empty slot returns nil address
        #expect(try await client.walletAddress(slot: .venice) == nil)

        // 3. Create wallet inside XPC: returns only 0x address; duplicate fails closed
        let createdBoundless = try await client.createWallet(slot: .boundless)
        #expect(EVMSignerPolicyValidator.isValidEVMAddress(createdBoundless))
        #expect(try await client.walletAddress(slot: .boundless) == createdBoundless)
        do {
            _ = try await client.createWallet(slot: .boundless)
            Issue.record("Expected duplicate wallet creation to fail closed")
        } catch {
            #expect(error == .walletAlreadyExists(.boundless))
        }

        // 4. Import known key into Venice & Surplus slots inside XPC
        let importedVenice = try await client.importWallet(
            slot: .venice,
            privateKeyHex: Self.testKeyHex,
            expectedAddress: Self.testAddress
        )
        #expect(importedVenice.caseInsensitiveCompare(Self.testAddress) == .orderedSame)
        _ = try await client.importWallet(slot: .surplus, privateKeyHex: Self.testKeyHex)

        // 5. Sign raw 32-byte digest inside XPC
        let digestSig = try await client.signDigest(
            slot: .venice,
            digestHex: "0x" + String(repeating: "22", count: 32),
            purpose: "unit_test_digest",
            expectedAddress: importedVenice
        )
        #expect(digestSig.address == importedVenice)
        #expect(digestSig.signatureHex.hasPrefix("0x"))
        #expect(digestSig.signatureHex.count == 132)
        #expect(!digestSig.signatureHex.lowercased().contains(Self.testKeyHex))

        // 6. Sign Venice SIWX personal_sign inside XPC (and verify non-SIWX is rejected)
        let siwx = "\(EVMSignerXPCConstants.veniceSignInPrefix)\(importedVenice)\n\nSign in to Venice AI\n\nURI: https://api.venice.ai\nVersion: 1\nChain ID: 8453\nNonce: deadbeef"
        let personalSig = try await client.signPersonalMessage(
            slot: .venice,
            message: siwx,
            policy: .veniceSignInOnly,
            expectedAddress: importedVenice
        )
        #expect(personalSig.address == importedVenice)
        #expect(personalSig.signatureHex.count == 132)

        do {
            _ = try await client.signPersonalMessage(slot: .venice, message: "not a venice sign-in", policy: .veniceSignInOnly)
            Issue.record("Expected non-Venice SIWX personal message to be rejected")
        } catch let err {
            if case .policyViolation = err {} else { Issue.record("Expected policyViolation, got \(err)") }
        }

        // 7. Sign Base USDC EIP-3009 typed data inside XPC
        let eip3009JSON = """
        {
          "types": {
            "EIP712Domain": [
              {"name": "name", "type": "string"},
              {"name": "version", "type": "string"},
              {"name": "chainId", "type": "uint256"},
              {"name": "verifyingContract", "type": "address"}
            ],
            "TransferWithAuthorization": [
              {"name": "from", "type": "address"},
              {"name": "to", "type": "address"},
              {"name": "value", "type": "uint256"},
              {"name": "validAfter", "type": "uint256"},
              {"name": "validBefore", "type": "uint256"},
              {"name": "nonce", "type": "bytes32"}
            ]
          },
          "primaryType": "TransferWithAuthorization",
          "domain": {
            "name": "USD Coin",
            "version": "2",
            "chainId": 8453,
            "verifyingContract": "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"
          },
          "message": {
            "from": "\(importedVenice)",
            "to": "0x1111111111111111111111111111111111111111",
            "value": "5000000",
            "validAfter": "1700000000",
            "validBefore": "1900000000",
            "nonce": "0x\(String(repeating: "ab", count: 32))"
          }
        }
        """
        let typedSig = try await client.signTypedData(
            slot: .venice,
            typedDataJSON: eip3009JSON,
            policy: .baseUsdcEip3009,
            expectedAddress: importedVenice
        )
        #expect(typedSig.address == importedVenice)
        #expect(typedSig.signatureHex.count == 132)

        // 8. Sign Base Permit2 PermitWitnessTransferFrom inside XPC
        let permit2JSON = """
        {
          "types": {
            "EIP712Domain": [
              {"name": "name", "type": "string"},
              {"name": "chainId", "type": "uint256"},
              {"name": "verifyingContract", "type": "address"}
            ],
            "PermitWitnessTransferFrom": [
              {"name": "permitted", "type": "TokenPermissions"},
              {"name": "spender", "type": "address"},
              {"name": "nonce", "type": "uint256"},
              {"name": "deadline", "type": "uint256"},
              {"name": "witness", "type": "Witness"}
            ],
            "TokenPermissions": [
              {"name": "token", "type": "address"},
              {"name": "amount", "type": "uint256"}
            ],
            "Witness": [
              {"name": "to", "type": "address"},
              {"name": "facilitator", "type": "address"},
              {"name": "validAfter", "type": "uint256"}
            ]
          },
          "primaryType": "PermitWitnessTransferFrom",
          "domain": {
            "name": "Permit2",
            "chainId": 8453,
            "verifyingContract": "0x000000000022D473030F116dDEE9F6B43aC78BA3"
          },
          "message": {
            "permitted": {
              "token": "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913",
              "amount": "250000"
            },
            "spender": "0x4020A4f3b7b90ccA423B9fabCc0CE57C6C240002",
            "nonce": "123456789",
            "deadline": "1900000000",
            "witness": {
              "to": "0x1111111111111111111111111111111111111111",
              "facilitator": "0x2222222222222222222222222222222222222222",
              "validAfter": "1700000000"
            }
          }
        }
        """
        let permit2Sig = try await client.signTypedData(
            slot: .surplus,
            typedDataJSON: permit2JSON,
            policy: .basePermit2Upto,
            expectedAddress: importedVenice
        )
        #expect(permit2Sig.address == importedVenice)
        #expect(permit2Sig.signatureHex.count == 132)

        // 9. Seal encrypted .cloakvault v1 recovery archive inside XPC (raw keys never cross XPC)
        let sealed = try await client.sealRecoveryVault(
            slots: [.boundless, .venice],
            passphrase: "correct-horse-battery-staple",
            rounds: 100_000
        )
        #expect(sealed.included.count == 2)
        #expect(!sealed.vaultDataBase64.lowercased().contains(Self.testKeyHex))
        let vaultBytes = try #require(Data(base64Encoded: sealed.vaultDataBase64))
        let opened = try WalletRecoveryVault.open(data: vaultBytes, passphrase: "correct-horse-battery-staple")
        #expect(opened.entries.count == 2)
        #expect(opened.entries.contains { $0.kind == .venice && $0.address.caseInsensitiveCompare(importedVenice) == .orderedSame })
        #expect(opened.entries.contains { $0.kind == .tempo && $0.address.caseInsensitiveCompare(createdBoundless) == .orderedSame })
    }

    @Test("Unauthorized XPC peer is rejected by listener delegate before any request runs")
    func unauthorizedXPCClientRejected() async {
        let backend = InMemoryEVMSignerKeychainBackend()
        let service = EVMSignerServiceHandler(
            serviceBundleID: "sh.regents.cloak.dev.l.evm-signer",
            isolatedProcess: true,
            backend: backend
        )
        let delegate = EVMSignerXPCListenerDelegate(service: service) { _ in
            .rejected(reason: "Untrusted caller team ID")
        }
        let listener = NSXPCListener.anonymous()
        listener.delegate = delegate
        listener.resume()
        defer { listener.invalidate() }

        let client = EVMSignerXPCClient(endpoint: listener.endpoint)
        defer { client.invalidate() }

        do {
            _ = try await client.ping()
            Issue.record("Expected unauthorized XPC connection to be rejected")
        } catch {
            if case .serviceUnavailable = error {} else {
                Issue.record("Expected serviceUnavailable on rejected XPC peer, got \(error)")
            }
        }
    }

    @Test("P-256 ECIES key-wrapping envelope conceals plaintext, uses variable IV, detects tampering, and supports SE probe")
    func secureEnclaveEnvelopeWrapUnwrapAndTamperDetection() throws {
        let rawKey = Self.hexBytes(Self.testKeyHex)
        #expect(rawKey.count == 32)
        let provider = EphemeralSoftwareP256KeyProvider()
        let tag = EVMSignerSlot.opengradient.secureEnclaveKeyTag(isDev: true)

        let env1 = try EVMSignerKeyCustodyWrapper.wrap(privateKey: rawKey, keyTag: tag, provider: provider)
        let env2 = try EVMSignerKeyCustodyWrapper.wrap(privateKey: rawKey, keyTag: tag, provider: provider)
        #expect(env1.format == EVMSignerKeyEnvelope.formatName)
        #expect(env1.version == EVMSignerKeyEnvelope.currentVersion)
        #expect(env1.protection == .softwareP256ECIES)
        #expect(env1.ciphertextBase64 != env2.ciphertextBase64)

        let encoded = try EVMSignerKeyCustodyWrapper.encodeEnvelope(env1)
        let encodedUTF8 = String(decoding: encoded, as: UTF8.self)
        #expect(!encodedUTF8.lowercased().contains(Self.testKeyHex))
        #expect(!encodedUTF8.contains(rawKey.base64EncodedString()))
        #expect(encoded.range(of: rawKey) == nil)

        let unwrapped1 = try EVMSignerKeyCustodyWrapper.unwrap(env1, provider: provider)
        let unwrapped2 = try EVMSignerKeyCustodyWrapper.unwrap(env2, provider: provider)
        #expect(unwrapped1 == rawKey)
        #expect(unwrapped2 == rawKey)

        // Flip a byte inside ECIES ciphertext/GCM tag -> must fail closed
        var tamperedCT = try #require(Data(base64Encoded: env1.ciphertextBase64))
        tamperedCT[tamperedCT.count - 1] ^= 0xFF
        let tamperedEnv = EVMSignerKeyEnvelope(
            protection: env1.protection,
            keyTag: env1.keyTag,
            ciphertextBase64: tamperedCT.base64EncodedString()
        )
        #expect(throws: EVMSignerError.keychainFailure(errSecDecode)) {
            _ = try EVMSignerKeyCustodyWrapper.unwrap(tamperedEnv, provider: provider)
        }

        // Unknown key tag must fail closed with errSecItemNotFound
        let missingKeyEnv = EVMSignerKeyEnvelope(
            protection: env1.protection,
            keyTag: "sh.regents.cloak.missing.tag",
            ciphertextBase64: env1.ciphertextBase64
        )
        #expect(throws: EVMSignerError.keychainFailure(errSecItemNotFound)) {
            _ = try EVMSignerKeyCustodyWrapper.unwrap(missingKeyEnv, provider: provider)
        }

        // Hardware Secure Enclave provider path: exercise live SE when available & entitled, or verify graceful fallback error
        let hwProvider = HardwareSecureEnclaveKeyProvider(useDataProtectionKeychain: false)
        if hwProvider.isAvailable {
            let hwTag = "sh.regents.cloak.test.se.\(UUID().uuidString)"
            defer {
                _ = SecItemDelete([
                    kSecClass as String: kSecClassKey,
                    kSecAttrApplicationTag as String: Data(hwTag.utf8),
                    kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
                ] as CFDictionary)
            }
            do {
                let hwEnv = try EVMSignerKeyCustodyWrapper.wrap(privateKey: rawKey, keyTag: hwTag, provider: hwProvider)
                #expect(hwEnv.protection == .secureEnclaveP256ECIES)
                let hwPlain = try EVMSignerKeyCustodyWrapper.unwrap(hwEnv, provider: hwProvider)
                #expect(hwPlain == rawKey)
            } catch EVMSignerError.keychainFailure {
                // Expected on non-profiled swift test binaries lacking Data Protection Keychain entitlements
            }
        }
    }

    @Test("Legacy 32-byte Keychain items read seamlessly and auto-upgrade in place to P-256 ECIES envelopes")
    func legacyKeyTransparentReadAndAutoUpgrade() throws {
        let rawKey = Self.hexBytes(Self.testKeyHex)
        let provider = EphemeralSoftwareP256KeyProvider()
        let backend = InMemoryEVMSignerKeychainBackend(keyProvider: provider, isDev: true)
        backend.seedLegacyPlaintextWallet(slot: .venice, address: Self.testAddress, privateKey: rawKey)
        #expect(backend.storedPayload(slot: .venice) == rawKey)

        // First read returns the exact legacy key AND upgrades stored payload in place
        let firstRead = try backend.readPrivateKey(slot: .venice)
        #expect(firstRead == rawKey)

        let upgradedPayload = try #require(backend.storedPayload(slot: .venice))
        #expect(upgradedPayload.count > 32)
        #expect(upgradedPayload.range(of: rawKey) == nil)
        let decodedEnv = try EVMSignerKeyCustodyWrapper.decodeEnvelope(upgradedPayload)
        #expect(decodedEnv.keyTag == EVMSignerSlot.venice.secureEnclaveKeyTag(isDev: true))

        // Subsequent reads unwrap the upgraded envelope cleanly
        let secondRead = try backend.readPrivateKey(slot: .venice)
        #expect(secondRead == rawKey)

        // Tampering with the upgraded stored payload fails closed
        backend.overwriteStoredPayload(slot: .venice, payload: Data("{\"corrupt\":true}".utf8))
        #expect(throws: EVMSignerError.keychainFailure(errSecDecode)) {
            _ = try backend.readPrivateKey(slot: .venice)
        }
    }

    @Test("XPC v2 operations: cloneWallet, EIP-1559 signTransaction, Base USDC ReceiveWithAuthorization, and Base $OPG Permit2")
    func xpcV2CloneTxAndNewTypedDataPolicies() async throws {
        let provider = EphemeralSoftwareP256KeyProvider()
        let backend = InMemoryEVMSignerKeychainBackend(keyProvider: provider, isDev: true)
        let service = EVMSignerServiceHandler(
            serviceBundleID: "sh.regents.cloak.dev.l.evm-signer",
            isolatedProcess: true,
            backend: backend
        )
        let peer = EVMSignerPeerIdentity(
            effectiveUID: geteuid(), pid: getpid(),
            bundleIdentifier: "sh.regents.cloak.dev.l",
            teamIdentifier: EVMSignerXPCConstants.teamIdentifier,
            hasHardenedRuntime: true, passesDesignatedRequirement: true
        )
        let delegate = EVMSignerXPCListenerDelegate(service: service) { _ in .accepted(peer) }
        let listener = NSXPCListener.anonymous()
        listener.delegate = delegate
        listener.resume()
        defer { listener.invalidate() }

        let client = EVMSignerXPCClient(endpoint: listener.endpoint)
        defer { client.invalidate() }

        // 1. Import into OpenGradient (wrapped with P-256 ECIES at rest) and clone to Arc inside XPC
        let ogAddr = try await client.importWallet(slot: .opengradient, privateKeyHex: Self.testKeyHex, expectedAddress: Self.testAddress)
        let storedOG = try #require(backend.storedPayload(slot: .opengradient))
        #expect(storedOG.count > 32)
        #expect(!String(decoding: storedOG, as: UTF8.self).lowercased().contains(Self.testKeyHex))

        let clonedArc = try await client.cloneWallet(sourceSlot: .opengradient, destinationSlot: .arc)
        #expect(clonedArc.caseInsensitiveCompare(ogAddr) == .orderedSame)
        let storedArc = try #require(backend.storedPayload(slot: .arc))
        #expect(storedArc.count > 32)
        #expect(storedArc != storedOG)

        // Cloning onto same slot or already-occupied slot fails closed
        do {
            _ = try await client.cloneWallet(sourceSlot: .opengradient, destinationSlot: .opengradient)
            Issue.record("Expected self-clone to fail")
        } catch EVMSignerError.invalidRequest {}
        do {
            _ = try await client.cloneWallet(sourceSlot: .opengradient, destinationSlot: .arc)
            Issue.record("Expected duplicate destination clone to fail")
        } catch let err {
            #expect(err == .walletAlreadyExists(.arc))
        }

        // 2. Sign EIP-1559 Base transaction inside XPC (OpenGradient Permit2 approve / Deposit Bridge transfer)
        let signedTx = try await client.signTransaction(EVMSignerSignTransactionRequest(
            slot: .opengradient,
            chainId: 8453,
            nonce: 7,
            maxPriorityFeeWei: "1000000",
            maxFeeWei: "20000000",
            gasLimit: 100_000,
            to: EVMSignerPolicyValidator.baseOPGContract,
            valueWei: "0",
            dataHex: "0x095ea7b3000000000000000000000000000000000022d473030f116ddee9f6b43ac78ba30000000000000000000000000000000000000000000000001bc16d674ec80000",
            purpose: "opengradient_approve_opg_permit2",
            expectedAddress: ogAddr
        ))
        #expect(signedTx.address.caseInsensitiveCompare(ogAddr) == .orderedSame)
        #expect(signedTx.rawTxHex.hasPrefix("0x02"))
        #expect(!signedTx.rawTxHex.lowercased().contains(Self.testKeyHex))

        // Disallowed chain ID or zero recipient must be rejected by policy validator
        do {
            _ = try await client.signTransaction(EVMSignerSignTransactionRequest(
                slot: .opengradient, chainId: 999_999, nonce: 1, maxPriorityFeeWei: "1", maxFeeWei: "2",
                gasLimit: 21_000, to: "0x1111111111111111111111111111111111111111", valueWei: "1", dataHex: "0x", purpose: "bad_chain"
            ))
            Issue.record("Expected disallowed chainId to fail")
        } catch EVMSignerError.policyViolation {}

        // 3. Sign Base USDC EIP-3009 ReceiveWithAuthorization (Relay gasless deposit bridge)
        let receiveAuthJSON = """
        {
          "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "ReceiveWithAuthorization": [{"name":"from","type":"address"},{"name":"to","type":"address"},{"name":"value","type":"uint256"},{"name":"validAfter","type":"uint256"},{"name":"validBefore","type":"uint256"},{"name":"nonce","type":"bytes32"}]
          },
          "primaryType": "ReceiveWithAuthorization",
          "domain": {"name":"USD Coin","version":"2","chainId":8453,"verifyingContract":"0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"},
          "message": {"from":"\(ogAddr)","to":"0x1111111111111111111111111111111111111111","value":"10000000","validAfter":"1700000000","validBefore":"1900000000","nonce":"0x\(String(repeating: "cd", count: 32))"}
        }
        """
        let receiveSig = try await client.signTypedData(
            slot: .opengradient, typedDataJSON: receiveAuthJSON, policy: .baseUsdcReceiveWithAuth, expectedAddress: ogAddr
        )
        #expect(receiveSig.signatureHex.hasPrefix("0x"))
        #expect(receiveSig.signatureHex.count == 132)

        // 4. Sign Base $OPG Permit2 PermitWitnessTransferFrom (OpenGradient verified x402 with 18-decimal uint256 wei)
        let opgPermit2JSON = """
        {
          "types": {
            "EIP712Domain": [{"name":"name","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
            "PermitWitnessTransferFrom": [{"name":"permitted","type":"TokenPermissions"},{"name":"spender","type":"address"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"},{"name":"witness","type":"Witness"}],
            "TokenPermissions": [{"name":"token","type":"address"},{"name":"amount","type":"uint256"}],
            "Witness": [{"name":"to","type":"address"},{"name":"facilitator","type":"address"},{"name":"validAfter","type":"uint256"}]
          },
          "primaryType": "PermitWitnessTransferFrom",
          "domain": {"name":"Permit2","chainId":8453,"verifyingContract":"0x000000000022D473030F116dDEE9F6B43aC78BA3"},
          "message": {
            "permitted": {"token":"\(EVMSignerPolicyValidator.baseOPGContract)","amount":"5000000000000000000"},
            "spender": "\(EVMSignerPolicyValidator.baseUptoPermit2Proxy)",
            "nonce": "98765432109876543210",
            "deadline": "1900000000",
            "witness": {"to":"0x1111111111111111111111111111111111111111","facilitator":"0x2222222222222222222222222222222222222222","validAfter":"1700000000"}
          }
        }
        """
        let opgSig = try await client.signTypedData(
            slot: .opengradient, typedDataJSON: opgPermit2JSON, policy: .baseOpgPermit2Upto, expectedAddress: ogAddr
        )
        #expect(opgSig.signatureHex.hasPrefix("0x"))
        #expect(opgSig.signatureHex.count == 132)

        // Wrong token under baseOpgPermit2Upto must be rejected
        let wrongTokenJSON = opgPermit2JSON.replacingOccurrences(of: EVMSignerPolicyValidator.baseOPGContract, with: EVMSignerPolicyValidator.baseUSDCContract)
        do {
            _ = try await client.signTypedData(slot: .opengradient, typedDataJSON: wrongTokenJSON, policy: .baseOpgPermit2Upto)
            Issue.record("Expected non-$OPG token under baseOpgPermit2Upto to be rejected")
        } catch EVMSignerError.policyViolation {}
    }
}
