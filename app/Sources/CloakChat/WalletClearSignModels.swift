import Foundation

public enum ClearSignRiskSeverity: String, Codable, Equatable, Comparable, Sendable {
    case info
    case warning
    case high
    case critical

    private var rank: Int {
        switch self {
        case .info: 0
        case .warning: 1
        case .high: 2
        case .critical: 3
        }
    }

    public static func < (lhs: Self, rhs: Self) -> Bool {
        lhs.rank < rhs.rank
    }
}

public struct ClearSignRiskFlag: Codable, Equatable, Sendable, Identifiable {
    public let severity: ClearSignRiskSeverity
    public let code: String
    public let title: String
    public let detail: String

    public var id: String { "\(code):\(title)" }

    public init(
        severity: ClearSignRiskSeverity,
        code: String,
        title: String,
        detail: String
    ) {
        self.severity = severity
        self.code = code
        self.title = title
        self.detail = detail
    }
}

public struct ClearSignUnsignedTx: ShieldedRPCModel, Equatable, Sendable {
    public var chainId: UInt64
    public var nonce: UInt64
    public var maxPriorityFeePerGasWei: String
    public var maxFeePerGasWei: String
    public var gasLimit: UInt64
    public var to: String
    public var valueWei: String
    public var dataHex: String
    public var from: String?
    public var ensName: String?

    public init(
        chainId: UInt64,
        nonce: UInt64,
        maxPriorityFeePerGasWei: String = "100000000",
        maxFeePerGasWei: String = "2000000000",
        gasLimit: UInt64 = 65_000,
        to: String,
        valueWei: String = "0",
        dataHex: String = "0x",
        from: String? = nil,
        ensName: String? = nil
    ) {
        self.chainId = chainId
        self.nonce = nonce
        self.maxPriorityFeePerGasWei = maxPriorityFeePerGasWei
        self.maxFeePerGasWei = maxFeePerGasWei
        self.gasLimit = gasLimit
        self.to = to
        self.valueWei = valueWei
        self.dataHex = dataHex
        self.from = from
        self.ensName = ensName
    }
}

public struct ClearSignDecodedIntent: ShieldedRPCModel, Equatable, Sendable {
    public let `protocol`: String
    public let action: String
    public let summary: String
    public let selectorHex: String
    public let target: String
    public let targetLabel: String?
    public let spenderOrRecipient: String?
    public let tokenSymbol: String?
    public let amountRaw: String?
    public let amountFormatted: String?
    public let verifiedDescriptor: Bool
    public let blindCalldataWarning: Bool
    public let subcalls: [ClearSignDecodedIntent]?

    public init(
        protocol: String,
        action: String,
        summary: String,
        selectorHex: String,
        target: String,
        targetLabel: String? = nil,
        spenderOrRecipient: String? = nil,
        tokenSymbol: String? = nil,
        amountRaw: String? = nil,
        amountFormatted: String? = nil,
        verifiedDescriptor: Bool,
        blindCalldataWarning: Bool,
        subcalls: [ClearSignDecodedIntent]? = nil
    ) {
        self.protocol = `protocol`
        self.action = action
        self.summary = summary
        self.selectorHex = selectorHex
        self.target = target
        self.targetLabel = targetLabel
        self.spenderOrRecipient = spenderOrRecipient
        self.tokenSymbol = tokenSymbol
        self.amountRaw = amountRaw
        self.amountFormatted = amountFormatted
        self.verifiedDescriptor = verifiedDescriptor
        self.blindCalldataWarning = blindCalldataWarning
        self.subcalls = subcalls
    }
}

public struct ClearSignHumanIntent: ShieldedRPCModel, Equatable, Sendable {
    public let actionSummary: String
    public let chainId: UInt64
    public let recipientDisplay: String
    public let assetSymbol: String
    public let amountDecimal: String
    public let maxNetworkFeeWei: String
    public let protocolProfileId: String
    public let cryptoPosture: ShieldedCryptoPosture?

