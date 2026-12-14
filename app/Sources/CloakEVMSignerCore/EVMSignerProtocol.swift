import CloakControl
import Foundation

public enum EVMSignerXPCConstants: Sendable {
    public static let protocolVersion = 1
    public static let teamIdentifier = "367G3Z7G3J"
    public static let keychainAccessGroup = KeychainStore.accessGroup
    public static let serviceSuffix = ".evm-signer"
    public static let xpcBundleName = "CloakEVMSigner.xpc"
    public static let errorDomain = "sh.regents.cloak.evm-signer"
    public static let maxRequestIDLength = 64
    public static let maxPersonalMessageBytes = 64 * 1024
    public static let maxTypedDataBytes = 128 * 1024
    public static let maxTxCalldataBytes = 16 * 1024
    public static let maxPurposeLength = 256
    public static let veniceSignInPrefix = "api.venice.ai wants you to sign in with your Ethereum account:\n"

    public static func isAllowedHostBundleIdentifier(_ bundleID: String) -> Bool {
        if bundleID == "sh.regents.cloak" || bundleID == "sh.regents.cloak.dev" { return true }
        guard bundleID.hasPrefix("sh.regents.cloak.dev.") else { return false }
        let tail = String(bundleID.dropFirst("sh.regents.cloak.dev.".count))
        if tail.count == 1, let ch = tail.first, ch.isASCII, ch.isLowercase { return true }
        if tail == "wallet-preview" { return true }
        if tail.hasPrefix("wallet-preview.") {
            let sub = tail.dropFirst("wallet-preview.".count)
            return !sub.isEmpty && sub.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
        }
        return false
    }

    public static func serviceName(forHostBundleID hostBundleID: String) -> String? {
        isAllowedHostBundleIdentifier(hostBundleID) ? hostBundleID + serviceSuffix : nil
    }

    public static func hostBundleIdentifier(fromServiceBundleID serviceBundleID: String) -> String? {
        guard serviceBundleID.hasSuffix(serviceSuffix) else { return nil }
        let host = String(serviceBundleID.dropLast(serviceSuffix.count))
        return isAllowedHostBundleIdentifier(host) ? host : nil
    }

    public static func codeSigningRequirement(forBundleID bundleID: String, teamID: String = teamIdentifier) -> String {
        #"anchor apple generic and identifier "\#(bundleID)" and certificate leaf[subject.OU] = "\#(teamID)""#
    }
}

/// Closed allowlist of EVM wallet slots managed inside `CloakEVMSigner.xpc`.
public enum EVMSignerSlot: String, Codable, CaseIterable, Hashable, Sendable {
    case boundless, venice, surplus, arc, taskmarket, opengradient

    public var baseKeychainService: String {
        switch self {
        case .boundless: "sh.regents.cloak.wallet"
        case .venice: "sh.regents.cloak.venice-wallet"
        case .surplus: "sh.regents.cloak.surplus-wallet"
        case .arc: "sh.regents.cloak.arc-wallet"
        case .taskmarket: "sh.regents.cloak.taskmarket-wallet"
        case .opengradient: "sh.regents.cloak.opengradient-wallet"
        }
    }

    public var keychainLabel: String {
        switch self {
        case .boundless: "Regents Cloak wallet"
        case .venice: "Regents Cloak Venice wallet"
        case .surplus: "Regents Cloak Surplus wallet"
        case .arc: "Regents Cloak Arc wallet"
        case .taskmarket: "Regents Cloak Taskmarket wallet"
        case .opengradient: "Regents Cloak OpenGradient Base wallet"
        }
    }

    public var vaultKindRawValue: String { self == .boundless ? "tempo" : rawValue }

    public var defaultChainID: UInt64 {
        switch self {
        case .boundless: 4217
        case .arc: 5042
        case .venice, .surplus, .taskmarket, .opengradient: 8453
        }
    }

    public func keychainService(isDev: Bool = Places.isDev) -> String { KeychainStore.service(baseKeychainService, isDev: isDev) }
    public func secureEnclaveKeyTag(isDev: Bool = Places.isDev) -> String { "\(keychainService(isDev: isDev)).se-wrap.v1" }
    public static func fromBaseService(_ baseService: String) -> EVMSignerSlot? { allCases.first { $0.baseKeychainService == baseService } }
}

public enum EVMSignerPersonalSignPolicy: String, Codable, Hashable, Sendable {
    case general
    case veniceSignInOnly = "venice_sign_in_only"
}

