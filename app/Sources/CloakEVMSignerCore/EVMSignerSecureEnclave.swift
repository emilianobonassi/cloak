import CloakControl
import CryptoKit
import Foundation
import Security
import Synchronization

public enum EVMSignerKeyProtection: String, Codable, Equatable, Sendable {
    case secureEnclaveP256ECIES = "secure_enclave_p256_ecies"
    case softwareP256ECIES = "software_p256_ecies"
}

/// Hardware-wrapped key envelope persisted in Keychain (`kSecValueData`) for isolated EVM slots.
public struct EVMSignerKeyEnvelope: Codable, Equatable, Sendable {
    public static let formatName = "cloak-evm-signer-key-envelope"
    public static let currentVersion = 1
    public let format: String
    public let version: Int
    public let protection: EVMSignerKeyProtection
    public let keyTag: String
    public let ciphertextBase64: String

    public init(protection: EVMSignerKeyProtection, keyTag: String, ciphertextBase64: String) {
        self.format = Self.formatName
        self.version = Self.currentVersion
        self.protection = protection
        self.keyTag = keyTag
        self.ciphertextBase64 = ciphertextBase64
    }
}

public protocol EVMSignerWrappingKeyProvider: Sendable {
    var protection: EVMSignerKeyProtection { get }
    var isAvailable: Bool { get }
    func loadOrCreateKey(tag: String) throws(EVMSignerError) -> SecKey
    func loadExistingKey(tag: String) throws(EVMSignerError) -> SecKey?
}

/// Live Apple Silicon Secure Enclave P-256 wrapping key provider (`kSecAttrTokenIDSecureEnclave` + `SecAccessControl`).
public struct HardwareSecureEnclaveKeyProvider: EVMSignerWrappingKeyProvider, Sendable {
    public let useDataProtectionKeychain: Bool
    public var protection: EVMSignerKeyProtection { .secureEnclaveP256ECIES }
    public var isAvailable: Bool { CryptoKit.SecureEnclave.isAvailable }

    public init(useDataProtectionKeychain: Bool = KeychainStore.usesDataProtection) {
        self.useDataProtectionKeychain = useDataProtectionKeychain
    }

    private func baseKeyQuery(tag: String) -> [String: Any] {
        var q: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: Data(tag.utf8),
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
        ]
        if useDataProtectionKeychain {
            q[kSecUseDataProtectionKeychain as String] = true
            q[kSecAttrAccessGroup as String] = EVMSignerXPCConstants.keychainAccessGroup
        }
        return q
    }

    public func loadExistingKey(tag: String) throws(EVMSignerError) -> SecKey? {
        var q = baseKeyQuery(tag: tag)
        q[kSecReturnRef as String] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let result else { throw .keychainFailure(status) }
        return (result as! SecKey)
    }

    public func loadOrCreateKey(tag: String) throws(EVMSignerError) -> SecKey {
        guard isAvailable else { throw .keychainFailure(errSecUnimplemented) }
        if let existing = try loadExistingKey(tag: tag) { return existing }
        var accessErr: Unmanaged<CFError>?
        guard let access = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            .privateKeyUsage,
            &accessErr
        ) else {
            throw .keychainFailure(errSecParam)
        }
        var privateAttrs: [String: Any] = [
            kSecAttrIsPermanent as String: true,
            kSecAttrApplicationTag as String: Data(tag.utf8),
            kSecAttrAccessControl as String: access,
        ]
        if useDataProtectionKeychain {
            privateAttrs[kSecAttrAccessGroup as String] = EVMSignerXPCConstants.keychainAccessGroup
        }
        var attrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecPrivateKeyAttrs as String: privateAttrs,
        ]
        if useDataProtectionKeychain {
            attrs[kSecUseDataProtectionKeychain as String] = true
        }
        var createErr: Unmanaged<CFError>?
        guard let key = SecKeyCreateRandomKey(attrs as CFDictionary, &createErr) else {
            let code = (createErr?.takeRetainedValue() as Error?).map { OSStatus(($0 as NSError).code) } ?? errSecAuthFailed
            throw .keychainFailure(code)
        }
        return key
    }
}

/// Ephemeral in-memory P-256 key provider for unit tests and CI environments without Secure Enclave entitlements.
public final class EphemeralSoftwareP256KeyProvider: EVMSignerWrappingKeyProvider, Sendable {
    private struct SecKeyBox: @unchecked Sendable { let key: SecKey }
    public var protection: EVMSignerKeyProtection { .softwareP256ECIES }
    public var isAvailable: Bool { true }
    private let keys = Mutex<[String: SecKeyBox]>([:])

    public init() {}

