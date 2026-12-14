import CloakControl
import CloakFFI
import Foundation
import os
import Security
import Synchronization

public protocol EVMSignerKeychainBackend: Sendable {
    func readAddress(slot: EVMSignerSlot) throws(EVMSignerError) -> String?
    func readPrivateKey(slot: EVMSignerSlot) throws(EVMSignerError) -> Data
    func addUniqueWallet(slot: EVMSignerSlot, address: String, privateKey: Data) throws(EVMSignerError)
}

/// Live macOS Keychain backend backed by `KeychainStore` with transparent Apple Secure Enclave P-256 ECIES wrapping
/// and automatic non-destructive upgrade of legacy 32-byte Keychain items.
public struct MacOSKeychainEVMSignerBackend: EVMSignerKeychainBackend, Sendable {
    public let isDev: Bool
    private let keyProvider: any EVMSignerWrappingKeyProvider
    private static let writeLock = NSLock()
    private static let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "keychain")

    public init(isDev: Bool = Places.isDev, keyProvider: any EVMSignerWrappingKeyProvider = HardwareSecureEnclaveKeyProvider()) {
        self.isDev = isDev; self.keyProvider = keyProvider
    }

    private func baseQuery(for slot: EVMSignerSlot) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: slot.keychainService(isDev: isDev)]
    }

    public func readAddress(slot: EVMSignerSlot) throws(EVMSignerError) -> String? {
        let result = KeychainStore.readAttributes(matching: baseQuery(for: slot))
        if result.status == errSecItemNotFound { return nil }
        guard result.status == errSecSuccess, let account = result.attributes?[kSecAttrAccount as String] as? String, !account.isEmpty else {
            throw .keychainFailure(result.status)
        }
        return account
    }

    public func readPrivateKey(slot: EVMSignerSlot) throws(EVMSignerError) -> Data {
        let base = baseQuery(for: slot)
        let result = KeychainStore.readData(matching: base, migrationLabel: slot.keychainLabel)
        if result.status == errSecItemNotFound { throw .walletNotFound(slot) }
        guard result.status == errSecSuccess, var stored = result.data else { throw .keychainFailure(result.status) }
        if stored.count == 32 {
            tryUpgradeLegacyKeyIfPossible(slot: slot, base: base, legacyKey: stored)
            return stored
        }
        defer { Places.zeroize(&stored) }
        let envelope = try EVMSignerKeyCustodyWrapper.decodeEnvelope(stored)
        return try EVMSignerKeyCustodyWrapper.unwrap(envelope, provider: keyProvider)
    }

    public func addUniqueWallet(slot: EVMSignerSlot, address: String, privateKey: Data) throws(EVMSignerError) {
        guard privateKey.count == 32 else { throw .invalidRequest("Private key must be 32 bytes.") }
        var payloadToStore = wrapForStorageOrFallback(slot: slot, privateKey: privateKey)
        defer { Places.zeroize(&payloadToStore) }
        let status: OSStatus = Self.writeLock.withLock {
            let base = baseQuery(for: slot)
            let existing = KeychainStore.readAttributes(matching: base)
            if existing.status == errSecSuccess { return errSecDuplicateItem }
            if existing.status != errSecItemNotFound { return existing.status }
            var item = base; item[kSecAttrAccount as String] = address
            return KeychainStore.addUnique(base: item, label: slot.keychainLabel, data: payloadToStore)
        }
        if status == errSecDuplicateItem { throw .walletAlreadyExists(slot) }
        guard status == errSecSuccess else { throw .keychainFailure(status) }
    }

    private func wrapForStorageOrFallback(slot: EVMSignerSlot, privateKey: Data) -> Data {
        guard keyProvider.isAvailable else { return privateKey }
        let tag = slot.secureEnclaveKeyTag(isDev: isDev)
        do {
            let env = try EVMSignerKeyCustodyWrapper.wrap(privateKey: privateKey, keyTag: tag, provider: keyProvider)
            var verified = try EVMSignerKeyCustodyWrapper.unwrap(env, provider: keyProvider)
            defer { Places.zeroize(&verified) }
            guard verified == privateKey else { return privateKey }
            return try EVMSignerKeyCustodyWrapper.encodeEnvelope(env)
        } catch {
            Self.logger.info("Secure Enclave wrap unavailable for slot=\(slot.rawValue, privacy: .public); using Keychain protection fallback")
            return privateKey
        }
    }

    private func tryUpgradeLegacyKeyIfPossible(slot: EVMSignerSlot, base: [String: Any], legacyKey: Data) {
        guard keyProvider.isAvailable else { return }
        let wrapped = wrapForStorageOrFallback(slot: slot, privateKey: legacyKey)
        guard wrapped.count > 32 else { return }
        Self.writeLock.withLock {
            let attrs = KeychainStore.readAttributes(matching: base)
            guard attrs.status == errSecSuccess, let account = attrs.attributes?[kSecAttrAccount as String] as? String else { return }
            var item = base; item[kSecAttrAccount as String] = account
            if KeychainStore.upsert(base: item, label: slot.keychainLabel, data: wrapped) == errSecSuccess {
                Self.logger.notice("Upgraded legacy EVM Keychain item to Secure Enclave envelope slot=\(slot.rawValue, privacy: .public)")
            }
        }
    }
}