    public init(
        actionSummary: String,
        chainId: UInt64,
        recipientDisplay: String,
        assetSymbol: String,
        amountDecimal: String,
        maxNetworkFeeWei: String,
        protocolProfileId: String,
        cryptoPosture: ShieldedCryptoPosture? = nil
    ) {
        self.actionSummary = actionSummary
        self.chainId = chainId
        self.recipientDisplay = recipientDisplay
        self.assetSymbol = assetSymbol
        self.amountDecimal = amountDecimal
        self.maxNetworkFeeWei = maxNetworkFeeWei
        self.protocolProfileId = protocolProfileId
        self.cryptoPosture = cryptoPosture
    }
}

public struct ClearSignReviewBinding: ShieldedRPCModel, Equatable, Sendable {
    public let chainId: UInt64
    public let txSigningHashHex: String
    public let txFieldsDigestHex: String
    public let localClearSigningDigestHex: String
    public let humanIntent: ClearSignHumanIntent

    public init(
        chainId: UInt64,
        txSigningHashHex: String,
        txFieldsDigestHex: String,
        localClearSigningDigestHex: String,
        humanIntent: ClearSignHumanIntent
    ) {
        self.chainId = chainId
        self.txSigningHashHex = txSigningHashHex
        self.txFieldsDigestHex = txFieldsDigestHex
        self.localClearSigningDigestHex = localClearSigningDigestHex
        self.humanIntent = humanIntent
    }
}

public struct ClearSignSimulationReport: ShieldedRPCModel, Equatable, Sendable {
    public let status: String
    public let routedViaTor: Bool
    public let recipientIsContract: Bool?
    public let ensResolvedAddress: String?
    public let revertReason: String?
    public let tokenBalanceRaw: String?
    public let currentAllowanceRaw: String?
    public let outflowSummary: String

    public init(
        status: String,
        routedViaTor: Bool,
        recipientIsContract: Bool? = nil,
        ensResolvedAddress: String? = nil,
        revertReason: String? = nil,
        tokenBalanceRaw: String? = nil,
        currentAllowanceRaw: String? = nil,
        outflowSummary: String
    ) {
        self.status = status
        self.routedViaTor = routedViaTor
        self.recipientIsContract = recipientIsContract
        self.ensResolvedAddress = ensResolvedAddress
        self.revertReason = revertReason
        self.tokenBalanceRaw = tokenBalanceRaw
        self.currentAllowanceRaw = currentAllowanceRaw
        self.outflowSummary = outflowSummary
    }
}

public struct ClearSignPreviewRequest: ShieldedRPCModel, Equatable, Sendable {
    public let tx: ClearSignUnsignedTx
    public let simulate: Bool
    public let ownerBalanceRaw: String?
    public let securityProfile: String?

    public init(
        tx: ClearSignUnsignedTx,
        simulate: Bool = false,
        ownerBalanceRaw: String? = nil,
        securityProfile: String? = nil
    ) {
        self.tx = tx
        self.simulate = simulate
        self.ownerBalanceRaw = ownerBalanceRaw
        self.securityProfile = securityProfile
    }
}

public struct ClearSignPreviewResponse: ShieldedRPCModel, Equatable, Sendable {
    public let decoded: ClearSignDecodedIntent
    public let risks: [ClearSignRiskFlag]
    public let binding: ClearSignReviewBinding
    public let simulation: ClearSignSimulationReport?
    public let requiresExplicitRiskAck: Bool

    public init(
        decoded: ClearSignDecodedIntent,
        risks: [ClearSignRiskFlag],
        binding: ClearSignReviewBinding,
        simulation: ClearSignSimulationReport? = nil,
        requiresExplicitRiskAck: Bool
    ) {
        self.decoded = decoded
        self.risks = risks
        self.binding = binding
        self.simulation = simulation
        self.requiresExplicitRiskAck = requiresExplicitRiskAck
    }
}

public struct WalletAllowanceTargetSpec: ShieldedRPCModel, Equatable, Sendable {
    public let token: String
    public let spender: String
    public let spenderLabel: String?

