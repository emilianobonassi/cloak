import CloakControl
import CloakFFI
import CryptoKit
import Darwin
import Foundation
import Security

/// Bridge to Rust `colony_crypto.*` FFI operations (secp256k1 + Keccak-256 + EIP-191/EIP-712).
public protocol ColonyCryptoClient: Sendable {
    func generateWorkerKey() throws -> (privateKeyHex: String, address: String)
    func addressFromPrivateKey(_ privateKeyHex: String) throws -> String
    func keccak256Hex(_ data: Data) throws -> String
    func personalSignUTF8(privateKeyHex: String, message: String) throws -> String
    func verifyBuyerBinding(
        workers: [String], channelHex: String, exp: UInt64, ciphertext: Data, sigHex: String, claimedBuyer: String
    ) throws -> (valid: Bool, bindingHex: String?)
    func verifySpendingAuth(
        channelHex: String, cumulativeAmount: String, metadataHex: String, signatureHex: String,
        buyer: String, worker: String, deposit: UInt64, chainId: UInt64, channelsAddress: String
    ) throws -> (attributed: UInt64, cumulative: UInt64)
    func signPayoutAuth(
        privateKeyHex: String, chainId: UInt64, pool: String, worker: String, payout: String, nonce: UInt64, deadline: UInt64
    ) throws -> ColonyPayoutLink
}

public struct LiveColonyCryptoClient: ColonyCryptoClient {
    public init() {}

    public func generateWorkerKey() throws -> (privateKeyHex: String, address: String) {
        struct Out: Decodable { let privateKeyHex, address: String }
        let out: Out = try CloakFFI.invoke("colony_crypto.generate_key")
        return (out.privateKeyHex, out.address)
    }

    public func addressFromPrivateKey(_ privateKeyHex: String) throws -> String {
        struct In: Encodable { let privateKeyHex: String }
        struct Out: Decodable { let address: String }
        let out: Out = try CloakFFI.invoke("colony_crypto.address_from_key", params: In(privateKeyHex: privateKeyHex))
        return out.address
    }

    public func keccak256Hex(_ data: Data) throws -> String {
        struct In: Encodable { let dataBase64: String }
        struct Out: Decodable { let hashHex: String }
        let out: Out = try CloakFFI.invoke("colony_crypto.keccak256", params: In(dataBase64: data.base64EncodedString()))
        return out.hashHex
    }

    public func personalSignUTF8(privateKeyHex: String, message: String) throws -> String {
        struct In: Encodable { let privateKeyHex, message: String }
        struct Out: Decodable { let signatureHex: String }
        let out: Out = try CloakFFI.invoke("colony_crypto.personal_sign", params: In(privateKeyHex: privateKeyHex, message: message))
        return out.signatureHex
    }

    public func verifyBuyerBinding(
        workers: [String], channelHex: String, exp: UInt64, ciphertext: Data, sigHex: String, claimedBuyer: String
    ) throws -> (valid: Bool, bindingHex: String?) {
        struct In: Encodable {
            let workers: [String]
            let channelHex: String
            let exp: UInt64
            let ciphertextBase64, sigHex, claimedBuyer: String
        }
        struct Out: Decodable {
            let valid: Bool
            let bindingHex: String?
        }
        let out: Out = try CloakFFI.invoke("colony_crypto.verify_buyer_binding", params: In(
            workers: workers, channelHex: channelHex, exp: exp,
            ciphertextBase64: ciphertext.base64EncodedString(), sigHex: sigHex, claimedBuyer: claimedBuyer
        ))
        return (out.valid, out.bindingHex)
    }

    public func verifySpendingAuth(
        channelHex: String, cumulativeAmount: String, metadataHex: String, signatureHex: String,
        buyer: String, worker: String, deposit: UInt64, chainId: UInt64, channelsAddress: String
    ) throws -> (attributed: UInt64, cumulative: UInt64) {
        struct In: Encodable {
            let channelHex, cumulativeAmount, metadataHex, signatureHex, buyer, worker: String
            let deposit, chainId: UInt64
            let channelsAddress: String
        }
        struct Out: Decodable { let attributed, cumulative: UInt64 }
        let out: Out = try CloakFFI.invoke("colony_crypto.verify_spending_auth", params: In(
            channelHex: channelHex, cumulativeAmount: cumulativeAmount, metadataHex: metadataHex,
            signatureHex: signatureHex, buyer: buyer, worker: worker, deposit: deposit,
            chainId: chainId, channelsAddress: channelsAddress
        ))
        return (out.attributed, out.cumulative)
    }