/// Thread-safe in-memory Keychain backend for unit tests, optionally exercising P-256 ECIES wrapping & legacy auto-upgrade.
public final class InMemoryEVMSignerKeychainBackend: EVMSignerKeychainBackend, Sendable {
    private struct StoredEntry: Sendable { let address: String; var rawPayload: Data }
    private let entries = Mutex<[EVMSignerSlot: StoredEntry]>([:])
    private let keyProvider: (any EVMSignerWrappingKeyProvider)?
    private let isDev: Bool

    public init(keyProvider: (any EVMSignerWrappingKeyProvider)? = nil, isDev: Bool = true) {
        self.keyProvider = keyProvider; self.isDev = isDev
    }

    public func storedPayload(slot: EVMSignerSlot) -> Data? { entries.withLock { $0[slot]?.rawPayload } }
    public func seedLegacyPlaintextWallet(slot: EVMSignerSlot, address: String, privateKey: Data) {
        entries.withLock { $0[slot] = StoredEntry(address: address, rawPayload: privateKey) }
    }
    public func overwriteStoredPayload(slot: EVMSignerSlot, payload: Data) {
        entries.withLock { if var e = $0[slot] { e.rawPayload = payload; $0[slot] = e } }
    }

    public func readAddress(slot: EVMSignerSlot) throws(EVMSignerError) -> String? { entries.withLock { $0[slot]?.address } }

    public func readPrivateKey(slot: EVMSignerSlot) throws(EVMSignerError) -> Data {
        guard var raw = entries.withLock({ $0[slot]?.rawPayload }) else { throw .walletNotFound(slot) }
        if raw.count == 32 {
            if let keyProvider, keyProvider.isAvailable,
               let env = try? EVMSignerKeyCustodyWrapper.wrap(privateKey: raw, keyTag: slot.secureEnclaveKeyTag(isDev: isDev), provider: keyProvider),
               let encoded = try? EVMSignerKeyCustodyWrapper.encodeEnvelope(env) {
                entries.withLock { if var e = $0[slot] { e.rawPayload = encoded; $0[slot] = e } }
            }
            return raw
        }
        defer { Places.zeroize(&raw) }
        guard let keyProvider else { throw .keychainFailure(errSecDecode) }
        return try EVMSignerKeyCustodyWrapper.unwrap(try EVMSignerKeyCustodyWrapper.decodeEnvelope(raw), provider: keyProvider)
    }