public enum EVMSignerTypedDataPolicy: String, Codable, Hashable, Sendable {
    case baseUsdcEip3009 = "base_usdc_eip3009"
    case baseUsdcReceiveWithAuth = "base_usdc_receive_with_auth"
    case basePermit2Upto = "base_permit2_upto"
    case baseOpgPermit2Upto = "base_opg_permit2_upto"
}

public struct EVMSignerPingRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String
    public init(version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) { self.version = version; self.requestId = requestId }
}

public struct EVMSignerPingResponse: Codable, Equatable, Sendable {
    public let protocolVersion: Int; public let serviceBundleId: String; public let helperPid: Int32
    public let isolatedProcess: Bool; public let supportedSlots: [EVMSignerSlot]
    public init(protocolVersion: Int, serviceBundleId: String, helperPid: Int32, isolatedProcess: Bool, supportedSlots: [EVMSignerSlot]) {
        self.protocolVersion = protocolVersion; self.serviceBundleId = serviceBundleId; self.helperPid = helperPid
        self.isolatedProcess = isolatedProcess; self.supportedSlots = supportedSlots
    }
}

public struct EVMSignerAddressRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot
    public init(slot: EVMSignerSlot, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) { self.version = version; self.requestId = requestId; self.slot = slot }
}

public struct EVMSignerAddressResponse: Codable, Equatable, Sendable {
    public let slot: EVMSignerSlot; public let address: String?
    public init(slot: EVMSignerSlot, address: String?) { self.slot = slot; self.address = address }
}

public struct EVMSignerCreateWalletRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot
    public init(slot: EVMSignerSlot, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) { self.version = version; self.requestId = requestId; self.slot = slot }
}

public struct EVMSignerImportWalletRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot; public let privateKeyHex: String; public let expectedAddress: String?
    public init(slot: EVMSignerSlot, privateKeyHex: String, expectedAddress: String? = nil, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.slot = slot; self.privateKeyHex = privateKeyHex; self.expectedAddress = expectedAddress
    }
}

public struct EVMSignerCloneWalletRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let sourceSlot: EVMSignerSlot; public let destinationSlot: EVMSignerSlot
    public init(sourceSlot: EVMSignerSlot, destinationSlot: EVMSignerSlot, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.sourceSlot = sourceSlot; self.destinationSlot = destinationSlot
    }
}

public struct EVMSignerProvisionResponse: Codable, Equatable, Sendable {
    public let slot: EVMSignerSlot; public let address: String
    public init(slot: EVMSignerSlot, address: String) { self.slot = slot; self.address = address }
}

public struct EVMSignerSignDigestRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot
    public let digestHex: String; public let purpose: String; public let expectedAddress: String?
    public init(slot: EVMSignerSlot, digestHex: String, purpose: String, expectedAddress: String? = nil, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.slot = slot; self.digestHex = digestHex; self.purpose = purpose; self.expectedAddress = expectedAddress
    }
}

public struct EVMSignerSignPersonalMessageRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot
    public let message: String; public let policy: EVMSignerPersonalSignPolicy; public let expectedAddress: String?
    public init(slot: EVMSignerSlot, message: String, policy: EVMSignerPersonalSignPolicy = .general, expectedAddress: String? = nil, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.slot = slot; self.message = message; self.policy = policy; self.expectedAddress = expectedAddress
    }
}

public struct EVMSignerSignTypedDataRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot
    public let typedDataJSON: String; public let policy: EVMSignerTypedDataPolicy; public let expectedAddress: String?
    public init(slot: EVMSignerSlot, typedDataJSON: String, policy: EVMSignerTypedDataPolicy, expectedAddress: String? = nil, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.slot = slot; self.typedDataJSON = typedDataJSON; self.policy = policy; self.expectedAddress = expectedAddress
    }
}

public struct EVMSignerSignTransactionRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slot: EVMSignerSlot
    public let chainId: UInt64; public let nonce: UInt64; public let maxPriorityFeeWei: String; public let maxFeeWei: String
    public let gasLimit: UInt64; public let to: String; public let valueWei: String; public let dataHex: String
    public let purpose: String; public let expectedAddress: String?
    public init(slot: EVMSignerSlot, chainId: UInt64, nonce: UInt64, maxPriorityFeeWei: String, maxFeeWei: String, gasLimit: UInt64, to: String, valueWei: String, dataHex: String, purpose: String, expectedAddress: String? = nil, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.slot = slot; self.chainId = chainId; self.nonce = nonce
        self.maxPriorityFeeWei = maxPriorityFeeWei; self.maxFeeWei = maxFeeWei; self.gasLimit = gasLimit; self.to = to
        self.valueWei = valueWei; self.dataHex = dataHex; self.purpose = purpose; self.expectedAddress = expectedAddress
    }
}