    public func signPayoutAuth(
        privateKeyHex: String, chainId: UInt64, pool: String, worker: String, payout: String, nonce: UInt64, deadline: UInt64
    ) throws -> ColonyPayoutLink {
        struct In: Encodable {
            let privateKeyHex: String
            let chainId: UInt64
            let pool, worker, payout: String
            let nonce, deadline: UInt64
        }
        struct Payload: Decodable {
            let chainId: UInt64
            let pool, worker, payout: String
            let deadline: UInt64
            let signature: String
        }
        struct Out: Decodable {
            let code: String
            let payload: Payload
        }
        let out: Out = try CloakFFI.invoke("colony_crypto.sign_payout_auth", params: In(
            privateKeyHex: privateKeyHex, chainId: chainId, pool: pool, worker: worker,
            payout: payout, nonce: nonce, deadline: deadline
        ))
        return ColonyPayoutLink(
            chainId: out.payload.chainId, pool: out.payload.pool, worker: out.payload.worker,
            payout: out.payload.payout, deadline: out.payload.deadline, signature: out.payload.signature, code: out.code
        )
    }
}

public protocol ColonyDecryptionKey: Sendable {
    var publicKey: P256.KeyAgreement.PublicKey { get }
    func sharedSecretFromKeyAgreement(with publicKeyShare: P256.KeyAgreement.PublicKey) throws -> SharedSecret
}

extension P256.KeyAgreement.PrivateKey: ColonyDecryptionKey {}
extension SecureEnclave.P256.KeyAgreement.PrivateKey: ColonyDecryptionKey {}

public struct ColonyAttestationSigner: Sendable {
    public let publicKey: P256.Signing.PublicKey
    private let signer: @Sendable (Data) throws -> P256.Signing.ECDSASignature

    public init(_ key: SecureEnclave.P256.Signing.PrivateKey) {
        publicKey = key.publicKey
        signer = { try key.signature(for: $0) }
    }

    public init(_ key: P256.Signing.PrivateKey) {
        publicKey = key.publicKey
        signer = { try key.signature(for: $0) }
    }

    public func sign(_ data: Data) throws -> P256.Signing.ECDSASignature { try signer(data) }
}

/// Persistent worker identity (Ethereum key + P-256 encryption & attestation keys).
/// Never silently overwrites a locked or unreadable Keychain identity.
public struct ColonyWorkerKeys: Sendable {
    public enum KeyError: Error, LocalizedError {
        case keychainUnavailable(OSStatus)
        case corruptKeyMaterial

        public var errorDescription: String? {
            switch self {
            case .keychainUnavailable(let s):
                "Could not read the Colony worker key from Keychain (status \(s)). Unlock your Keychain and retry."
            case .corruptKeyMaterial: "Stored Colony worker key is unreadable. Cloak will not overwrite it automatically."
            }
        }
    }

    public let privateKeyHex: String
    public let address: String
    public let encryption: any ColonyDecryptionKey
    public let attestation: ColonyAttestationSigner
    public let appBound: Bool

    public var encryptionKeyHex: String { encryption.publicKey.x963Representation.colonyHex }
    public var attestationKeyHex: String { attestation.publicKey.x963Representation.colonyHex }

    public static func loadOrCreate(
        signed: Bool,
        crypto: any ColonyCryptoClient = LiveColonyCryptoClient()
    ) throws -> ColonyWorkerKeys {
        let service = KeychainStore.service("sh.regents.cloak.colony.worker")
        let ethQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: "ethereum-identity",
        ]
        let existing = KeychainStore.readData(matching: ethQuery, migrationLabel: "Cloak Antseed Colony Worker Key")
        let privHex: String
        let addr: String
        if existing.status == errSecSuccess, let data = existing.data {
            guard let text = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  let derived = try? crypto.addressFromPrivateKey(text) else {
                throw KeyError.corruptKeyMaterial
            }
            privHex = text
            addr = derived
        } else if existing.status == errSecItemNotFound {
            let generated = try crypto.generateWorkerKey()
            let saved = KeychainStore.addUnique(
                base: ethQuery,
                label: "Cloak Antseed Colony Worker Key",
                data: Data(generated.privateKeyHex.utf8)
            )
            guard saved == errSecSuccess else { throw KeyError.keychainUnavailable(saved) }
            privHex = generated.privateKeyHex
            addr = generated.address
        } else {
            throw KeyError.keychainUnavailable(existing.status)
        }