    public func loadExistingKey(tag: String) throws(EVMSignerError) -> SecKey? { keys.withLock { $0[tag]?.key } }

    public func loadOrCreateKey(tag: String) throws(EVMSignerError) -> SecKey {
        if let existing = keys.withLock({ $0[tag]?.key }) { return existing }
        let attrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecPrivateKeyAttrs as String: [kSecAttrIsPermanent as String: false],
        ]
        var err: Unmanaged<CFError>?
        guard let created = SecKeyCreateRandomKey(attrs as CFDictionary, &err) else { throw .keychainFailure(errSecAllocate) }
        let box = SecKeyBox(key: created)
        return keys.withLock { map in
            if let raced = map[tag] { return raced }
            map[tag] = box
            return box
        }.key
    }
}

/// P-256 ECIES (AES-GCM + X9.63 SHA-256 + variable IV) key wrapper for 32-byte secp256k1 EVM private keys.
public enum EVMSignerKeyCustodyWrapper: Sendable {
    public static let algorithm: SecKeyAlgorithm = .eciesEncryptionCofactorVariableIVX963SHA256AESGCM

    public static func wrap(
        privateKey: Data,
        keyTag: String,
        provider: any EVMSignerWrappingKeyProvider
    ) throws(EVMSignerError) -> EVMSignerKeyEnvelope {
        guard privateKey.count == 32 else { throw .invalidRequest("Private key must be 32 bytes.") }
        let privKey = try provider.loadOrCreateKey(tag: keyTag)
        guard let pubKey = SecKeyCopyPublicKey(privKey), SecKeyIsAlgorithmSupported(pubKey, .encrypt, algorithm) else {
            throw .signingFailure("Wrapping public key does not support P-256 ECIES AES-GCM.")
        }
        var err: Unmanaged<CFError>?
        guard let ciphertext = SecKeyCreateEncryptedData(pubKey, algorithm, privateKey as CFData, &err) as Data? else {
            throw .signingFailure("Secure Enclave wrapping failed: \(err?.takeRetainedValue().localizedDescription ?? "unknown")")
        }
        return EVMSignerKeyEnvelope(protection: provider.protection, keyTag: keyTag, ciphertextBase64: ciphertext.base64EncodedString())
    }

    public static func unwrap(
        _ envelope: EVMSignerKeyEnvelope,
        provider: any EVMSignerWrappingKeyProvider
    ) throws(EVMSignerError) -> Data {
        guard envelope.format == EVMSignerKeyEnvelope.formatName,
              envelope.version == EVMSignerKeyEnvelope.currentVersion,
              let ciphertext = Data(base64Encoded: envelope.ciphertextBase64),
              !ciphertext.isEmpty
        else { throw .keychainFailure(errSecDecode) }
        guard let privKey = try provider.loadExistingKey(tag: envelope.keyTag) else {
            throw .keychainFailure(errSecItemNotFound)
        }
        var err: Unmanaged<CFError>?
        guard var plaintext = SecKeyCreateDecryptedData(privKey, algorithm, ciphertext as CFData, &err) as Data? else {
            throw .keychainFailure(errSecDecode)
        }
        guard plaintext.count == 32 else {
            Places.zeroize(&plaintext)
            throw .keychainFailure(errSecDecode)
        }
        return plaintext
    }

    public static func encodeEnvelope(_ envelope: EVMSignerKeyEnvelope) throws(EVMSignerError) -> Data {
        do { return try JSONEncoder().encode(envelope) }
        catch { throw .signingFailure("Failed to encode Secure Enclave key envelope.") }
    }

    public static func decodeEnvelope(_ data: Data) throws(EVMSignerError) -> EVMSignerKeyEnvelope {
        do {
            let env = try JSONDecoder().decode(EVMSignerKeyEnvelope.self, from: data)
            guard env.format == EVMSignerKeyEnvelope.formatName, env.version == EVMSignerKeyEnvelope.currentVersion else {
                throw EVMSignerError.keychainFailure(errSecDecode)
            }
            return env
        } catch let e as EVMSignerError { throw e }
        catch { throw .keychainFailure(errSecDecode) }
    }

    /// Unwraps a Keychain payload if it is a Secure Enclave envelope; passes legacy 32-byte keys through unchanged.
    public static func unwrapKeychainDataIfNeeded(
        _ data: Data,
        provider: any EVMSignerWrappingKeyProvider = HardwareSecureEnclaveKeyProvider()
    ) throws(EVMSignerError) -> Data {
        if data.count == 32 { return data }
        let env = try decodeEnvelope(data)
        return try unwrap(env, provider: provider)
    }
}
