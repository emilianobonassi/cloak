import CloakControl
import CloakFFI
import Foundation
import os
import Security
import Synchronization

/// Keychain storage abstraction for `EVMSignerServiceHandler` (live macOS Keychain in
/// production/dev builds; isolated in-memory backend for unit tests).
public protocol EVMSignerKeychainBackend: Sendable {
    func readAddress(slot: EVMSignerSlot) throws(EVMSignerError) -> String?
    func readPrivateKey(slot: EVMSignerSlot) throws(EVMSignerError) -> Data
    func addUniqueWallet(slot: EVMSignerSlot, address: String, privateKey: Data) throws(EVMSignerError)
}

/// Live macOS Keychain backend backed by `KeychainStore` (Data Protection Keychain
/// when embedded provisioning profile is present, preserving `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`).
public struct MacOSKeychainEVMSignerBackend: EVMSignerKeychainBackend, Sendable {
    public let isDev: Bool
    private static let writeLock = NSLock()

    public init(isDev: Bool = Places.isDev) {
        self.isDev = isDev
    }

    private func baseQuery(for slot: EVMSignerSlot) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: slot.keychainService(isDev: isDev),
        ]
    }

    public func readAddress(slot: EVMSignerSlot) throws(EVMSignerError) -> String? {
        let result = KeychainStore.readAttributes(matching: baseQuery(for: slot))
        if result.status == errSecItemNotFound { return nil }
        guard result.status == errSecSuccess,
              let account = result.attributes?[kSecAttrAccount as String] as? String,
              !account.isEmpty
        else {
            throw .keychainFailure(result.status)
        }
        return account
    }

    public func readPrivateKey(slot: EVMSignerSlot) throws(EVMSignerError) -> Data {
        let result = KeychainStore.readData(matching: baseQuery(for: slot), migrationLabel: slot.keychainLabel)
        if result.status == errSecItemNotFound {
            throw .walletNotFound(slot)
        }
        guard result.status == errSecSuccess, let key = result.data, key.count == 32 else {
            throw .keychainFailure(result.status)
        }
        return key
    }

    public func addUniqueWallet(slot: EVMSignerSlot, address: String, privateKey: Data) throws(EVMSignerError) {
        guard privateKey.count == 32 else {
            throw .invalidRequest("Private key must be 32 bytes.")
        }
        let status: OSStatus = Self.writeLock.withLock {
            let base = baseQuery(for: slot)
            let existing = KeychainStore.readAttributes(matching: base)
            if existing.status == errSecSuccess { return errSecDuplicateItem }
            if existing.status != errSecItemNotFound { return existing.status }
            var item = base
            item[kSecAttrAccount as String] = address
            return KeychainStore.addUnique(base: item, label: slot.keychainLabel, data: privateKey)
        }
        if status == errSecDuplicateItem {
            throw .walletAlreadyExists(slot)
        }
        guard status == errSecSuccess else {
            throw .keychainFailure(status)
        }
    }
}

/// Thread-safe in-memory Keychain backend strictly for unit testing XPC round-trips.
public final class InMemoryEVMSignerKeychainBackend: EVMSignerKeychainBackend, Sendable {
    private struct StoredEntry: Sendable {
        let address: String
        let key: Data
    }

    private let entries = Mutex<[EVMSignerSlot: StoredEntry]>([:])

    public init() {}

    public func readAddress(slot: EVMSignerSlot) throws(EVMSignerError) -> String? {
        entries.withLock { $0[slot]?.address }
    }

    public func readPrivateKey(slot: EVMSignerSlot) throws(EVMSignerError) -> Data {
        guard let key = entries.withLock({ $0[slot]?.key }) else {
            throw .walletNotFound(slot)
        }
        return key
    }

    public func addUniqueWallet(slot: EVMSignerSlot, address: String, privateKey: Data) throws(EVMSignerError) {
        guard privateKey.count == 32 else {
            throw .invalidRequest("Private key must be 32 bytes.")
        }
        let inserted: Bool = entries.withLock { map in
            guard map[slot] == nil else { return false }
            map[slot] = StoredEntry(address: address, key: privateKey)
            return true
        }
        if !inserted {
            throw .walletAlreadyExists(slot)
        }
    }
}

