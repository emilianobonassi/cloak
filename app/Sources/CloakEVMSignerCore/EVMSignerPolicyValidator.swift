import Foundation

/// Fail-closed request and policy validation executed inside `CloakEVMSigner.xpc`
/// BEFORE touching Keychain or secp256k1 signing primitives.
public enum EVMSignerPolicyValidator: Sendable {
    public static let baseChainID: UInt64 = 8453
    public static let baseUSDCContract = "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"
    public static let basePermit2Contract = "0x000000000022D473030F116dDEE9F6B43aC78BA3"
    public static let baseUptoPermit2Proxy = "0x4020A4f3b7b90ccA423B9fabCc0CE57C6C240002"
    public static let minVaultPassphraseLength = 12
    public static let minVaultRounds: UInt32 = 100_000
    public static let maxVaultRounds: UInt32 = 5_000_000

    public static func validateEnvelope(version: Int, requestId: String) throws(EVMSignerError) {
        guard version == EVMSignerXPCConstants.protocolVersion else {
            throw .invalidRequest("Unsupported XPC protocol version \(version).")
        }
        let trimmed = requestId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              trimmed.utf8.count <= EVMSignerXPCConstants.maxRequestIDLength,
              trimmed.unicodeScalars.allSatisfy({ $0.isASCII && $0.value >= 0x21 && $0.value <= 0x7E })
        else {
            throw .invalidRequest("Request ID must be 1–\(EVMSignerXPCConstants.maxRequestIDLength) printable ASCII characters.")
        }
    }

    public static func isValidEVMAddress(_ address: String) -> Bool {
        guard address.hasPrefix("0x"), address.count == 42 else { return false }
        return address.dropFirst(2).utf8.allSatisfy(isHexDigit)
    }