        // Secure Enclave keys when signed + SE available; software P-256 otherwise.
        if signed && SecureEnclave.isAvailable {
            let encKey = try loadOrCreateSEAgreement(service: service, account: "e2e-p256")
            let attKey = try loadOrCreateSESigning(service: service, account: "attest-p256")
            return ColonyWorkerKeys(
                privateKeyHex: privHex,
                address: addr,
                encryption: encKey,
                attestation: ColonyAttestationSigner(attKey),
                appBound: true
            )
        }
        return ColonyWorkerKeys(
            privateKeyHex: privHex,
            address: addr,
            encryption: P256.KeyAgreement.PrivateKey(),
            attestation: ColonyAttestationSigner(P256.Signing.PrivateKey()),
            appBound: false
        )
    }

    public static func ephemeral(
        privateKeyHex: String? = nil,
        encryption: any ColonyDecryptionKey = P256.KeyAgreement.PrivateKey(),
        attestation: ColonyAttestationSigner = ColonyAttestationSigner(P256.Signing.PrivateKey()),
        crypto: any ColonyCryptoClient = LiveColonyCryptoClient()
    ) throws -> ColonyWorkerKeys {
        let (priv, addr): (String, String)
        if let privateKeyHex {
            priv = privateKeyHex
            addr = try crypto.addressFromPrivateKey(privateKeyHex)
        } else {
            (priv, addr) = try crypto.generateWorkerKey()
        }
        return ColonyWorkerKeys(privateKeyHex: priv, address: addr, encryption: encryption, attestation: attestation, appBound: false)
    }

    private static func loadOrCreateSEAgreement(service: String, account: String) throws -> SecureEnclave.P256.KeyAgreement.PrivateKey {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let read = KeychainStore.readData(matching: q)
        if read.status == errSecSuccess, let blob = read.data {
            guard let key = try? SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: blob) else {
                throw KeyError.corruptKeyMaterial
            }
            return key
        }
        guard read.status == errSecItemNotFound else { throw KeyError.keychainUnavailable(read.status) }
        let fresh = try SecureEnclave.P256.KeyAgreement.PrivateKey()
        let saved = KeychainStore.addUnique(base: q, label: "Cloak Colony E2EE Key", data: fresh.dataRepresentation)
        guard saved == errSecSuccess else { throw KeyError.keychainUnavailable(saved) }
        return fresh
    }

    private static func loadOrCreateSESigning(service: String, account: String) throws -> SecureEnclave.P256.Signing.PrivateKey {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let read = KeychainStore.readData(matching: q)
        if read.status == errSecSuccess, let blob = read.data {
            guard let key = try? SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob) else {
                throw KeyError.corruptKeyMaterial
            }
            return key
        }
        guard read.status == errSecItemNotFound else { throw KeyError.keychainUnavailable(read.status) }
        let fresh = try SecureEnclave.P256.Signing.PrivateKey()
        let saved = KeychainStore.addUnique(base: q, label: "Cloak Colony Attestation Key", data: fresh.dataRepresentation)
        guard saved == errSecSuccess else { throw KeyError.keychainUnavailable(saved) }
        return fresh
    }
}

/// Antseed Colony E2EE v3 protocol (byte-compatible with `@antseed/node/worker-e2e`).
public enum ColonyE2E {
    public static let domain = "antseed-worker-e2e/v3"
    public static let routeMethod = "POST"
    public static let routePath = "/v1/chat/completions"
    public static let maxRecipients = 3
    public static let maxBufferedAnswerBytes = 15 * 1024 * 1024
    public static let maxChunkBytes = 4 * 1024 * 1024
    private static let gcmTagBytes = 16

    public enum Failure: Error, LocalizedError, Equatable {
        case notEncrypted, unsupportedVersion, wrongWorker, malformed, modelMismatch