/// Core EVM Keychain custody & secp256k1 signing service executing inside `CloakEVMSigner.xpc`.
/// Raw private keys stay strictly inside this process/handler and are zeroized immediately after use.
public final class EVMSignerServiceHandler: NSObject, EVMSignerXPCProtocol, @unchecked Sendable {
    public let serviceBundleID: String
    public let isolatedProcess: Bool
    private let backend: any EVMSignerKeychainBackend
    private let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "service")

    public init(
        serviceBundleID: String,
        isolatedProcess: Bool,
        backend: any EVMSignerKeychainBackend = MacOSKeychainEVMSignerBackend()
    ) {
        self.serviceBundleID = serviceBundleID
        self.isolatedProcess = isolatedProcess
        self.backend = backend
        super.init()
    }

    // MARK: - Typed Operations

    public func handlePing(_ request: EVMSignerPingRequest) throws(EVMSignerError) -> EVMSignerPingResponse {
        try EVMSignerPolicyValidator.validate(request)
        return EVMSignerPingResponse(
            protocolVersion: EVMSignerXPCConstants.protocolVersion,
            serviceBundleId: serviceBundleID,
            helperPid: getpid(),
            isolatedProcess: isolatedProcess,
            supportedSlots: EVMSignerSlot.allCases
        )
    }

    public func handleWalletAddress(_ request: EVMSignerAddressRequest) throws(EVMSignerError) -> EVMSignerAddressResponse {
        try EVMSignerPolicyValidator.validate(request)
        let address = try backend.readAddress(slot: request.slot)
        return EVMSignerAddressResponse(slot: request.slot, address: address)
    }

    public func handleCreateWallet(_ request: EVMSignerCreateWalletRequest) throws(EVMSignerError) -> EVMSignerProvisionResponse {
        try EVMSignerPolicyValidator.validate(request)
        if try backend.readAddress(slot: request.slot) != nil {
            throw .walletAlreadyExists(request.slot)
        }
        var key = Data(count: 32)
        defer { Places.zeroize(&key) }
        let randStatus = key.withUnsafeMutableBytes { buf -> OSStatus in
            guard let base = buf.baseAddress else { return errSecParam }
            return SecRandomCopyBytes(kSecRandomDefault, 32, base)
        }
        guard randStatus == errSecSuccess else {
            throw .signingFailure("Cryptographic random key generation failed.")
        }
        let address = try deriveAddress(from: key)
        try backend.addUniqueWallet(slot: request.slot, address: address, privateKey: key)
        logger.notice("Created EVM wallet in XPC helper slot=\(request.slot.rawValue, privacy: .public) req=\(request.requestId, privacy: .public)")
        return EVMSignerProvisionResponse(slot: request.slot, address: address)
    }

    public func handleImportWallet(_ request: EVMSignerImportWalletRequest) throws(EVMSignerError) -> EVMSignerProvisionResponse {
        let normalizedHex = try EVMSignerPolicyValidator.validate(request)
        guard var key = Self.decodeHexBytes(normalizedHex), key.count == 32 else {
            throw .invalidRequest("Private key hex could not be decoded.")
        }
        defer { Places.zeroize(&key) }
        let address = try deriveAddress(from: key)
        if let expected = request.expectedAddress,
           expected.caseInsensitiveCompare(address) != .orderedSame {
            throw .addressMismatch(expected: expected, actual: address)
        }
        try backend.addUniqueWallet(slot: request.slot, address: address, privateKey: key)
        logger.notice("Imported EVM wallet in XPC helper slot=\(request.slot.rawValue, privacy: .public) req=\(request.requestId, privacy: .public)")
        return EVMSignerProvisionResponse(slot: request.slot, address: address)
    }

    public func handleSignDigest(_ request: EVMSignerSignDigestRequest) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        let digestHex = try EVMSignerPolicyValidator.validate(request)
        var key = try backend.readPrivateKey(slot: request.slot)
        defer { Places.zeroize(&key) }
        let derivedAddress = try verifySlotAddress(slot: request.slot, key: key, expectedAddress: request.expectedAddress)

        struct Req: Encodable { let privateKeyHex: String; let digestHex: String }
        struct Res: Decodable { let address: String; let signature: String }
        let res: Res
        do {
            res = try CloakFFI.invoke(
                "evm_signer.sign_digest",
                params: Req(privateKeyHex: Self.hexString(key), digestHex: digestHex)
            )
        } catch {
            throw .signingFailure("Digest signing failed: \(error.localizedDescription)")
        }
        guard res.address.caseInsensitiveCompare(derivedAddress) == .orderedSame else {
            throw .addressMismatch(expected: derivedAddress, actual: res.address)
        }
        logger.notice("Signed EVM digest in XPC helper slot=\(request.slot.rawValue, privacy: .public) purpose=\(request.purpose, privacy: .public) req=\(request.requestId, privacy: .public)")
        return EVMSignerSignatureResponse(slot: request.slot, address: res.address, signatureHex: res.signature)
    }

    public func handleSignPersonalMessage(_ request: EVMSignerSignPersonalMessageRequest) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try EVMSignerPolicyValidator.validate(request)
        var key = try backend.readPrivateKey(slot: request.slot)
        defer { Places.zeroize(&key) }
        let derivedAddress = try verifySlotAddress(slot: request.slot, key: key, expectedAddress: request.expectedAddress)

        struct Req: Encodable { let privateKeyHex: String; let message: String }
        struct Res: Decodable { let address: String; let signature: String }
        let res: Res
        do {
            res = try CloakFFI.invoke(
                "evm_signer.sign_personal_message",
                params: Req(privateKeyHex: Self.hexString(key), message: request.message)
            )
        } catch {
            throw .signingFailure("Personal message signing failed: \(error.localizedDescription)")
        }
        guard res.address.caseInsensitiveCompare(derivedAddress) == .orderedSame else {
            throw .addressMismatch(expected: derivedAddress, actual: res.address)
        }
        logger.notice("Signed EIP-191 personal message in XPC helper slot=\(request.slot.rawValue, privacy: .public) policy=\(request.policy.rawValue, privacy: .public) req=\(request.requestId, privacy: .public)")
        return EVMSignerSignatureResponse(slot: request.slot, address: res.address, signatureHex: res.signature)
    }

    public func handleSignTypedData(_ request: EVMSignerSignTypedDataRequest) throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try EVMSignerPolicyValidator.validate(request)
        var key = try backend.readPrivateKey(slot: request.slot)
        defer { Places.zeroize(&key) }
        let derivedAddress = try verifySlotAddress(slot: request.slot, key: key, expectedAddress: request.expectedAddress)

        struct Req: Encodable { let privateKeyHex: String; let policy: String; let typedJson: String }
        struct Res: Decodable { let address: String; let signature: String }
        let res: Res
        do {
            res = try CloakFFI.invoke(
                "evm_signer.sign_typed_data",
                params: Req(privateKeyHex: Self.hexString(key), policy: request.policy.rawValue, typedJson: request.typedDataJSON)
            )
        } catch {
            throw .signingFailure("Typed data signing failed: \(error.localizedDescription)")
        }
        guard res.address.caseInsensitiveCompare(derivedAddress) == .orderedSame else {
            throw .addressMismatch(expected: derivedAddress, actual: res.address)
        }
        logger.notice("Signed EIP-712 typed data in XPC helper slot=\(request.slot.rawValue, privacy: .public) policy=\(request.policy.rawValue, privacy: .public) req=\(request.requestId, privacy: .public)")
        return EVMSignerSignatureResponse(slot: request.slot, address: res.address, signatureHex: res.signature)
    }

    public func handleSealRecoveryVault(_ request: EVMSignerSealRecoveryVaultRequest) throws(EVMSignerError) -> EVMSignerSealRecoveryVaultResponse {
        try EVMSignerPolicyValidator.validate(request)
        struct VaultEntryWire: Encodable {
            let kind: String
            let address: String
            let chainID: UInt64
            let privateKeyHex: String
        }
        struct SealReq: Encodable {
            let entries: [VaultEntryWire]
            let passphrase: String
            let rounds: UInt32
            let exportedAt: Date
        }
        struct SealRes: Decodable { let vaultBase64: String }

        var entries: [VaultEntryWire] = []
        var summaries: [EVMSignerSealedSlotSummary] = []
        for slot in request.slots {
            var key = try backend.readPrivateKey(slot: slot)
            defer { Places.zeroize(&key) }
            let address = try verifySlotAddress(slot: slot, key: key, expectedAddress: nil)
            entries.append(VaultEntryWire(
                kind: slot.vaultKindRawValue,
                address: address,
                chainID: slot.defaultChainID,
                privateKeyHex: "0x" + Self.hexString(key)
            ))
            summaries.append(EVMSignerSealedSlotSummary(slot: slot, address: address))
        }
        let sealed: SealRes
        do {
            sealed = try CloakFFI.invoke(
                "vault.seal",
                params: SealReq(entries: entries, passphrase: request.passphrase, rounds: request.rounds, exportedAt: .now)
            )
        } catch {
            throw .signingFailure("Recovery vault sealing failed: \(error.localizedDescription)")
        }
        logger.notice("Sealed recovery vault in XPC helper slots=\(summaries.count) req=\(request.requestId, privacy: .public)")
        return EVMSignerSealRecoveryVaultResponse(vaultDataBase64: sealed.vaultBase64, included: summaries)
    }

    // MARK: - EVMSignerXPCProtocol Wire Adapters

    public func ping(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerPingRequest.self, reply: reply, handler: handlePing)
    }

    public func walletAddress(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerAddressRequest.self, reply: reply, handler: handleWalletAddress)
    }

    public func createWallet(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerCreateWalletRequest.self, reply: reply, handler: handleCreateWallet)
    }

    public func importWallet(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerImportWalletRequest.self, reply: reply, handler: handleImportWallet)
    }

    public func signDigest(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerSignDigestRequest.self, reply: reply, handler: handleSignDigest)
    }

    public func signPersonalMessage(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerSignPersonalMessageRequest.self, reply: reply, handler: handleSignPersonalMessage)
    }

    public func signTypedData(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerSignTypedDataRequest.self, reply: reply, handler: handleSignTypedData)
    }

    public func sealRecoveryVault(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void) {
        dispatch(requestData, as: EVMSignerSealRecoveryVaultRequest.self, reply: reply, handler: handleSealRecoveryVault)
    }

    // MARK: - Helpers

    private func dispatch<Req: Decodable, Res: Encodable>(
        _ requestData: Data,
        as type: Req.Type,
        reply: @escaping @Sendable (Data?, NSError?) -> Void,
        handler: (Req) throws(EVMSignerError) -> Res
    ) {
        let req: Req
        do {
            req = try JSONDecoder().decode(Req.self, from: requestData)
        } catch {
            reply(nil, EVMSignerError.invalidRequest("Malformed XPC request payload.").nsError)
            return
        }
        let res: Res
        do throws(EVMSignerError) {
            res = try handler(req)
        } catch {
            reply(nil, error.nsError)
            return
        }
        do {
            let data = try JSONEncoder().encode(res)
            reply(data, nil)
        } catch {
            reply(nil, EVMSignerError.signingFailure("Failed to encode XPC response.").nsError)
        }
    }

    private func deriveAddress(from key: Data) throws(EVMSignerError) -> String {
        struct Req: Encodable { let privateKeyHex: String }
        struct Res: Decodable { let address: String }
        do {
            let res: Res = try CloakFFI.invoke("vault.derive_evm_address", params: Req(privateKeyHex: Self.hexString(key)))
            return res.address
        } catch {
            throw .invalidRequest("Invalid secp256k1 private key: \(error.localizedDescription)")
        }
    }

    private func verifySlotAddress(slot: EVMSignerSlot, key: Data, expectedAddress: String?) throws(EVMSignerError) -> String {
        let derived = try deriveAddress(from: key)
        if let storedAddress = try backend.readAddress(slot: slot),
           storedAddress.caseInsensitiveCompare(derived) != .orderedSame {
            throw .addressMismatch(expected: storedAddress, actual: derived)
        }
        if let expectedAddress,
           expectedAddress.caseInsensitiveCompare(derived) != .orderedSame {
            throw .addressMismatch(expected: expectedAddress, actual: derived)
        }
        return derived
    }

    private static func hexString(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private static func decodeHexBytes(_ hex: String) -> Data? {
        guard hex.count.isMultiple(of: 2) else { return nil }
        var out = Data(capacity: hex.count / 2)
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            guard let byte = UInt8(hex[index..<next], radix: 16) else { return nil }
            out.append(byte)
            index = next
        }
        return out
    }
}