    public func addUniqueWallet(slot: EVMSignerSlot, address: String, privateKey: Data) throws(EVMSignerError) {
        guard privateKey.count == 32 else { throw .invalidRequest("Private key must be 32 bytes.") }
        let payload: Data
        if let keyProvider, keyProvider.isAvailable {
            let env = try EVMSignerKeyCustodyWrapper.wrap(privateKey: privateKey, keyTag: slot.secureEnclaveKeyTag(isDev: isDev), provider: keyProvider)
            payload = try EVMSignerKeyCustodyWrapper.encodeEnvelope(env)
        } else {
            payload = privateKey
        }
        let inserted = entries.withLock { map -> Bool in
            guard map[slot] == nil else { return false }
            map[slot] = StoredEntry(address: address, rawPayload: payload); return true
        }
        if !inserted { throw .walletAlreadyExists(slot) }
    }
}

/// Core EVM Keychain custody & secp256k1 signing service executing inside `CloakEVMSigner.xpc`.
public final class EVMSignerServiceHandler: NSObject, EVMSignerXPCProtocol, @unchecked Sendable {
    public let serviceBundleID: String
    public let isolatedProcess: Bool
    private let backend: any EVMSignerKeychainBackend
    private let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "service")

    public init(serviceBundleID: String, isolatedProcess: Bool, backend: any EVMSignerKeychainBackend = MacOSKeychainEVMSignerBackend()) {
        self.serviceBundleID = serviceBundleID; self.isolatedProcess = isolatedProcess; self.backend = backend
        super.init()
    }

    public func handlePing(_ req: EVMSignerPingRequest) throws(EVMSignerError) -> EVMSignerPingResponse {
        try EVMSignerPolicyValidator.validate(req)
        return EVMSignerPingResponse(protocolVersion: EVMSignerXPCConstants.protocolVersion, serviceBundleId: serviceBundleID, helperPid: getpid(), isolatedProcess: isolatedProcess, supportedSlots: EVMSignerSlot.allCases)
    }

    public func handleWalletAddress(_ req: EVMSignerAddressRequest) throws(EVMSignerError) -> EVMSignerAddressResponse {
        try EVMSignerPolicyValidator.validate(req)
        return EVMSignerAddressResponse(slot: req.slot, address: try backend.readAddress(slot: req.slot))
    }

    public func handleCreateWallet(_ req: EVMSignerCreateWalletRequest) throws(EVMSignerError) -> EVMSignerProvisionResponse {
        try EVMSignerPolicyValidator.validate(req)
        if try backend.readAddress(slot: req.slot) != nil { throw .walletAlreadyExists(req.slot) }
        var key = Data(count: 32); defer { Places.zeroize(&key) }
        guard key.withUnsafeMutableBytes({ $0.baseAddress.map { SecRandomCopyBytes(kSecRandomDefault, 32, $0) } ?? errSecParam }) == errSecSuccess else {
            throw .signingFailure("Cryptographic random key generation failed.")
        }
        let address = try deriveAddress(from: key)
        try backend.addUniqueWallet(slot: req.slot, address: address, privateKey: key)
        logger.notice("Created EVM wallet slot=\(req.slot.rawValue, privacy: .public) req=\(req.requestId, privacy: .public)")
        return EVMSignerProvisionResponse(slot: req.slot, address: address)
    }

    public func handleImportWallet(_ req: EVMSignerImportWalletRequest) throws(EVMSignerError) -> EVMSignerProvisionResponse {
        let hex = try EVMSignerPolicyValidator.validate(req)
        guard var key = Self.decodeHexBytes(hex), key.count == 32 else { throw .invalidRequest("Private key hex could not be decoded.") }
        defer { Places.zeroize(&key) }
        let address = try deriveAddress(from: key)
        if let expected = req.expectedAddress, expected.caseInsensitiveCompare(address) != .orderedSame {
            throw .addressMismatch(expected: expected, actual: address)
        }
        try backend.addUniqueWallet(slot: req.slot, address: address, privateKey: key)
        logger.notice("Imported EVM wallet slot=\(req.slot.rawValue, privacy: .public) req=\(req.requestId, privacy: .public)")
        return EVMSignerProvisionResponse(slot: req.slot, address: address)
    }

    public func handleCloneWallet(_ req: EVMSignerCloneWalletRequest) throws(EVMSignerError) -> EVMSignerProvisionResponse {
        try EVMSignerPolicyValidator.validate(req)
        if try backend.readAddress(slot: req.destinationSlot) != nil { throw .walletAlreadyExists(req.destinationSlot) }
        var key = try backend.readPrivateKey(slot: req.sourceSlot); defer { Places.zeroize(&key) }
        let address = try verifySlotAddress(slot: req.sourceSlot, key: key, expectedAddress: nil)
        try backend.addUniqueWallet(slot: req.destinationSlot, address: address, privateKey: key)
        logger.notice("Cloned EVM wallet \(req.sourceSlot.rawValue, privacy: .public) -> \(req.destinationSlot.rawValue, privacy: .public) req=\(req.requestId, privacy: .public)")
        return EVMSignerProvisionResponse(slot: req.destinationSlot, address: address)
    }

    public func handleSignDigest(_ req: EVMSignerSignDigestRequest) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        let digestHex = try EVMSignerPolicyValidator.validate(req)
        struct Params: Encodable { let privateKeyHex, digestHex: String }
        return try signWithSlot(slot: req.slot, expectedAddress: req.expectedAddress, op: "evm_signer.sign_digest", logLabel: "digest:\(req.purpose)", requestId: req.requestId) {
            Params(privateKeyHex: $0, digestHex: digestHex)
        }
    }

    public func handleSignPersonalMessage(_ req: EVMSignerSignPersonalMessageRequest) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try EVMSignerPolicyValidator.validate(req)
        struct Params: Encodable { let privateKeyHex, message: String }
        return try signWithSlot(slot: req.slot, expectedAddress: req.expectedAddress, op: "evm_signer.sign_personal_message", logLabel: "personal:\(req.policy.rawValue)", requestId: req.requestId) {
            Params(privateKeyHex: $0, message: req.message)
        }
    }

    public func handleSignTypedData(_ req: EVMSignerSignTypedDataRequest) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try EVMSignerPolicyValidator.validate(req)
        struct Params: Encodable { let privateKeyHex, policy, typedJson: String }
        return try signWithSlot(slot: req.slot, expectedAddress: req.expectedAddress, op: "evm_signer.sign_typed_data", logLabel: "typed:\(req.policy.rawValue)", requestId: req.requestId) {
            Params(privateKeyHex: $0, policy: req.policy.rawValue, typedJson: req.typedDataJSON)
        }
    }

    public func handleSignTransaction(_ req: EVMSignerSignTransactionRequest) throws(EVMSignerError) -> EVMSignerSignedTransactionResponse {
        try EVMSignerPolicyValidator.validate(req)
        var key = try backend.readPrivateKey(slot: req.slot); defer { Places.zeroize(&key) }
        let derived = try verifySlotAddress(slot: req.slot, key: key, expectedAddress: req.expectedAddress)
        struct Params: Encodable { let privateKeyHex: String; let chainId, nonce: UInt64; let maxPriorityFeeWei, maxFeeWei: String; let gasLimit: UInt64; let to, valueWei, dataHex: String }
        struct Res: Decodable { let address, rawTxHex: String }
        let res: Res
        do {
            res = try CloakFFI.invoke("evm_signer.sign_eip1559_tx", params: Params(privateKeyHex: Self.hexString(key), chainId: req.chainId, nonce: req.nonce, maxPriorityFeeWei: req.maxPriorityFeeWei, maxFeeWei: req.maxFeeWei, gasLimit: req.gasLimit, to: req.to, valueWei: req.valueWei, dataHex: req.dataHex))
        } catch { throw .signingFailure("Transaction signing failed: \(error.localizedDescription)") }
        guard res.address.caseInsensitiveCompare(derived) == .orderedSame else { throw .addressMismatch(expected: derived, actual: res.address) }
        logger.notice("Signed EIP-1559 tx slot=\(req.slot.rawValue, privacy: .public) chain=\(req.chainId) purpose=\(req.purpose, privacy: .public) req=\(req.requestId, privacy: .public)")
        return EVMSignerSignedTransactionResponse(slot: req.slot, address: res.address, rawTxHex: res.rawTxHex)
    }

    public func handleSealRecoveryVault(_ req: EVMSignerSealRecoveryVaultRequest) throws(EVMSignerError) -> EVMSignerSealRecoveryVaultResponse {
        try EVMSignerPolicyValidator.validate(req)
        struct EntryWire: Encodable { let kind, address: String; let chainID: UInt64; let privateKeyHex: String }
        struct SealReq: Encodable { let entries: [EntryWire]; let passphrase: String; let rounds: UInt32; let exportedAt: Date }
        struct SealRes: Decodable { let vaultBase64: String }
        var entries: [EntryWire] = []; var summaries: [EVMSignerSealedSlotSummary] = []
        for slot in req.slots {
            var key = try backend.readPrivateKey(slot: slot); defer { Places.zeroize(&key) }
            let address = try verifySlotAddress(slot: slot, key: key, expectedAddress: nil)
            entries.append(EntryWire(kind: slot.vaultKindRawValue, address: address, chainID: slot.defaultChainID, privateKeyHex: "0x" + Self.hexString(key)))
            summaries.append(EVMSignerSealedSlotSummary(slot: slot, address: address))
        }
        let sealed: SealRes
        do { sealed = try CloakFFI.invoke("vault.seal", params: SealReq(entries: entries, passphrase: req.passphrase, rounds: req.rounds, exportedAt: .now)) }
        catch { throw .signingFailure("Recovery vault sealing failed: \(error.localizedDescription)") }
        logger.notice("Sealed recovery vault slots=\(summaries.count) req=\(req.requestId, privacy: .public)")
        return EVMSignerSealRecoveryVaultResponse(vaultDataBase64: sealed.vaultBase64, included: summaries)
    }

    // MARK: - EVMSignerXPCProtocol Wire Adapters

    public func ping(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handlePing) }
    public func walletAddress(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleWalletAddress) }
    public func createWallet(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleCreateWallet) }
    public func importWallet(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleImportWallet) }
    public func cloneWallet(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleCloneWallet) }
    public func signDigest(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleSignDigest) }
    public func signPersonalMessage(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleSignPersonalMessage) }
    public func signTypedData(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleSignTypedData) }
    public func signTransaction(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleSignTransaction) }
    public func sealRecoveryVault(_ d: Data, withReply r: @escaping @Sendable (Data?, NSError?) -> Void) { dispatch(d, reply: r, handler: handleSealRecoveryVault) }

    // MARK: - Helpers

    private struct FFISignatureRes: Decodable { let address, signature: String }

    private func signWithSlot<P: Encodable>(
        slot: EVMSignerSlot, expectedAddress: String?, op: String, logLabel: String, requestId: String, buildParams: (String) -> P
    ) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        var key = try backend.readPrivateKey(slot: slot); defer { Places.zeroize(&key) }
        let derived = try verifySlotAddress(slot: slot, key: key, expectedAddress: expectedAddress)
        let res: FFISignatureRes
        do { res = try CloakFFI.invoke(op, params: buildParams(Self.hexString(key))) }
        catch { throw .signingFailure("Signing failed (\(logLabel)): \(error.localizedDescription)") }
        guard res.address.caseInsensitiveCompare(derived) == .orderedSame else { throw .addressMismatch(expected: derived, actual: res.address) }
        logger.notice("Signed \(logLabel, privacy: .public) slot=\(slot.rawValue, privacy: .public) req=\(requestId, privacy: .public)")
        return EVMSignerSignatureResponse(slot: slot, address: res.address, signatureHex: res.signature)
    }

    private func dispatch<Req: Decodable, Res: Encodable>(_ data: Data, reply: @escaping @Sendable (Data?, NSError?) -> Void, handler: (Req) throws(EVMSignerError) -> Res) {
        let req: Req
        do { req = try JSONDecoder().decode(Req.self, from: data) }
        catch { reply(nil, EVMSignerError.invalidRequest("Malformed XPC request payload.").nsError); return }
        let res: Res
        do throws(EVMSignerError) { res = try handler(req) }
        catch { reply(nil, error.nsError); return }
        do { reply(try JSONEncoder().encode(res), nil) }
        catch { reply(nil, EVMSignerError.signingFailure("Failed to encode XPC response.").nsError) }
    }

    private func deriveAddress(from key: Data) throws(EVMSignerError) -> String {
        struct Req: Encodable { let privateKeyHex: String }; struct Res: Decodable { let address: String }
        do { return (try CloakFFI.invoke("vault.derive_evm_address", params: Req(privateKeyHex: Self.hexString(key))) as Res).address }
        catch { throw .invalidRequest("Invalid secp256k1 private key: \(error.localizedDescription)") }
    }

    private func verifySlotAddress(slot: EVMSignerSlot, key: Data, expectedAddress: String?) throws(EVMSignerError) -> String {
        let derived = try deriveAddress(from: key)
        if let stored = try backend.readAddress(slot: slot), stored.caseInsensitiveCompare(derived) != .orderedSame { throw .addressMismatch(expected: stored, actual: derived) }
        if let expectedAddress, expectedAddress.caseInsensitiveCompare(derived) != .orderedSame { throw .addressMismatch(expected: expectedAddress, actual: derived) }
        return derived
    }

    private static func hexString(_ data: Data) -> String { data.map { String(format: "%02x", $0) }.joined() }
    private static func decodeHexBytes(_ hex: String) -> Data? {
        guard hex.count.isMultiple(of: 2) else { return nil }
        var out = Data(capacity: hex.count / 2); var idx = hex.startIndex
        while idx < hex.endIndex {
            let next = hex.index(idx, offsetBy: 2)
            guard let byte = UInt8(hex[idx..<next], radix: 16) else { return nil }
            out.append(byte); idx = next
        }
        return out
    }
}