        public var errorDescription: String? {
            switch self {
            case .notEncrypted: "Unencrypted request refused: this worker only serves end-to-end encrypted requests"
            case .unsupportedVersion: "Unsupported E2E envelope version"
            case .wrongWorker: "Request is encrypted for another worker"
            case .malformed: "Malformed E2E request envelope"
            case .modelMismatch: "Request model does not match the encrypted body"
            }
        }
    }

    public struct PaymentProof: Equatable, Sendable {
        public let cumulativeAmount: String
        public let metadataHex: String
        public let signatureHex: String

        public static func parse(_ value: Any?) -> PaymentProof? {
            guard let f = value as? [String: Any],
                  let amount = f["cumulativeAmount"] as? String, !amount.isEmpty,
                  let meta = f["metadata"] as? String, meta.hasPrefix("0x"),
                  let sig = f["signature"] as? String, sig.hasPrefix("0x") else { return nil }
            return PaymentProof(cumulativeAmount: amount, metadataHex: meta, signatureHex: sig)
        }
    }

    public struct SealedRequest: Sendable {
        public let workerAddress: String
        public let model: String
        public let recipients: [String]
        public let buyer: String?
        public let channel: String?
        public let expires: UInt64?
        public let bindingHex: String?
        public let payment: PaymentProof?
        public let bodyBytes: Int
        fileprivate let ephemeralPublicKey: P256.KeyAgreement.PublicKey
        fileprivate let wrappedKey: Data
        fileprivate let ciphertext: Data
    }

    public struct OpenedRequest: Sendable {
        public let model: String
        public let body: Data
        public let sealer: ColonyResponseSealer
        public let recipients: [String]
        public let buyer: String?
        public let channel: String?
        public let expires: UInt64?
        public let bindingHex: String?
        public let payment: PaymentProof?
    }

    public static func workerAuthMessage(pool: String, nonce: String) -> String {
        "antseed-colony-pool/v1\npool:\(pool)\nnonce:\(nonce)"
    }

    public static func keyCertificateMessage(pool: String, keyHex: String, expires: Int, attestationKeyHex: String) -> String {
        [
            "antseed-worker-key/v2",
            "pool:\(pool.lowercased())",
            "key:\(keyHex.lowercased())",
            "expires:\(expires)",
            "attestation-key:\(attestationKeyHex.lowercased())",
        ].joined(separator: "\n")
    }

    public static func isSealed(_ body: Data) -> Bool {
        guard let outer = try? JSONSerialization.jsonObject(with: body) as? [String: Any] else { return false }
        return outer["antseed_e2e"] is [String: Any]
    }

    /// Reads the cleartext envelope and verifies the buyer's EIP-191 binding before decrypting anything.
    public static func inspectRequest(
        _ body: Data,
        workerAddress: String,
        crypto: any ColonyCryptoClient = LiveColonyCryptoClient()
    ) throws -> SealedRequest {
        guard let outer = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
              let envelope = outer["antseed_e2e"] as? [String: Any] else { throw Failure.notEncrypted }
        guard envelope["v"] as? Int == 3 else { throw Failure.unsupportedVersion }
        guard let model = outer["model"] as? String, !model.isEmpty,
              let entries = envelope["recipients"] as? [[String: Any]], (1...maxRecipients).contains(entries.count),
              let ctB64 = envelope["ct"] as? String, let ct = Data(base64Encoded: ctB64), ct.count >= gcmTagBytes else {
            throw Failure.malformed
        }

        var recipients: [String] = []
        var seen = Set<String>()
        var mine: (epk: P256.KeyAgreement.PublicKey, wk: Data)?
        for entry in entries {
            guard let worker = entry["worker"] as? String, worker.wholeMatch(of: /0x[0-9a-fA-F]{40}/) != nil,
                  seen.insert(worker.lowercased()).inserted else { throw Failure.malformed }
            recipients.append(worker)
            if worker.lowercased() == workerAddress.lowercased() {
                guard let epkB64 = entry["epk"] as? String, let epkData = Data(base64Encoded: epkB64),
                      let epk = try? P256.KeyAgreement.PublicKey(x963Representation: epkData),
                      let wkB64 = entry["wk"] as? String, let wk = Data(base64Encoded: wkB64), wk.count == 32 + gcmTagBytes else {
                    throw Failure.malformed
                }
                mine = (epk, wk)
            }
        }
        guard let mine else { throw Failure.wrongWorker }

        var buyer: String?
        var channel: String?
        var expires: UInt64?
        var bindingHex: String?
        if let claimedBuyer = envelope["buyer"] as? String,
           let ch = envelope["channel"] as? String,
           let expNum = envelope["exp"] as? NSNumber, CFGetTypeID(expNum) != CFBooleanGetTypeID(),
           let exp = UInt64(exactly: expNum),
           let sig = envelope["sig"] as? String {
            if let verified = try? crypto.verifyBuyerBinding(
                workers: recipients, channelHex: ch, exp: exp, ciphertext: ct, sigHex: sig, claimedBuyer: claimedBuyer
            ), verified.valid {
                buyer = claimedBuyer
                channel = ch
                expires = exp
                bindingHex = verified.bindingHex
            }
        }

        return SealedRequest(
            workerAddress: workerAddress,
            model: model,
            recipients: recipients,
            buyer: buyer,
            channel: channel,
            expires: expires,
            bindingHex: bindingHex,
            payment: PaymentProof.parse(envelope["pay"]),
            bodyBytes: ct.count - gcmTagBytes,
            ephemeralPublicKey: mine.epk,
            wrappedKey: mine.wk,
            ciphertext: ct
        )
    }