    public init(token: String, spender: String, spenderLabel: String? = nil) {
        self.token = token
        self.spender = spender
        self.spenderLabel = spenderLabel
    }
}

public struct WalletAllowanceScanRequest: ShieldedRPCModel, Equatable, Sendable {
    public let owner: String?
    public let targets: [WalletAllowanceTargetSpec]
    public let securityProfile: String?

    public init(
        owner: String? = nil,
        targets: [WalletAllowanceTargetSpec] = [],
        securityProfile: String? = nil
    ) {
        self.owner = owner
        self.targets = targets
        self.securityProfile = securityProfile
    }
}

public struct WalletAllowanceEntry: ShieldedRPCModel, Equatable, Sendable, Identifiable {
    public let chainId: UInt64
    public let token: String
    public let tokenSymbol: String
    public let tokenDecimals: UInt8
    public let spender: String
    public let spenderLabel: String
    public let allowanceRaw: String
    public let allowanceFormatted: String
    public let isUnlimited: Bool
    public let ownerBalanceRaw: String?

    public var id: String {
        "\(chainId):\(token.lowercased()):\(spender.lowercased())"
    }

    public init(
        chainId: UInt64,
        token: String,
        tokenSymbol: String,
        tokenDecimals: UInt8,
        spender: String,
        spenderLabel: String,
        allowanceRaw: String,
        allowanceFormatted: String,
        isUnlimited: Bool,
        ownerBalanceRaw: String? = nil
    ) {
        self.chainId = chainId
        self.token = token
        self.tokenSymbol = tokenSymbol
        self.tokenDecimals = tokenDecimals
        self.spender = spender
        self.spenderLabel = spenderLabel
        self.allowanceRaw = allowanceRaw
        self.allowanceFormatted = allowanceFormatted
        self.isUnlimited = isUnlimited
        self.ownerBalanceRaw = ownerBalanceRaw
    }
}

public struct WalletAllowanceScanResponse: ShieldedRPCModel, Equatable, Sendable {
    public let chainId: UInt64
    public let owner: String
    public let routedViaTor: Bool
    public let allowances: [WalletAllowanceEntry]
}

public struct WalletAllowanceRevokeBuildRequest: ShieldedRPCModel, Equatable, Sendable {
    public let chainId: UInt64
    public let token: String
    public let spender: String
    public let nonce: UInt64
    public let gasLimit: UInt64
    public let maxFeePerGasWei: String
    public let maxPriorityFeePerGasWei: String
    public let from: String?
    public let simulate: Bool
    public let securityProfile: String?

    public init(
        chainId: UInt64,
        token: String,
        spender: String,
        nonce: UInt64 = 0,
        gasLimit: UInt64 = 65_000,
        maxFeePerGasWei: String = "2000000000",
        maxPriorityFeePerGasWei: String = "100000000",
        from: String? = nil,
        simulate: Bool = false,
        securityProfile: String? = nil
    ) {
        self.chainId = chainId
        self.token = token
        self.spender = spender
        self.nonce = nonce
        self.gasLimit = gasLimit
        self.maxFeePerGasWei = maxFeePerGasWei
        self.maxPriorityFeePerGasWei = maxPriorityFeePerGasWei
        self.from = from
        self.simulate = simulate
        self.securityProfile = securityProfile
    }
}

public struct WalletAllowanceRevokeBuildResponse: ShieldedRPCModel, Equatable, Sendable {
    public let tx: ClearSignUnsignedTx
    public let preview: ClearSignPreviewResponse
}

public struct SafeTxInputModel: ShieldedRPCModel, Equatable, Sendable {
    public let chainId: UInt64
    public let safeAddress: String
    public let to: String
    public let valueWei: String
    public let dataHex: String
    public let operation: UInt8
    public let safeTxGas: String
    public let baseGas: String
    public let gasPrice: String
    public let gasToken: String
    public let refundReceiver: String
    public let nonce: UInt64