/// Hardened `NSXPCListenerDelegate` that enforces `EVMSignerClientAuthenticator` on every incoming connection.
public final class EVMSignerXPCListenerDelegate: NSObject, NSXPCListenerDelegate, @unchecked Sendable {
    private let service: EVMSignerServiceHandler
    private let authorizeConnection: @Sendable (NSXPCConnection) -> EVMSignerAuthDecision
    private let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "listener")

    public init(
        service: EVMSignerServiceHandler,
        authenticator: EVMSignerClientAuthenticator
    ) {
        self.service = service
        self.authorizeConnection = { connection in authenticator.authorize(connection: connection) }
        super.init()
    }

    public init(
        service: EVMSignerServiceHandler,
        authorizeConnection: @escaping @Sendable (NSXPCConnection) -> EVMSignerAuthDecision
    ) {
        self.service = service
        self.authorizeConnection = authorizeConnection
        super.init()
    }

    public func listener(_ listener: NSXPCListener, shouldAcceptNewConnection newConnection: NSXPCConnection) -> Bool {
        switch authorizeConnection(newConnection) {
        case .accepted(let peer):
            newConnection.exportedInterface = EVMSignerXPCInterface.makeInterface()
            newConnection.exportedObject = service
            newConnection.resume()
            logger.info("Accepted XPC connection from pid=\(peer.pid) bundle=\(peer.bundleIdentifier ?? "unknown", privacy: .public)")
            return true
        case .rejected(let reason):
            logger.error("Denied XPC connection: \(reason, privacy: .public)")
            return false
        }
    }
}