    public static func decrypt(_ sealed: SealedRequest, key: any ColonyDecryptionKey) throws -> OpenedRequest {
        let shared = try key.sharedSecretFromKeyAgreement(with: sealed.ephemeralPublicKey)
        let salt = sealed.ephemeralPublicKey.x963Representation + key.publicKey.x963Representation
        let derived = shared.hkdfDerivedSymmetricKey(
            using: SHA256.self, salt: salt, sharedInfo: Data(domain.utf8), outputByteCount: 64
        ).withUnsafeBytes { Data($0) }
        let wrapKey = SymmetricKey(data: derived.prefix(32))
        let responseKey = SymmetricKey(data: derived.suffix(32))

        let workerList = sealed.recipients.map { $0.lowercased() }.joined(separator: ",")
        let wrapAAD = Data("\(domain)|wrap|\(workerList)|\(sealed.model)".utf8)
        let reqAAD = Data("\(domain)|req|\(routeMethod) \(routePath)|\(workerList)|\(sealed.model)".utf8)
        let contentKeyBytes = try openGCM(wrapKey, seq: 0, aad: wrapAAD, sealed.wrappedKey)
        let plaintext = try openGCM(SymmetricKey(data: contentKeyBytes), seq: 0, aad: reqAAD, sealed.ciphertext)

        guard let inner = try? JSONSerialization.jsonObject(with: plaintext) as? [String: Any],
              inner["model"] as? String == sealed.model else {
            throw Failure.modelMismatch
        }
        return OpenedRequest(
            model: sealed.model,
            body: plaintext,
            sealer: ColonyResponseSealer(key: responseKey, worker: sealed.workerAddress),
            recipients: sealed.recipients,
            buyer: sealed.buyer,
            channel: sealed.channel,
            expires: sealed.expires,
            bindingHex: sealed.bindingHex,
            payment: sealed.payment
        )
    }

    public static func openRequest(
        _ body: Data, workerAddress: String, key: any ColonyDecryptionKey,
        crypto: any ColonyCryptoClient = LiveColonyCryptoClient()
    ) throws -> OpenedRequest {
        try decrypt(try inspectRequest(body, workerAddress: workerAddress, crypto: crypto), key: key)
    }

    public static func nonce(seq: UInt64) throws -> AES.GCM.Nonce {
        var bytes = Data(count: 12)
        withUnsafeBytes(of: seq.bigEndian) { bytes.replaceSubrange(4..<12, with: $0) }
        return try AES.GCM.Nonce(data: bytes)
    }

    public static func responseAAD(status: Int, _ seq: UInt64, end: Bool) -> Data {
        Data("\(domain)|resp|\(status)|\(seq)\(end ? "|end" : "")".utf8)
    }