    public init(
        chainId: UInt64,
        safeAddress: String,
        to: String,
        valueWei: String = "0",
        dataHex: String = "0x",
        operation: UInt8 = 0,
        safeTxGas: String = "0",
        baseGas: String = "0",
        gasPrice: String = "0",
        gasToken: String = "0x0000000000000000000000000000000000000000",
        refundReceiver: String = "0x0000000000000000000000000000000000000000",
        nonce: UInt64 = 0
    ) {
        self.chainId = chainId
        self.safeAddress = safeAddress
        self.to = to
        self.valueWei = valueWei
        self.dataHex = dataHex
        self.operation = operation
        self.safeTxGas = safeTxGas
        self.baseGas = baseGas
        self.gasPrice = gasPrice
        self.gasToken = gasToken
        self.refundReceiver = refundReceiver
        self.nonce = nonce
    }
}

public struct SafeAllowedTargetSelector: ShieldedRPCModel, Equatable, Sendable {
    public let target: String
    public let selectorHex: String

    public init(target: String, selectorHex: String) {
        self.target = target
        self.selectorHex = selectorHex
    }
}

public struct ZodiacDailyCapPolicyModel: ShieldedRPCModel, Equatable, Sendable {
    public let token: String
    public let dailyLimitRaw: String
    public let spentTodayRaw: String
    public let allowedTargets: [SafeAllowedTargetSelector]
    public let forbidDelegatecall: Bool
    public let forbidUnlimitedApproval: Bool

    public init(
        token: String,
        dailyLimitRaw: String,
        spentTodayRaw: String,
        allowedTargets: [SafeAllowedTargetSelector] = [],
        forbidDelegatecall: Bool = true,
        forbidUnlimitedApproval: Bool = true
    ) {
        self.token = token
        self.dailyLimitRaw = dailyLimitRaw
        self.spentTodayRaw = spentTodayRaw
        self.allowedTargets = allowedTargets
        self.forbidDelegatecall = forbidDelegatecall
        self.forbidUnlimitedApproval = forbidUnlimitedApproval
    }
}

public struct SafeSocialRecoveryModel: ShieldedRPCModel, Equatable, Sendable {
    public let guardians: [String]
    public let threshold: UInt32
    public let delaySeconds: UInt64

    public init(guardians: [String], threshold: UInt32, delaySeconds: UInt64) {
        self.guardians = guardians
        self.threshold = threshold
        self.delaySeconds = delaySeconds
    }
}

public struct SafePolicyDecisionModel: ShieldedRPCModel, Equatable, Sendable {
    public let allowedWithinDailyCap: Bool
    public let requiresOwnerQuorum: Bool
    public let blocked: Bool
    public let signerTier: String
    public let reason: String?
}

public struct SafeTxPreviewRequest: ShieldedRPCModel, Equatable, Sendable {
    public let safeTx: SafeTxInputModel
    public let policy: ZodiacDailyCapPolicyModel?
    public let recovery: SafeSocialRecoveryModel?

    public init(
        safeTx: SafeTxInputModel,
        policy: ZodiacDailyCapPolicyModel? = nil,
        recovery: SafeSocialRecoveryModel? = nil
    ) {
        self.safeTx = safeTx
        self.policy = policy
        self.recovery = recovery
    }
}

public struct SafeTxPreviewResponse: ShieldedRPCModel, Equatable, Sendable {
    public let domainSeparatorHex: String
    public let structHashHex: String
    public let safeTxHashHex: String
    public let decoded: ClearSignDecodedIntent
    public let risks: [ClearSignRiskFlag]
    public let binding: ClearSignReviewBinding
    public let policyDecision: SafePolicyDecisionModel?
    public let requiresExplicitRiskAck: Bool
}

public struct HardwareSignTxRequest: ShieldedRPCModel, Equatable, Sendable {
    public let vendor: String
    public let model: String
    public let transport: String
    public let firmwareVersion: String
    public let appVersion: String?
    public let accountIndex: UInt32
    public let deviceAddress: String
    public let binding: ClearSignReviewBinding
    public let tx: ClearSignUnsignedTx?
    public let safeTx: SafeTxInputModel?
    public let signatureHex: String?