    public static func normalizeFixedHex(_ raw: String, byteCount: Int, label: String) throws(EVMSignerError) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = (trimmed.hasPrefix("0x") || trimmed.hasPrefix("0X")) ? String(trimmed.dropFirst(2)) : trimmed
        guard body.count == byteCount * 2, body.utf8.allSatisfy(isHexDigit) else {
            throw .invalidRequest("\(label) must be exactly \(byteCount) hex-encoded bytes.")
        }
        return body.lowercased()
    }

    public static func validateOptionalExpectedAddress(_ address: String?) throws(EVMSignerError) {
        guard let address else { return }
        guard isValidEVMAddress(address) else {
            throw .invalidRequest("Expected wallet address must be a valid 0x-prefixed 40-hex EVM address.")
        }
    }

    public static func validate(_ req: EVMSignerPingRequest) throws(EVMSignerError) {
        try validateEnvelope(version: req.version, requestId: req.requestId)
    }

    public static func validate(_ req: EVMSignerAddressRequest) throws(EVMSignerError) {
        try validateEnvelope(version: req.version, requestId: req.requestId)
    }

    public static func validate(_ req: EVMSignerCreateWalletRequest) throws(EVMSignerError) {
        try validateEnvelope(version: req.version, requestId: req.requestId)
    }

    public static func validate(_ req: EVMSignerImportWalletRequest) throws(EVMSignerError) -> String {
        try validateEnvelope(version: req.version, requestId: req.requestId)
        try validateOptionalExpectedAddress(req.expectedAddress)
        let normalizedHex = try normalizeFixedHex(req.privateKeyHex, byteCount: 32, label: "Private key")
        guard normalizedHex.contains(where: { $0 != "0" }) else {
            throw .invalidRequest("Private key cannot be all zeroes.")
        }
        return normalizedHex
    }

    public static func validate(_ req: EVMSignerSignDigestRequest) throws(EVMSignerError) -> String {
        try validateEnvelope(version: req.version, requestId: req.requestId)
        try validateOptionalExpectedAddress(req.expectedAddress)
        let purpose = req.purpose.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !purpose.isEmpty, purpose.utf8.count <= EVMSignerXPCConstants.maxPurposeLength else {
            throw .policyViolation("Signing digest requires a non-empty audit purpose (max \(EVMSignerXPCConstants.maxPurposeLength) bytes).")
        }
        return try normalizeFixedHex(req.digestHex, byteCount: 32, label: "Signing digest")
    }

    public static func validate(_ req: EVMSignerSignPersonalMessageRequest) throws(EVMSignerError) {
        try validateEnvelope(version: req.version, requestId: req.requestId)
        try validateOptionalExpectedAddress(req.expectedAddress)
        let byteCount = req.message.utf8.count
        guard byteCount > 0, byteCount <= EVMSignerXPCConstants.maxPersonalMessageBytes else {
            throw .policyViolation("Personal message size must be between 1 and \(EVMSignerXPCConstants.maxPersonalMessageBytes) bytes.")
        }
        if req.policy == .veniceSignInOnly {
            guard req.message.hasPrefix(EVMSignerXPCConstants.veniceSignInPrefix) else {
                throw .policyViolation("Refused personal_sign: message does not match Venice SIWX sign-in policy.")
            }
        }
    }

    public static func validate(_ req: EVMSignerSignTypedDataRequest) throws(EVMSignerError) {
        try validateEnvelope(version: req.version, requestId: req.requestId)
        try validateOptionalExpectedAddress(req.expectedAddress)
        let rawBytes = Data(req.typedDataJSON.utf8)
        guard !rawBytes.isEmpty, rawBytes.count <= EVMSignerXPCConstants.maxTypedDataBytes else {
            throw .policyViolation("Typed data payload size must be between 1 and \(EVMSignerXPCConstants.maxTypedDataBytes) bytes.")
        }
        guard let root = try? JSONSerialization.jsonObject(with: rawBytes) as? [String: Any],
              let primaryType = root["primaryType"] as? String,
              let domain = root["domain"] as? [String: Any],
              let _ = root["types"] as? [String: Any],
              let message = root["message"] as? [String: Any]
        else {
            throw .invalidRequest("Typed data must be a valid EIP-712 JSON object with types, domain, primaryType, and message.")
        }

        let chainID = parseUInt64(domain["chainId"])
        let verifyingContract = (domain["verifyingContract"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let domainName = (domain["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)

        switch req.policy {
        case .baseUsdcEip3009:
            let domainVersion = (domain["version"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
            guard primaryType == "TransferWithAuthorization",
                  chainID == baseChainID,
                  domainName == "USD Coin",
                  domainVersion == "2",
                  let verifyingContract,
                  verifyingContract.caseInsensitiveCompare(baseUSDCContract) == .orderedSame
            else {
                throw .policyViolation("Typed data violates Base USDC EIP-3009 domain policy.")
            }
            guard let to = message["to"] as? String,
                  isValidEVMAddress(to),
                  to.caseInsensitiveCompare("0x0000000000000000000000000000000000000000") != .orderedSame,
                  let from = message["from"] as? String,
                  isValidEVMAddress(from),
                  let value = parseUInt64(message["value"]), value > 0
            else {
                throw .policyViolation("Base USDC EIP-3009 message has invalid sender, recipient, or zero value.")
            }

        case .basePermit2Upto:
            guard primaryType == "PermitWitnessTransferFrom",
                  chainID == baseChainID,
                  domainName == "Permit2",
                  let verifyingContract,
                  verifyingContract.caseInsensitiveCompare(basePermit2Contract) == .orderedSame
            else {
                throw .policyViolation("Typed data violates Base Permit2 domain policy.")
            }
            guard let permitted = message["permitted"] as? [String: Any],
                  let token = permitted["token"] as? String,
                  token.caseInsensitiveCompare(baseUSDCContract) == .orderedSame,
                  let amount = parseUInt64(permitted["amount"]), amount > 0,
                  let spender = message["spender"] as? String,
                  spender.caseInsensitiveCompare(baseUptoPermit2Proxy) == .orderedSame,
                  let witness = message["witness"] as? [String: Any],
                  let to = witness["to"] as? String, isValidEVMAddress(to),
                  let facilitator = witness["facilitator"] as? String, isValidEVMAddress(facilitator)
            else {
                throw .policyViolation("Base Permit2 message has invalid token, amount, spender, or witness.")
            }
        }
    }

    public static func validate(_ req: EVMSignerSealRecoveryVaultRequest) throws(EVMSignerError) {
        try validateEnvelope(version: req.version, requestId: req.requestId)
        guard !req.slots.isEmpty else {
            throw .invalidRequest("Recovery vault export requires at least one wallet slot.")
        }
        guard Set(req.slots).count == req.slots.count else {
            throw .invalidRequest("Recovery vault export slots must not contain duplicates.")
        }
        guard req.passphrase.trimmingCharacters(in: .whitespacesAndNewlines).count >= minVaultPassphraseLength else {
            throw .policyViolation("Use a recovery passphrase of at least \(minVaultPassphraseLength) characters.")
        }
        guard (minVaultRounds...maxVaultRounds).contains(req.rounds) else {
            throw .policyViolation("KDF rounds must be between \(minVaultRounds) and \(maxVaultRounds).")
        }
    }

    private static func isHexDigit(_ byte: UInt8) -> Bool {
        (48...57).contains(byte) || (65...70).contains(byte) || (97...102).contains(byte)
    }

    private static func parseUInt64(_ raw: Any?) -> UInt64? {
        if let n = raw as? NSNumber { return n.uint64Value }
        if let s = raw as? String { return UInt64(s.trimmingCharacters(in: .whitespacesAndNewlines)) }
        return nil
    }
}