    public static func sealGCM(_ key: SymmetricKey, seq: UInt64, aad: Data, _ plaintext: Data) throws -> Data {
        let box = try AES.GCM.seal(plaintext, using: key, nonce: nonce(seq: seq), authenticating: aad)
        return box.ciphertext + box.tag
    }

    public static func openGCM(_ key: SymmetricKey, seq: UInt64, aad: Data, _ combined: Data) throws -> Data {
        guard combined.count >= gcmTagBytes else { throw Failure.malformed }
        let ct = combined.prefix(combined.count - gcmTagBytes)
        let tag = combined.suffix(gcmTagBytes)
        let box = try AES.GCM.SealedBox(nonce: nonce(seq: seq), ciphertext: ct, tag: tag)
        do { return try AES.GCM.open(box, using: key, authenticating: aad) } catch { throw Failure.malformed }
    }

    /// Splits a sealed response payload into bounded `response-chunk` frames (`<= 4 MiB` each).
    public static func chunkFrames(_ sealed: Data, id: String, maxChunkBytes: Int = maxChunkBytes) -> [[String: Any]] {
        stride(from: 0, to: sealed.count, by: maxChunkBytes).map { at in
            let start = sealed.startIndex + at
            let piece = sealed[start..<min(start + maxChunkBytes, sealed.endIndex)]
            return ["t": "response-chunk", "id": id, "data": piece.base64EncodedString()]
        }
    }
}

/// Seals a worker's buffered JSON or SSE streaming response for the buyer (E2EE v3).
public final class ColonyResponseSealer: @unchecked Sendable {
    private let key: SymmetricKey
    private let salt: Data
    private let worker: String
    private var seq: UInt64 = 0

    public init(key base: SymmetricKey, worker: String, salt: Data? = nil) {
        let chosenSalt = salt ?? Data((0..<16).map { _ in UInt8.random(in: 0...255) })
        self.salt = chosenSalt
        self.worker = worker
        self.key = Self.responseKey(base: base, salt: chosenSalt)
    }

    public static func responseKey(base: SymmetricKey, salt: Data) -> SymmetricKey {
        HKDF<SHA256>.deriveKey(
            inputKeyMaterial: base,
            salt: salt,
            info: Data("\(ColonyE2E.domain)|resp-key".utf8),
            outputByteCount: 32
        )
    }

    public func sealBody(_ plaintext: Data, status: Int, usage: [String: Any]?) throws -> Data {
        let ct = try ColonyE2E.sealGCM(key, seq: 0, aad: ColonyE2E.responseAAD(status: status, 0, end: true), plaintext)
        var body: [String: Any] = [
            "antseed_e2e": [
                "v": 3,
                "ct": ct.base64EncodedString(),
                "salt": salt.base64EncodedString(),
                "worker": worker,
            ]
        ]
        if let usage { body["usage"] = usage }
        return try JSONSerialization.data(withJSONObject: body)
    }

    public func sealEvent(_ event: String, status: Int, usage: [String: Any]? = nil) throws -> Data {
        let current = seq
        seq += 1
        let ct = try ColonyE2E.sealGCM(key, seq: current, aad: ColonyE2E.responseAAD(status: status, current, end: false), Data(event.utf8))
        var envelope: [String: Any] = ["v": 3, "seq": current, "ct": ct.base64EncodedString()]
        if current == 0 {
            envelope["salt"] = salt.base64EncodedString()
            envelope["worker"] = worker
        }
        var record: [String: Any] = ["antseed_e2e": envelope]
        if let usage { record["usage"] = usage }
        let json = try JSONSerialization.data(withJSONObject: record)
        return Data("data: ".utf8) + json + Data("\n\n".utf8)
    }

    public func finish(status: Int) throws -> Data {
        let current = seq
        seq += 1
        let ct = try ColonyE2E.sealGCM(key, seq: current, aad: ColonyE2E.responseAAD(status: status, current, end: true), Data())
        var envelope: [String: Any] = ["v": 3, "seq": current, "end": true, "ct": ct.base64EncodedString()]
        if current == 0 {
            envelope["salt"] = salt.base64EncodedString()
            envelope["worker"] = worker
        }
        let json = try JSONSerialization.data(withJSONObject: ["antseed_e2e": envelope])
        return Data("data: ".utf8) + json + Data("\n\n".utf8)
    }
}