    public init(
        vendor: String,
        model: String,
        transport: String = "usb_hid",
        firmwareVersion: String,
        appVersion: String? = nil,
        accountIndex: UInt32 = 0,
        deviceAddress: String,
        binding: ClearSignReviewBinding,
        tx: ClearSignUnsignedTx? = nil,
        safeTx: SafeTxInputModel? = nil,
        signatureHex: String? = nil
    ) {
        self.vendor = vendor
        self.model = model
        self.transport = transport
        self.firmwareVersion = firmwareVersion
        self.appVersion = appVersion
        self.accountIndex = accountIndex
        self.deviceAddress = deviceAddress
        self.binding = binding
        self.tx = tx
        self.safeTx = safeTx
        self.signatureHex = signatureHex
    }
}

public struct HardwareSignTxResponse: ShieldedRPCModel, Equatable, Sendable {
    public let vendor: String
    public let model: String
    public let transport: String
    public let derivationPath: String
    public let signingKind: String
    public let signingHashHex: String
    public let reviewBindingDigestHex: String
    public let hidPacketsHex: [String]
    public let signatureVerified: Bool
    public let verifiedSigner: String?
    public let disclosureSummary: String
}

public enum WalletSignerMethod: String, CaseIterable, Identifiable, Sendable {
    case eoaTouchID
    case safeSecureEnclave
    case usbHardware

    public var id: Self { self }

    public var title: String {
        switch self {
        case .eoaTouchID: "Touch ID (This Mac)"
        case .safeSecureEnclave: "Safe Vault (Secure Enclave)"
        case .usbHardware: "USB Hardware (Ledger / Trezor)"
        }
    }
}

public struct WalletDeFiModuleDescriptor: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let summary: String
    public let statusLabel: String
    public let isActive: Bool

    public static let catalog: [Self] = [
        .init(
            id: "allowance-revoker",
            title: "Token Allowances",
            summary:
                "Inspect active ERC-20 spending approvals over Tor and verify clear-signed revoke plans (on-chain broadcast not yet enabled).",
            statusLabel: "Live scan · preview revoke",
            isActive: true
        ),
        .init(
            id: "morpho",
            title: "Morpho Earn & Borrow",
            summary: "Atomic exact-amount approve + vault supply via Safe MultiSendCallOnly.",
            statusLabel: "Planned",
            isActive: false
        ),
        .init(
            id: "stake-eth",
            title: "Stake ETH",
            summary: "Direct native staking with Clear-Signing review and pre-sign simulation.",
            statusLabel: "Planned",
            isActive: false
        ),
        .init(
            id: "cow-orders",
            title: "CoW Standing Orders",
            summary: "TWAP, daily DCA, and stop-loss orders with ComposableCoW Clear-Signing.",
            statusLabel: "Planned",
            isActive: false
        ),
        .init(
            id: "ens-manager",
            title: "ENS Manager",
            summary: "Tor-routed ENS resolution and reverse primary name updates.",
            statusLabel: "Planned",
            isActive: false
        ),
    ]
}