public struct EVMSignerSignatureResponse: Codable, Equatable, Sendable {
    public let slot: EVMSignerSlot; public let address: String; public let signatureHex: String
    public init(slot: EVMSignerSlot, address: String, signatureHex: String) { self.slot = slot; self.address = address; self.signatureHex = signatureHex }
}

public struct EVMSignerSignedTransactionResponse: Codable, Equatable, Sendable {
    public let slot: EVMSignerSlot; public let address: String; public let rawTxHex: String
    public init(slot: EVMSignerSlot, address: String, rawTxHex: String) { self.slot = slot; self.address = address; self.rawTxHex = rawTxHex }
}

public struct EVMSignerSealRecoveryVaultRequest: Codable, Equatable, Sendable {
    public let version: Int; public let requestId: String; public let slots: [EVMSignerSlot]; public let passphrase: String; public let rounds: UInt32
    public init(slots: [EVMSignerSlot], passphrase: String, rounds: UInt32 = 600_000, version: Int = EVMSignerXPCConstants.protocolVersion, requestId: String = UUID().uuidString) {
        self.version = version; self.requestId = requestId; self.slots = slots; self.passphrase = passphrase; self.rounds = rounds
    }
}

public struct EVMSignerSealedSlotSummary: Codable, Equatable, Sendable {
    public let slot: EVMSignerSlot; public let address: String
    public init(slot: EVMSignerSlot, address: String) { self.slot = slot; self.address = address }
}

public struct EVMSignerSealRecoveryVaultResponse: Codable, Equatable, Sendable {
    public let vaultDataBase64: String; public let included: [EVMSignerSealedSlotSummary]
    public init(vaultDataBase64: String, included: [EVMSignerSealedSlotSummary]) { self.vaultDataBase64 = vaultDataBase64; self.included = included }
}

public enum EVMSignerError: Error, LocalizedError, Codable, Equatable, Sendable {
    case invalidRequest(String)
    case policyViolation(String)
    case unauthorizedClient(String)
    case walletNotFound(EVMSignerSlot)
    case walletAlreadyExists(EVMSignerSlot)
    case addressMismatch(expected: String, actual: String)
    case keychainFailure(OSStatus)
    case signingFailure(String)
    case serviceUnavailable(String)

    public var errorDescription: String? {
        switch self {
        case .invalidRequest(let d), .policyViolation(let d), .unauthorizedClient(let d), .signingFailure(let d), .serviceUnavailable(let d): d
        case .walletNotFound(let s): "No EVM wallet exists for slot \(s.rawValue)."
        case .walletAlreadyExists(let s): "An EVM wallet already exists for slot \(s.rawValue)."
        case .addressMismatch(let e, let a): "Wallet address mismatch: expected \(e), found \(a)."
        case .keychainFailure(let st): "Keychain operation failed (status \(st))."
        }
    }

    public var nsError: NSError {
        var info: [String: Any] = [NSLocalizedDescriptionKey: errorDescription ?? "EVM signer error"]
        if let encoded = try? JSONEncoder().encode(self) { info["cloakEVMSignerError"] = encoded }
        return NSError(domain: EVMSignerXPCConstants.errorDomain, code: 1000, userInfo: info)
    }

    public static func from(_ error: NSError) -> EVMSignerError {
        if error.domain == EVMSignerXPCConstants.errorDomain,
           let raw = error.userInfo["cloakEVMSignerError"] as? Data,
           let decoded = try? JSONDecoder().decode(EVMSignerError.self, from: raw) {
            return decoded
        }
        return .serviceUnavailable(error.localizedDescription)
    }
}

/// Strict XPC interface carrying ONLY versioned JSON `Data` payloads and `NSError`. Raw private keys never leave XPC.
@objc(CloakEVMSignerXPCProtocol)
public protocol EVMSignerXPCProtocol {
    func ping(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func walletAddress(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func createWallet(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func importWallet(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func cloneWallet(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func signDigest(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func signPersonalMessage(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func signTypedData(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func signTransaction(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
    func sealRecoveryVault(_ requestData: Data, withReply reply: @escaping @Sendable (Data?, NSError?) -> Void)
}

public enum EVMSignerXPCInterface {
    public static func makeInterface() -> NSXPCInterface { NSXPCInterface(with: EVMSignerXPCProtocol.self) }
}