/// Genuine macOS `WorkerAttestation` v1 (omitting hardware serial/UDID by default).
public enum ColonyAttestation {
    public static func inspectProtection(keyAppBound: Bool, engineConfidential: Bool = false) -> ColonyProtectionStatus {
        let id = codeIdentity()
        let sip = sipEnabled()
        let dbgDenied = id.teamId != nil && !debuggerAttached()
        return ColonyProtectionStatus(
            teamId: id.teamId,
            signingId: id.signingId,
            cdhash: id.cdhash,
            sip: sip,
            hardenedRuntime: id.hardenedRuntime,
            debuggerDenied: dbgDenied,
            keyAppBound: keyAppBound,
            engineConfidential: engineConfidential
        )
    }

    public static func codeIdentity() -> (teamId: String?, signingId: String?, cdhash: String?, hardenedRuntime: Bool) {
        var code: SecCode?
        var staticCode: SecStaticCode?
        var info: CFDictionary?
        guard SecCodeCopySelf([], &code) == errSecSuccess, let code,
              SecCodeCheckValidity(code, [], nil) == errSecSuccess,
              SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode,
              SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let dict = info as? [String: Any] else {
            return (nil, nil, nil, false)
        }
        let flags = (dict[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value ?? 0
        let entitlements = dict[kSecCodeInfoEntitlementsDict as String] as? [String: Any] ?? [:]
        let debuggable = entitlements["com.apple.security.get-task-allow"] as? Bool ?? false
        let adhoc = flags & SecCodeSignatureFlags.adhoc.rawValue != 0
        return (
            adhoc ? nil : dict[kSecCodeInfoTeamIdentifier as String] as? String,
            dict[kSecCodeInfoIdentifier as String] as? String,
            (dict[kSecCodeInfoUnique as String] as? Data)?.colonyHex,
            !adhoc && (flags & SecCodeSignatureFlags.runtime.rawValue != 0) && !debuggable
        )
    }

    public static func sipEnabled() -> Bool {
        typealias GetConfig = @convention(c) (UnsafeMutablePointer<UInt32>) -> Int32
        guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "csr_get_active_config") else { return false }
        var config: UInt32 = 0
        guard unsafeBitCast(sym, to: GetConfig.self)(&config) == 0 else { return false }
        let weakening: UInt32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x20 | 0x200 | 0x800
        return (config & weakening) == 0
    }

    public static func debuggerAttached() -> Bool {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, UInt32(mib.count), &info, &size, nil, 0) == 0 else { return true }
        return (info.kp_proc.p_flag & P_TRACED) != 0
    }

    public static var osVersion: String {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        return "macOS \(v.majorVersion).\(v.minorVersion)\(v.patchVersion > 0 ? ".\(v.patchVersion)" : "")"
    }

    public static func attestationMessage(worker: String, keyHex: String, statement: [String: Any]) -> String {
        func flag(_ k: String) -> String { (statement[k] as? Bool ?? false) ? "1" : "0" }
        func text(_ k: String) -> String { statement[k] as? String ?? "" }
        let models = statement["models"] as? [String: [String: Any]] ?? [:]
        let services = models.keys.sorted { $0.utf8.lexicographicallyPrecedes($1.utf8) }
        let modelsLine = services.map { svc -> String in
            let m = models[svc] ?? [:]
            return "\(svc)=\(m["model"] as? String ?? "")#\(m["sha256"] as? String ?? "")#\(m["engine"] as? String ?? "")"
        }.joined(separator: ",")
        let witnessLine = services.compactMap { svc -> String? in
            guard let w = models[svc]?["witness"] as? [String: String] else { return nil }
            let fields = ["path", "engine", "binary", "text"].map { w[$0] ?? "" }
            return "\(svc)=\(fields.joined(separator: "#"))"
        }.joined(separator: ",")

        var lines = [
            "antseed-worker-attestation/v1",
            "worker:\(worker.lowercased())",
            "key:\(keyHex.lowercased())",
            "team:\(text("teamId"))",
            "signing-id:\(text("signingId"))",
            "cdhash:\(text("cdhash"))",
            "sip:\(flag("sip"))",
            "hardened-runtime:\(flag("hardenedRuntime"))",
            "debugger-denied:\(flag("debuggerDenied"))",
            "key-app-bound:\(flag("keyAppBound"))",
            "os:\(text("os"))",
            "serial:\(text("serial"))",
            "udid:\(text("udid"))",
        ]
        if !models.isEmpty { lines.append("models:\(modelsLine)") }
        if !witnessLine.isEmpty { lines.append("witness:\(witnessLine)") }
        lines += ["issued:\(statement["issued"] as? Int ?? 0)", "nonce:\(text("nonce"))"]
        return lines.joined(separator: "\n")
    }