public enum WalletClearSignGuard {
    public static func txFieldsDigestHex(for tx: ClearSignUnsignedTx) -> String? {
        guard tx.chainId > 0,
              tx.gasLimit >= 21_000,
              case .valid = ShieldedEIP55.validate(tx.to),
              let toBytes = decodeHex(tx.to),
              toBytes.count == 20,
              let dataBytes = decodeHex(tx.dataHex),
              let tipBytes = decodeDecimalBigEndian(tx.maxPriorityFeePerGasWei, byteCount: 16),
              let maxFeeBytes = decodeDecimalBigEndian(tx.maxFeePerGasWei, byteCount: 16),
              let valueBytes = decodeDecimalBigEndian(tx.valueWei, byteCount: 32)
        else {
            return nil
        }

        var preimage = Data("cloak/eip1559-fields/v1:".utf8)
        for field in [tx.chainId, tx.nonce] {
            var bigEndian = field.bigEndian
            withUnsafeBytes(of: &bigEndian) { preimage.append(contentsOf: $0) }
        }
        preimage.append(contentsOf: tipBytes)
        preimage.append(contentsOf: maxFeeBytes)

        var gasLimitBE = tx.gasLimit.bigEndian
        withUnsafeBytes(of: &gasLimitBE) { preimage.append(contentsOf: $0) }

        preimage.append(contentsOf: toBytes)
        preimage.append(contentsOf: valueBytes)
        preimage.append(contentsOf: ShieldedEIP55.keccak256(Data(dataBytes)))

        let digest = ShieldedEIP55.keccak256(preimage)
        return "0x" + digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func isMutated(
        tx: ClearSignUnsignedTx,
        against binding: ClearSignReviewBinding
    ) -> Bool {
        if tx.chainId != binding.chainId {
            return true
        }
        guard let digest = txFieldsDigestHex(for: tx) else {
            return true
        }
        return digest.caseInsensitiveCompare(binding.txFieldsDigestHex) != .orderedSame
    }

    public static func highestRisk(in preview: ClearSignPreviewResponse) -> ClearSignRiskSeverity? {
        preview.risks.map(\.severity).max()
    }

    public static func approveDisabledReason(
        preview: ClearSignPreviewResponse,
        tx: ClearSignUnsignedTx,
        isOffline: Bool,
        riskAcknowledged: Bool
    ) -> String? {
        if isOffline {
            return "Offline mode is active — network signing is paused."
        }
        if isMutated(tx: tx, against: preview.binding) {
            return "Transaction changed after review. Close and re-verify before confirming."
        }
        if preview.requiresExplicitRiskAck && !riskAcknowledged {
            return "Confirm that you understand the safety warning above first."
        }
        return nil
    }

    public static func canApprove(
        preview: ClearSignPreviewResponse,
        tx: ClearSignUnsignedTx,
        isOffline: Bool,
        riskAcknowledged: Bool
    ) -> Bool {
        approveDisabledReason(
            preview: preview,
            tx: tx,
            isOffline: isOffline,
            riskAcknowledged: riskAcknowledged
        ) == nil
    }

    public static func decodeHex(_ raw: String) -> [UInt8]? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed.caseInsensitiveCompare("0x") == .orderedSame {
            return []
        }
        guard trimmed.hasPrefix("0x") || trimmed.hasPrefix("0X") else {
            return nil
        }

        let hexBytes = Array(trimmed.dropFirst(2).utf8)
        guard hexBytes.count.isMultiple(of: 2) else {
            return nil
        }

        var out: [UInt8] = []
        out.reserveCapacity(hexBytes.count / 2)
        for index in stride(from: 0, to: hexBytes.count, by: 2) {
            guard let hi = hexNibble(hexBytes[index]),
                  let lo = hexNibble(hexBytes[index + 1])
            else {
                return nil
            }
            out.append((hi << 4) | lo)
        }
        return out
    }

    private static func hexNibble(_ byte: UInt8) -> UInt8? {
        switch byte {
        case 48...57: byte - 48
        case 65...70: byte - 55
        case 97...102: byte - 87
        default: nil
        }
    }

    private static func decodeDecimalBigEndian(_ raw: String, byteCount: Int) -> [UInt8]? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.utf8.allSatisfy((48...57).contains) else {
            return nil
        }

        var bytes = [UInt8](repeating: 0, count: byteCount)
        for ch in trimmed.utf8 {
            var carry = UInt16(ch - 48)
            for idx in stride(from: byteCount - 1, through: 0, by: -1) {
                let value = UInt16(bytes[idx]) * 10 + carry
                bytes[idx] = UInt8(value & 0xFF)
                carry = value >> 8
            }
            if carry != 0 {
                return nil
            }
        }
        return bytes
    }
}