public final class EVMSignerXPCListenerDelegate: NSObject, NSXPCListenerDelegate, @unchecked Sendable {
    private let service: EVMSignerServiceHandler
    private let authorizeConnection: @Sendable (NSXPCConnection) -> EVMSignerAuthDecision
    private let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "listener")

    public init(service: EVMSignerServiceHandler, authenticator: EVMSignerClientAuthenticator) {
        self.service = service; self.authorizeConnection = { authenticator.authorize(connection: $0) }; super.init()
    }
    public init(service: EVMSignerServiceHandler, authorizeConnection: @escaping @Sendable (NSXPCConnection) -> EVMSignerAuthDecision) {
        self.service = service; self.authorizeConnection = authorizeConnection; super.init()
    }

    public func listener(_ listener: NSXPCListener, shouldAcceptNewConnection newConnection: NSXPCConnection) -> Bool {
        switch authorizeConnection(newConnection) {
        case .accepted(let peer):
            newConnection.exportedInterface = EVMSignerXPCInterface.makeInterface()
            newConnection.exportedObject = service
            newConnection.resume()
            logger.info("Accepted XPC connection pid=\(peer.pid) bundle=\(peer.bundleIdentifier ?? "unknown", privacy: .public)")
            return true
        case .rejected(let reason):
            logger.error("Denied XPC connection: \(reason, privacy: .public)")
            return false
        }
    }
}