    public static func attest(
        _ report: ColonyProtectionStatus,
        nonce: String,
        worker: String,
        keyHex: String,
        signer: ColonyAttestationSigner,
        issued: Int = Int(Date().timeIntervalSince1970)
    ) throws -> [String: Any] {
        var statement: [String: Any] = [
            "v": 1,
            "teamId": report.teamId ?? NSNull(),
            "signingId": report.signingId ?? NSNull(),
            "cdhash": report.cdhash ?? NSNull(),
            "sip": report.sip,
            "hardenedRuntime": report.hardenedRuntime,
            // Honest parity with Antseed Protection.swift: external loopback servers cannot claim confidential engine.
            "debuggerDenied": report.debuggerDenied && report.engineConfidential,
            "keyAppBound": report.keyAppBound,
            "os": osVersion,
            "serial": NSNull(),
            "udid": NSNull(),
            "models": [String: Any](),
            "issued": issued,
            "nonce": nonce,
        ]
        let message = attestationMessage(worker: worker, keyHex: keyHex, statement: statement)
        statement["signature"] = try signer.sign(Data(message.utf8)).derRepresentation.base64EncodedString()
        return statement
    }
}

/// Parses OpenAI / Anthropic / DeepSeek response `usage` blocks using Antseed's exact billing formula.
public enum ColonyUsageParser {
    public struct Counts: Equatable, Sendable {
        public let prompt, cached, completion: Int
    }

    public static func counts(_ raw: [String: Any]) -> Counts {
        func intVal(_ k: String) -> Int? {
            guard let n = raw[k] as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID() else { return nil }
            return max(0, n.intValue)
        }
        let cachedFromDetails = (raw["prompt_tokens_details"] as? [String: Any]).flatMap { ($0["cached_tokens"] as? NSNumber)?.intValue }
            ?? (raw["input_tokens_details"] as? [String: Any]).flatMap { ($0["cached_tokens"] as? NSNumber)?.intValue }
        let cached = max(0, cachedFromDetails ?? intVal("prompt_cache_hit_tokens") ?? intVal("cache_read_input_tokens") ?? 0)
        let prompt: Int
        if let p = intVal("prompt_tokens") {
            prompt = p
        } else if let i = intVal("input_tokens") {
            let cacheCreate = intVal("cache_creation_input_tokens") ?? 0
            let cacheRead = intVal("cache_read_input_tokens") ?? 0
            // Anthropic input_tokens excludes cache_read/creation;
            // OpenAI Responses input_tokens includes input_tokens_details.cached_tokens.
            prompt = raw["input_tokens_details"] != nil ? i : (i + cacheCreate + cacheRead)
        } else {
            prompt = 0
        }
        let completion = intVal("completion_tokens") ?? intVal("output_tokens") ?? 0
        return Counts(prompt: prompt, cached: min(cached, prompt), completion: completion)
    }
}

extension Data {
    var colonyHex: String { map { String(format: "%02x", $0) }.joined() }
    var colonyPrefixedHex: String { "0x" + colonyHex }

    init?(colonyHexString raw: String) {
        let clean = raw.hasPrefix("0x") || raw.hasPrefix("0X") ? String(raw.dropFirst(2)) : raw
        guard clean.count.isMultiple(of: 2) else { return nil }
        var bytes = [UInt8]()
        bytes.reserveCapacity(clean.count / 2)
        var idx = clean.startIndex
        while idx < clean.endIndex {
            let next = clean.index(idx, offsetBy: 2)
            guard let b = UInt8(clean[idx..<next], radix: 16) else { return nil }
            bytes.append(b)
            idx = next
        }
        self = Data(bytes)
    }
}
