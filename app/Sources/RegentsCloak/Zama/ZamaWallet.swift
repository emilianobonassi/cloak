#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import CryptoKit
import Foundation
import Security

enum ZamaWorkspaceTab: String, CaseIterable, Identifiable, Sendable {
    case assets = "Assets"
    case access = "Access"
    case activity = "Activity"
    var id: Self { self }
}

struct ZamaEgressDTO: Codable, Equatable, Sendable {
    let allowed: Bool
    let useTor: Bool
    let code: String
    let reason: String?
    let identityPrivacyCaveat: String
    let telemetryDisabled: Bool
}

struct ZamaCuratedAssetDTO: Codable, Equatable, Identifiable, Sendable {
    let assetId: String
    let displayName: String
    let confidentialSymbol: String
    let underlyingSymbol: String
    let underlyingAddress: String
    let decimals: UInt8
    let network: String
    let verifiedWrapperAddress: String?
    let verificationStatus: String
    var id: String { assetId }
}

struct ZamaDeploymentDTO: Codable, Equatable, Sendable {
    let network: String
    let chainId: UInt64
    let registrySource: String
    let wrapperRegistryAddress: String?
    let defaultChainRpcUrl: String
    let defaultFheRpcUrl: String
    let defaultRelayerUrl: String
    let requiresRelayerApiKey: Bool
    let telemetryMode: String
    let curatedAssets: [ZamaCuratedAssetDTO]
}

struct ZamaObserverPolicyDTO: Codable, Equatable, Sendable {
    let state: String
    let observerAddress: String?
    let checkedAtBlock: UInt64?
    let checkedAtRfc3339: String?
    let reason: String?
    let holderRevocable: Bool

    var summaryText: String {
        switch state {
        case "noneDetected":
            if let blk = checkedAtBlock {
                return "No wrapper observer detected (block \(blk))"
            }
            return "No wrapper observer detected"
        case "appointed":
            return "Wrapper-appointed observer \(observerAddress ?? "unknown") (managed by token owner)"
        default:
            return "Unknown (\(reason ?? "onchain observer check unavailable"))"
        }
    }
}

struct ZamaVerifiedWrapperDTO: Codable, Equatable, Identifiable, Sendable {
    let network: String
    let underlyingAddress: String
    let wrapperAddress: String
    let verificationStatus: String
    let observerPolicy: ZamaObserverPolicyDTO
    let checkedAt: String
    var id: String { "\(network):\(underlyingAddress.lowercased())" }
}

struct ZamaDecryptionScopeDTO: Codable, Equatable, Sendable {
    let kind: String
    let wrapperAddress: String?
    var displayLabel: String {
        kind == "wildcardAllContracts"
            ? "All confidential token contracts (wildcard)"
            : (wrapperAddress ?? "Specific token wrapper")
    }
}

struct ZamaDecryptionGrantDTO: Codable, Equatable, Identifiable, Sendable {
    let grantId: String
    let delegateAddress: String
    let label: String
    let scope: ZamaDecryptionScopeDTO
    let expiresAtUnix: Int64?
    let status: String
    let holderRevocable: Bool
    var id: String { grantId }
}

struct ZamaOperatorGrantDTO: Codable, Equatable, Identifiable, Sendable {
    let grantId: String
    let operatorAddress: String
    let label: String
    let wrapperAddress: String
    let validUntilUnix: Int64
    let status: String
    let holderRevocable: Bool
    let budgetCapCaveat: String
    var id: String { grantId }
}

struct ZamaAgentBalanceGrantDTO: Codable, Equatable, Identifiable, Sendable {
    let grantId: String
    let callerLabel: String
    let network: String
    let wrapperAddress: String
    let grantedAt: String
    let expiresAt: String
    let revoked: Bool
    var id: String { grantId }
}

struct ZamaDisclosureDTO: Codable, Equatable, Sendable {
    let amountVisibility: String
    let tokenObservers: String
    let publicInformation: String
    let encryptedAmountSigningCaveat: String
}

struct ZamaOperationDTO: Codable, Equatable, Identifiable, Sendable {
    let opId: String
    let network: String
    let kind: String
    let phase: String
    let assetSymbol: String
    let wrapperAddress: String
    let underlyingToken: String?
    let recipient: String?
    let publicTransitionAmountAtomic: String?
    let txHash: String?
    let unwrapRequestId: String?
    let burntAmountHandle: String?
    let finalizeTxHash: String?
    let approvalBindingDigest: String?
    let needsReconcileOnReopen: Bool
    let note: String?
    let errorMessage: String?
    let createdAt: String
    let updatedAt: String
    var id: String { opId }

    var kindTitle: String {
        switch kind {
        case "makeConfidential": "Make confidential (Shield)"
        case "confidentialTransfer": "Send confidentially"
        case "convertToPublic": "Convert to public (Unshield)"
        case "grantDecryption": "Allow viewer"
        case "revokeDecryption": "Revoke viewer"
        case "setOperator": "Allow spender"
        case "revokeOperator": "Revoke spender"
        default: kind
        }
    }

    var phaseTitle: String {
        switch phase {
        case "preparing": "Preparing"
        case "awaitingApproval": "Awaiting approval"
        case "submitted": "Submitted"
        case "confirming": "Confirming"
        case "waitingForFinalization": "Waiting for finalization"
        case "readyToFinish": "Ready to finish"
        case "complete": "Complete"
        case "failed": "Failed"
        case "cancelled": "Cancelled"
        case "expired": "Expired"
        default: phase
        }
    }
}

struct ZamaAgentProposalDTO: Codable, Equatable, Identifiable, Sendable {
    let proposalId: String
    let network: String
    let assetSymbol: String
    let wrapperAddress: String
    let recipient: String
    let amountAtomic: String
    let maxFeeWei: String
    let maxCostMicroUsd: UInt64
    let proposedBy: String
    let rationale: String
    let status: String
    let policyEpoch: UInt64
    let postureHash: String
    let stepADigest: String
    let stepBDigest: String
    let disclosure: ZamaDisclosureDTO
    let createdAt: String
    let expiresAt: String
    var id: String { proposalId }
}

struct ZamaJournalDTO: Codable, Equatable, Sendable {
    let schemaVersion: UInt32
    let verifiedWrappers: [ZamaVerifiedWrapperDTO]
    let decryptionGrants: [ZamaDecryptionGrantDTO]
    let operatorGrants: [ZamaOperatorGrantDTO]
    let agentBalanceGrants: [ZamaAgentBalanceGrantDTO]
    let operations: [ZamaOperationDTO]
    let proposals: [ZamaAgentProposalDTO]
}

struct ZamaStatusDTO: Codable, Equatable, Sendable {
    let egress: ZamaEgressDTO
    let deployment: ZamaDeploymentDTO
    let journal: ZamaJournalDTO
    let mainnetAudited: Bool
}

struct ZamaApprovalBindingDTO: Codable, Equatable, Sendable {
    let schemaVersion: UInt32
    let approvalId: String
    let operationKind: String
    let stage: String
    let destination: String
    let artifactOrArgsSha256: String
    let maxCostMicroUsd: UInt64
    let currency: String
    let expiresAtRfc3339: String
    let policyEpoch: UInt64
    let postureHash: String
    let challengeNonce: String
    let approvingPrincipalId: String
    let approvingDeviceId: String
}

struct ZamaRevealedBalance: Equatable, Sendable {
    let wrapperAddress: String
    let clearAmountAtomic: String
    let ciphertextHandle: String
    let revealedAt: String
}

struct ZamaPendingApprovalReview: Equatable, Identifiable, Sendable {
    let id = UUID()
    let title: String
    let kind: String
    let stage: String
    let assetSymbol: String
    let decimals: UInt8
    let wrapperAddress: String
    let underlyingToken: String?
    let recipient: String
    let amountAtomic: String
    let maxFeeWei: String
    let preparedTxDigest: String
    let binding: ZamaApprovalBindingDTO
    let unwrapRequestId: String?
    let burntAmountHandle: String?
    let existingOpId: String?
    let sourceProposalId: String?
    let disclosure: ZamaDisclosureDTO
}

enum ZamaAmountFormatter {
    static func format(atomic: String, decimals: UInt8, symbol: String) -> String {
        let digits = atomic.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !digits.isEmpty, digits.allSatisfy(\.isNumber) else { return "\(atomic) \(symbol)" }
        let d = Int(decimals)
        if d == 0 { return "\(digits) \(symbol)" }
        let padded = digits.count <= d ? String(repeating: "0", count: d - digits.count + 1) + digits : digits
        let splitIdx = padded.index(padded.endIndex, offsetBy: -d)
        let whole = String(padded[..<splitIdx]).drop(while: { $0 == "0" })
        let wholeStr = whole.isEmpty ? "0" : String(whole)
        let frac = String(padded[splitIdx...]).replacingOccurrences(of: "0+$", with: "", options: .regularExpression)
        return frac.isEmpty ? "\(wholeStr) \(symbol)" : "\(wholeStr).\(frac) \(symbol)"
    }

    static func parseDecimalToAtomic(_ input: String, decimals: UInt8) -> String? {
        let s = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return nil }
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count <= 2 else { return nil }
        let wholeRaw = String(parts[0])
        let fracRaw = parts.count == 2 ? String(parts[1]) : ""
        guard (!wholeRaw.isEmpty || !fracRaw.isEmpty),
              wholeRaw.allSatisfy({ $0.isASCII && $0.isNumber }),
              fracRaw.allSatisfy({ $0.isASCII && $0.isNumber }),
              fracRaw.count <= Int(decimals) else {
            return nil
        }
        let fracPadded = fracRaw + String(repeating: "0", count: Int(decimals) - fracRaw.count)
        let combined = ((wholeRaw.isEmpty ? "0" : wholeRaw) + fracPadded).drop(while: { $0 == "0" })
        return combined.isEmpty ? nil : String(combined)
    }
}

/// Dev-gated `@MainActor` coordinator for `Private → Zama` (Sepolia preview, non-eager `ifInitialized`).
@MainActor @Observable
final class ZamaWallet {
    private static var _shared: ZamaWallet?
    static var ifInitialized: ZamaWallet? { _shared }
    static var shared: ZamaWallet {
        if let existing = _shared { return existing }
        let created = ZamaWallet()
        _shared = created
        return created
    }

    private(set) var network: ZamaNetwork = .sepolia
    private(set) var preferTor = true
    private(set) var accountAddress: String?
    private(set) var hasRelayerApiKey = false
    private(set) var status: ZamaStatusDTO?
    /// Strictly volatile in-memory revealed balances (NEVER persisted to disk).
    private(set) var revealedBalances: [String: ZamaRevealedBalance] = [:]
    private(set) var pendingReview: ZamaPendingApprovalReview?
    private(set) var busy = false
    private(set) var signing = false
    private(set) var torBootstrapping = false
    private(set) var cachedDebugWorkerReady = false
    private(set) var lockGeneration: UInt64 = 0
    var lastError: String?
    var lastAttentionNotice: String?

    @ObservationIgnored private let keychain = ZamaKeychainVault()
    @ObservationIgnored private let torLauncher = SingleFlightTorLauncher()
    @ObservationIgnored private let ownerPrincipalID = UUID()
    @ObservationIgnored private var engine: ZamaWalletEngine?
    @ObservationIgnored private var sessionGen: UInt64 = 0
    @ObservationIgnored private var activeOpID: UUID?
    @ObservationIgnored private lazy var idleMonitor = PrivateWalletIdleSleepMonitor { [weak self] _ in
        self?.lock()
    }

    private init() {
        refreshLocalPresence()
    }

    var securityProfile: SecurityProfile { AppSettings.standard.effectiveSecurityProfile }
    var offlineSessionEnforced: Bool { AppSettings.standard.offlineSessionEnforced }
    var torPID: pid_t? { torLauncher.pid }

    var liveTorSocketPath: String? {
        if let s = Launch.supervisor.torSocket, !s.isEmpty { return s }
        return torLauncher.isRunning ? torLauncher.running?.socketPath : nil
    }

    var torAvailable: Bool {
        !preferTor || liveTorSocketPath != nil
    }

    var transportDecision: ZamaTransportDecision {
        ZamaBrokerPolicy.decide(
            profile: securityProfile,
            offlineSessionEnforced: offlineSessionEnforced,
            preferTor: preferTor,
            torAvailable: torAvailable,
            network: network,
            hasRelayerApiKey: hasRelayerApiKey
        )
    }

    var liveAllowed: Bool { transportDecision.isAllowed }

    var hasLocalWorkerRuntime: Bool {
        if Launch.supervisor.manifest.pack(.zama) != nil {
            return Launch.supervisor.runtimePacks.state(for: .zama).isReady
        }
        return cachedDebugWorkerReady
    }

    var pendingProposals: [ZamaAgentProposalDTO] {
        (status?.journal.proposals ?? []).filter {
            $0.network == network.rawValue && $0.status == "pendingOwnerApproval"
        }
    }

    var operations: [ZamaOperationDTO] {
        (status?.journal.operations ?? []).filter { $0.network == network.rawValue }
    }

    func verifiedWrapper(for underlyingAddress: String) -> ZamaVerifiedWrapperDTO? {
        status?.journal.verifiedWrappers.first {
            $0.network == network.rawValue
                && $0.underlyingAddress.caseInsensitiveCompare(underlyingAddress) == .orderedSame
        }
    }

    func activeDecryptionGrants() -> [ZamaDecryptionGrantDTO] {
        (status?.journal.decryptionGrants ?? []).filter { $0.status == "active" }
    }

    func activeOperatorGrants() -> [ZamaOperatorGrantDTO] {
        (status?.journal.operatorGrants ?? []).filter { $0.status == "active" }
    }

    func activeAgentBalanceGrants() -> [ZamaAgentBalanceGrantDTO] {
        (status?.journal.agentBalanceGrants ?? []).filter { $0.network == network.rawValue && !$0.revoked }
    }

    func refreshLocalPresence() {
        hasRelayerApiKey = (try? keychain.hasRelayerApiKey(network: network)) ?? false
        cachedDebugWorkerReady = (try? resolvedWorkerBinaries()) != nil
    }

    func selectNetwork(_ next: ZamaNetwork) {
        guard next != network, ZamaNetwork.availableNetworks.contains(next) else { return }
        network = next
        lock()
        lastError = nil
        lastAttentionNotice = nil
        refreshLocalPresence()
        Task { await refreshStatus() }
    }

    func setPreferTor(_ enabled: Bool) {
        guard enabled != preferTor else { return }
        preferTor = enabled
        lock()
        Task { await refreshStatus() }
    }

    func clearPendingReview() {
        guard !signing else { return }
        pendingReview = nil
    }

    func hideRevealedBalances() {
        revealedBalances.removeAll()
        ShieldedWalletClipboard.shared.clearNowIfOwned()
    }

    func securityProfileChanged() {
        lock()
        Task { await refreshStatus() }
    }

    func stopForQuit() { lock() }

    func lock() {
        sessionGen += 1
        lockGeneration += 1
        activeOpID = nil
        idleMonitor.cancelTimer()
        torBootstrapping = false
        signing = false
        busy = false
        pendingReview = nil
        revealedBalances.removeAll()
        ShieldedWalletClipboard.shared.clearNowIfOwned()
        if let eng = engine {
            engine = nil
            struct LockAck: Decodable, Sendable {
                let locked: Bool
                let cachedEntries: Int
            }
            Task {
                let _: LockAck? = try? await eng.call("lock_session", params: ZamaWalletEngine.EmptyParams())
                await eng.stop()
            }
        }
        torLauncher.stop()
    }

    func saveRelayerApiKey(_ rawKey: String) {
        do {
            try keychain.saveRelayerApiKey(rawKey, network: network)
            refreshLocalPresence()
            lastError = nil
            lastAttentionNotice = hasRelayerApiKey
                ? "Saved relayer API key in macOS Keychain (host-injected only for verified relayer requests)."
                : "Removed stored relayer API key."
            Task { await refreshStatus() }
        } catch {
            lastError = error.localizedDescription
        }
    }

    func setAccountAddress(_ raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("0x"),
              trimmed.count == 42,
              trimmed.dropFirst(2).allSatisfy({ $0.isASCII && $0.isHexDigit }),
              trimmed.dropFirst(2).contains(where: { $0 != "0" }) else {
            lastError = "Enter a valid non-zero EVM account address (0x + 40 hex chars)."
            return
        }
        accountAddress = trimmed
        lastError = nil
        idleMonitor.touchActivity()
    }

    func startTorIfNeeded() async {
        await runBusy { _ in
            guard securityProfile == .privateCloud, !offlineSessionEnforced else {
                throw ZamaWalletError.policyBlocked(
                    transportDecision.reasonMessage ?? "Switch Connections to All modes to start Tor for Zama."
                )
            }
            _ = try await runtimePackTransport()
            await refreshStatus()
        }
    }

    func runtimePackTransport() async throws -> PackDownloadTransport {
        guard securityProfile == .privateCloud, !offlineSessionEnforced else { return .offline }
        if !preferTor { return .direct }
        if let existing = Launch.supervisor.torSocket, !existing.isEmpty {
            return .torUnixSocket(path: existing)
        }
        let gen = sessionGen
        let tor = try await torLauncher.ensureRunning(
            dataDirectory: Places.support.appending(path: "Zama Wallet/tor"),
            onStart: { [weak self] in self?.torBootstrapping = true },
            stillValid: { [weak self] in
                guard let self else { return false }
                return self.securityProfile == .privateCloud
                    && !self.offlineSessionEnforced
                    && self.preferTor
                    && self.sessionGen == gen
            },
            onConnected: { [weak self] in self?.torBootstrapping = false },
            onError: { [weak self] _ in self?.torBootstrapping = false }
        )
        return .torUnixSocket(path: tor.socketPath)
    }

    func installRuntimePack() async {
        await runBusy { _ in
            let route = try await runtimePackTransport()
            guard route != .offline else {
                throw ZamaWalletError.policyBlocked(
                    transportDecision.reasonMessage ?? "Zama downloads are blocked under the current security posture."
                )
            }
            try await Launch.supervisor.runtimePacks.ensureInstalled(.zama, transport: route)
            refreshLocalPresence()
            await refreshStatus()
        }
    }

    func refreshStatus() async {
        struct StatusParams: Encodable, Sendable {
            let dataDir: String
            let network: String
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let preferTor: Bool
            let torSocksProxy: String?
            let hasUserRelayerApiKey: Bool
        }
        refreshLocalPresence()
        let params = StatusParams(
            dataDir: Launch.layout.support.path,
            network: network.rawValue,
            securityProfile: securityProfile.rawValue,
            offlineSessionEnforced: offlineSessionEnforced,
            preferTor: preferTor,
            torSocksProxy: preferTor ? liveTorSocketPath : nil,
            hasUserRelayerApiKey: hasRelayerApiKey
        )
        do {
            status = try await CloakFFI.invokeDetached("zama.status", params: params)
        } catch {
            lastError = error.localizedDescription
        }
    }

    private func verifiedAssetContext(
        for asset: ZamaCuratedAssetDTO
    ) throws -> (holder: String, verified: ZamaVerifiedWrapperDTO) {
        guard let holder = accountAddress else {
            throw ZamaWalletError.policyBlocked("Set your Cloak EVM account address first.")
        }
        guard let verified = verifiedWrapper(for: asset.underlyingAddress),
              verified.verificationStatus == "verifiedValid" else {
            throw ZamaWalletError.policyBlocked("Check this token in the official Zama registry first.")
        }
        return (holder, verified)
    }

    private func pinnedEndpoints() -> [String: String] {
        guard let dep = status?.deployment else { return network.defaultPinnedEndpoints }
        return [
            "zama_chain_rpc": dep.defaultChainRpcUrl,
            "zama_fhe_rpc": dep.defaultFheRpcUrl,
            "zama_relayer": dep.defaultRelayerUrl,
        ]
    }

    func verifyWrapper(for asset: ZamaCuratedAssetDTO) async {
        struct VerifyP: Encodable, Sendable {
            let network: String
            let underlyingToken: String
            let accountAddress: String?
            let chainRpcUrl: String
            let fheRpcUrl: String
            let wrapperRegistryAddress: String?
        }
        struct VerifyR: Decodable, Sendable {
            let wrapperAddress: String?
            let isValid: Bool
            let verificationStatus: String
            let observerPolicy: ZamaObserverPolicyDTO
        }
        struct PersistP: Encodable, Sendable {
            let dataDir: String
            let network: String
            let underlyingToken: String
            let registryIsValid: Bool
            let returnedWrapper: String?
            let observerPolicy: ZamaObserverPolicyDTO
        }
        struct PersistR: Decodable, Sendable { let verificationStatus: String }
        await runBusy { opID in
            try ensureLiveAllowed()
            let eng = try await startEngine()
            let eps = pinnedEndpoints()
            let reply: VerifyR = try await eng.call(
                "verify_wrapper",
                params: VerifyP(
                    network: network.rawValue,
                    underlyingToken: asset.underlyingAddress,
                    accountAddress: accountAddress,
                    chainRpcUrl: eps["zama_chain_rpc"] ?? network.defaultChainRpcURL,
                    fheRpcUrl: eps["zama_fhe_rpc"] ?? network.defaultFheRpcURL,
                    wrapperRegistryAddress: status?.deployment.wrapperRegistryAddress ?? network.wrapperRegistryAddress
                )
            )
            guard activeOpID == opID else { return }
            let _: PersistR = try await CloakFFI.invokeDetached(
                "zama.verify_wrapper_result",
                params: PersistP(
                    dataDir: Launch.layout.support.path,
                    network: network.rawValue,
                    underlyingToken: asset.underlyingAddress,
                    registryIsValid: reply.isValid,
                    returnedWrapper: reply.wrapperAddress,
                    observerPolicy: reply.observerPolicy
                )
            )
            await refreshStatus()
            if reply.verificationStatus == "revoked" {
                lastError = "Registry reports wrapper for \(asset.underlyingSymbol) is revoked — blocked fail-closed."
            } else {
                lastAttentionNotice = "Checked \(asset.confidentialSymbol) wrapper against official Zama registry."
            }
            idleMonitor.touchActivity()
        }
    }

    func revealBalance(for asset: ZamaCuratedAssetDTO) async {
        struct RevealP: Encodable, Sendable {
            let network: String
            let wrapperAddress: String
            let fheRpcUrl: String
            let relayerUrl: String
        }
        struct RevealR: Decodable, Sendable {
            let wrapperAddress: String
            let ciphertextHandle: String
            let clearAmountAtomic: String
            let revealedAt: String
        }
        await runBusy { opID in
            try ensureLiveAllowed()
            let (_, verified) = try verifiedAssetContext(for: asset)
            try await OwnerAuth.authenticateForSigning(
                reason: "authorize Zama confidential balance decryption session",
                bypassGrace: true
            )
            guard activeOpID == opID else { return }
            let eng = try await startEngine()
            let eps = pinnedEndpoints()
            let revealed: RevealR = try await eng.call(
                "reveal_balance",
                params: RevealP(
                    network: network.rawValue,
                    wrapperAddress: verified.wrapperAddress,
                    fheRpcUrl: eps["zama_fhe_rpc"] ?? network.defaultFheRpcURL,
                    relayerUrl: eps["zama_relayer"] ?? network.defaultRelayerURL
                )
            )
            guard activeOpID == opID else { return }
            revealedBalances[verified.wrapperAddress.lowercased()] = ZamaRevealedBalance(
                wrapperAddress: revealed.wrapperAddress,
                clearAmountAtomic: revealed.clearAmountAtomic,
                ciphertextHandle: revealed.ciphertextHandle,
                revealedAt: revealed.revealedAt
            )
            idleMonitor.touchActivity()
        }
    }

    private struct WorkerTransferP: Encodable, Sendable {
        let network: String
        let wrapperAddress: String
        let sender: String
        let recipient: String
        let amountAtomic: String
        let relayerUrl: String
        let wrapperVerificationStatus: String
    }

    private func mintReviewBinding(
        kind: String,
        stage: String,
        assetSymbol: String,
        wrapperAddress: String,
        recipient: String,
        amountAtomic: String,
        maxFeeWei: String,
        preparedTxDigest: String,
        sourceProposalId: String?
    ) async throws -> ZamaApprovalBindingDTO {
        struct IntentP: Encodable, Sendable {
            let network: String
            let kind: String
            let stage: String
            let wrapperAddress: String
            let recipientOrTarget: String
            let plaintextAmountAtomic: String
            let maxFeeWei: String
            let maxCostMicroUsd: UInt64
            let currency: String
            let preparedTxDigest: String
        }
        struct PrepP: Encodable, Sendable {
            let dataDir: String
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let preferTor: Bool
            let torSocksProxy: String?
            let hasUserRelayerApiKey: Bool
            let intent: IntentP
            let sourceProposalId: String?
            let approvingPrincipalId: String
            let approvingDeviceId: String
            let ttlSeconds: Int64
        }
        return try await CloakFFI.invokeDetached(
            "zama.prepare_approval_review",
            params: PrepP(
                dataDir: Launch.layout.support.path,
                securityProfile: securityProfile.rawValue,
                offlineSessionEnforced: offlineSessionEnforced,
                preferTor: preferTor,
                torSocksProxy: preferTor ? liveTorSocketPath : nil,
                hasUserRelayerApiKey: hasRelayerApiKey,
                intent: IntentP(
                    network: network.rawValue,
                    kind: kind,
                    stage: stage,
                    wrapperAddress: wrapperAddress,
                    recipientOrTarget: recipient,
                    plaintextAmountAtomic: amountAtomic,
                    maxFeeWei: maxFeeWei,
                    maxCostMicroUsd: 0,
                    currency: assetSymbol.uppercased(),
                    preparedTxDigest: preparedTxDigest
                ),
                sourceProposalId: sourceProposalId,
                approvingPrincipalId: ownerPrincipalID.uuidString,
                approvingDeviceId: "mac-local-touchid",
                ttlSeconds: 300
            )
        )
    }

    private func openPreparedReview(
        opID: UUID,
        title: String,
        kind: String,
        stage: String,
        assetSymbol: String,
        decimals: UInt8,
        wrapperAddress: String,
        underlyingToken: String?,
        recipient: String,
        amountAtomic: String,
        maxFeeWei: String = "500000000000000",
        preparedTxDigest: String,
        unwrapRequestId: String? = nil,
        burntAmountHandle: String? = nil,
        existingOpId: String? = nil,
        sourceProposalId: String? = nil,
        observer: ZamaObserverPolicyDTO,
        publicTransition: Bool
    ) async throws {
        let binding = try await mintReviewBinding(
            kind: kind,
            stage: stage,
            assetSymbol: assetSymbol,
            wrapperAddress: wrapperAddress,
            recipient: recipient,
            amountAtomic: amountAtomic,
            maxFeeWei: maxFeeWei,
            preparedTxDigest: preparedTxDigest,
            sourceProposalId: sourceProposalId
        )
        guard activeOpID == opID else { return }
        pendingReview = ZamaPendingApprovalReview(
            title: title,
            kind: kind,
            stage: stage,
            assetSymbol: assetSymbol,
            decimals: decimals,
            wrapperAddress: wrapperAddress,
            underlyingToken: underlyingToken,
            recipient: recipient,
            amountAtomic: amountAtomic,
            maxFeeWei: maxFeeWei,
            preparedTxDigest: preparedTxDigest,
            binding: binding,
            unwrapRequestId: unwrapRequestId,
            burntAmountHandle: burntAmountHandle,
            existingOpId: existingOpId,
            sourceProposalId: sourceProposalId,
            disclosure: disclosureSummary(observer: observer, publicTransition: publicTransition)
        )
        idleMonitor.touchActivity()
    }

    func prepareMakeConfidential(asset: ZamaCuratedAssetDTO, amountAtomic: String) async {
        struct WrapP: Encodable, Sendable {
            let network: String
            let underlyingToken: String
            let wrapperAddress: String
            let recipient: String
            let amountAtomic: String
            let wrapperVerificationStatus: String
        }
        struct DigestR: Decodable, Sendable { let preparedTxDigest: String }
        await runBusy { opID in
            try ensureLiveAllowed()
            let (holder, verified) = try verifiedAssetContext(for: asset)
            let eng = try await startEngine()
            let reply: DigestR = try await eng.call(
                "prepare_wrap",
                params: WrapP(
                    network: network.rawValue,
                    underlyingToken: asset.underlyingAddress,
                    wrapperAddress: verified.wrapperAddress,
                    recipient: holder,
                    amountAtomic: amountAtomic,
                    wrapperVerificationStatus: verified.verificationStatus
                )
            )
            try await openPreparedReview(
                opID: opID,
                title: "Make \(asset.underlyingSymbol) confidential",
                kind: "makeConfidential",
                stage: "execute",
                assetSymbol: asset.confidentialSymbol,
                decimals: asset.decimals,
                wrapperAddress: verified.wrapperAddress,
                underlyingToken: asset.underlyingAddress,
                recipient: holder,
                amountAtomic: amountAtomic,
                preparedTxDigest: reply.preparedTxDigest,
                observer: verified.observerPolicy,
                publicTransition: true
            )
        }
    }

    func prepareSend(
        asset: ZamaCuratedAssetDTO,
        recipient: String,
        amountAtomic: String,
        maxFeeWei: String,
        sourceProposalId: String? = nil
    ) async {
        struct DigestR: Decodable, Sendable { let preparedTxDigest: String }
        await runBusy { opID in
            try ensureLiveAllowed()
            let (holder, verified) = try verifiedAssetContext(for: asset)
            let eng = try await startEngine()
            let eps = pinnedEndpoints()
            let reply: DigestR = try await eng.call(
                "prepare_confidential_transfer",
                params: WorkerTransferP(
                    network: network.rawValue,
                    wrapperAddress: verified.wrapperAddress,
                    sender: holder,
                    recipient: recipient,
                    amountAtomic: amountAtomic,
                    relayerUrl: eps["zama_relayer"] ?? network.defaultRelayerURL,
                    wrapperVerificationStatus: verified.verificationStatus
                )
            )
            try await openPreparedReview(
                opID: opID,
                title: "Send \(asset.confidentialSymbol) confidentially",
                kind: "confidentialTransfer",
                stage: "execute",
                assetSymbol: asset.confidentialSymbol,
                decimals: asset.decimals,
                wrapperAddress: verified.wrapperAddress,
                underlyingToken: asset.underlyingAddress,
                recipient: recipient,
                amountAtomic: amountAtomic,
                maxFeeWei: maxFeeWei,
                preparedTxDigest: reply.preparedTxDigest,
                sourceProposalId: sourceProposalId,
                observer: verified.observerPolicy,
                publicTransition: false
            )
        }
    }

    func prepareConvertToPublic(asset: ZamaCuratedAssetDTO, amountAtomic: String) async {
        struct UnwrapR: Decodable, Sendable {
            let unwrapRequestId: String
            let burntAmountHandle: String
            let preparedTxDigest: String
        }
        await runBusy { opID in
            try ensureLiveAllowed()
            let (holder, verified) = try verifiedAssetContext(for: asset)
            let eng = try await startEngine()
            let eps = pinnedEndpoints()
            let reply: UnwrapR = try await eng.call(
                "prepare_unwrap",
                params: WorkerTransferP(
                    network: network.rawValue,
                    wrapperAddress: verified.wrapperAddress,
                    sender: holder,
                    recipient: holder,
                    amountAtomic: amountAtomic,
                    relayerUrl: eps["zama_relayer"] ?? network.defaultRelayerURL,
                    wrapperVerificationStatus: verified.verificationStatus
                )
            )
            try await openPreparedReview(
                opID: opID,
                title: "Convert \(asset.confidentialSymbol) to public \(asset.underlyingSymbol)",
                kind: "convertToPublic",
                stage: "claimOrFund",
                assetSymbol: asset.confidentialSymbol,
                decimals: asset.decimals,
                wrapperAddress: verified.wrapperAddress,
                underlyingToken: asset.underlyingAddress,
                recipient: holder,
                amountAtomic: amountAtomic,
                preparedTxDigest: reply.preparedTxDigest,
                unwrapRequestId: reply.unwrapRequestId,
                burntAmountHandle: reply.burntAmountHandle,
                observer: verified.observerPolicy,
                publicTransition: true
            )
        }
    }

    /// Prepares an agent payment proposal through the verified wrapper & worker before opening review
    /// (NEVER treats `proposal.stepBDigest` as a prepared tx digest or skips wrapper verification).
    func reviewAgentProposal(_ proposal: ZamaAgentProposalDTO) async {
        guard let asset = status?.deployment.curatedAssets.first(where: {
            $0.confidentialSymbol.caseInsensitiveCompare(proposal.assetSymbol) == .orderedSame
        }) else {
            lastError = "Proposal asset \(proposal.assetSymbol) is not in the reviewed deployment list."
            return
        }
        await prepareSend(
            asset: asset,
            recipient: proposal.recipient,
            amountAtomic: proposal.amountAtomic,
            maxFeeWei: proposal.maxFeeWei,
            sourceProposalId: proposal.proposalId
        )
    }

    /// Honest 4-state signing boundary: authenticates with Touch ID and fails closed without
    /// faking `Submitted` / `WaitingForFinalization` / `Complete` until a live EVM signer is linked.
    func approvePendingReview() async {
        guard liveAllowed, !busy, !signing, let review = pendingReview else { return }
        let gen = sessionGen
        let opID = UUID()
        activeOpID = opID
        lastError = nil
        signing = true
        defer {
            if activeOpID == opID {
                activeOpID = nil
                signing = false
            }
        }
        do {
            idleMonitor.touchActivity()
            try await OwnerAuth.authenticateForSigning(
                reason: "verify Zama intent (\(review.title))",
                bypassGrace: true
            )
            guard sessionGen == gen, liveAllowed else { throw ZamaWalletError.stopped }
            pendingReview = nil
            lastAttentionNotice = "Prepared locally & verified ApprovalBindingV3 (\(review.binding.artifactOrArgsSha256.prefix(18))…) — NOT signed or broadcast onchain. Live Sepolia submission awaits linking Cloak's EVM signer."
        } catch {
            if sessionGen == gen { lastError = error.localizedDescription }
        }
    }

    func checkAndPrepareFinishConversion(_ op: ZamaOperationDTO) async {
        struct CheckP: Encodable, Sendable {
            let network: String
            let wrapperAddress: String
            let burntAmountHandle: String
            let relayerUrl: String
        }
        struct CheckR: Decodable, Sendable {
            let phase: String
            let alreadyFinalized: Bool
            let burntAmountHandle: String
            let cleartextAmountAtomic: String?
            let preparedTxDigest: String?
        }
        struct AdvanceP: Encodable, Sendable {
            let dataDir: String
            let opId: String
            let burntAmountHandle: String
        }
        struct CompleteP: Encodable, Sendable {
            let dataDir: String
            let opId: String
            let finalizeTxHash: String?
            let alreadyFinalizedOnchain: Bool
        }
        await runBusy { opID in
            try ensureLiveAllowed()
            guard let handle = op.burntAmountHandle, !handle.isEmpty else {
                throw ZamaWalletError.policyBlocked("Operation is missing its burntAmountHandle for finalization.")
            }
            let eng = try await startEngine()
            let eps = pinnedEndpoints()
            let reply: CheckR = try await eng.call(
                "check_and_prepare_finalize_unwrap",
                params: CheckP(
                    network: network.rawValue,
                    wrapperAddress: op.wrapperAddress,
                    burntAmountHandle: handle,
                    relayerUrl: eps["zama_relayer"] ?? network.defaultRelayerURL
                )
            )
            guard activeOpID == opID else { return }
            if reply.alreadyFinalized {
                let _: ZamaOperationDTO = try await CloakFFI.invokeDetached(
                    "zama.complete_unwrap",
                    params: CompleteP(
                        dataDir: Launch.layout.support.path,
                        opId: op.opId,
                        finalizeTxHash: nil,
                        alreadyFinalizedOnchain: true
                    )
                )
                await refreshStatus()
                lastAttentionNotice = "Relayer confirmed conversion was already finalized onchain; Activity updated."
                return
            }
            guard reply.phase == "readyToFinish", let digest = reply.preparedTxDigest else {
                lastAttentionNotice = "Finalization proof is still pending from Zama relayer."
                return
            }
            let _: ZamaOperationDTO = try await CloakFFI.invokeDetached(
                "zama.advance_unwrap_ready",
                params: AdvanceP(dataDir: Launch.layout.support.path, opId: op.opId, burntAmountHandle: handle)
            )
            let recipient = op.recipient ?? accountAddress ?? op.wrapperAddress
            let amountAtomic = reply.cleartextAmountAtomic ?? op.publicTransitionAmountAtomic ?? "1"
            await refreshStatus()
            let observer = status?.journal.verifiedWrappers.first {
                $0.wrapperAddress.caseInsensitiveCompare(op.wrapperAddress) == .orderedSame
            }?.observerPolicy ?? ZamaObserverPolicyDTO(
                state: "unknown",
                observerAddress: nil,
                checkedAtBlock: nil,
                checkedAtRfc3339: nil,
                reason: "Not checked yet",
                holderRevocable: false
            )
            let decimals = status?.deployment.curatedAssets.first {
                $0.confidentialSymbol.caseInsensitiveCompare(op.assetSymbol) == .orderedSame
            }?.decimals ?? 6
            try await openPreparedReview(
                opID: opID,
                title: "Finish public conversion (\(op.assetSymbol))",
                kind: "convertToPublic",
                stage: "finalPublish",
                assetSymbol: op.assetSymbol,
                decimals: decimals,
                wrapperAddress: op.wrapperAddress,
                underlyingToken: op.underlyingToken,
                recipient: recipient,
                amountAtomic: amountAtomic,
                preparedTxDigest: digest,
                unwrapRequestId: op.unwrapRequestId,
                burntAmountHandle: handle,
                existingOpId: op.opId,
                observer: observer,
                publicTransition: true
            )
        }
    }

    func dismissAgentProposal(_ proposal: ZamaAgentProposalDTO) async {
        struct UpdateP: Encodable, Sendable {
            let dataDir: String
            let proposalId: String
            let status: String
        }
        await runBusy { _ in
            let _: ZamaAgentProposalDTO = try await CloakFFI.invokeDetached(
                "zama.update_proposal_status",
                params: UpdateP(
                    dataDir: Launch.layout.support.path,
                    proposalId: proposal.proposalId,
                    status: "dismissed"
                )
            )
            await refreshStatus()
        }
    }

    func reconcileInterruptedOperations() async {
        struct MarkP: Encodable, Sendable { let dataDir: String }
        struct MarkR: Decodable, Sendable { let markedCount: Int }
        await runBusy { _ in
            let reply: MarkR = try await CloakFFI.invokeDetached(
                "zama.mark_interrupted_reconcile",
                params: MarkP(dataDir: Launch.layout.support.path)
            )
            await refreshStatus()
            lastAttentionNotice = reply.markedCount == 0
                ? "No in-flight Zama operations require reconciliation."
                : "Marked \(reply.markedCount) in-flight operation(s) for reconciliation."
        }
    }

    /// Manages local Connected Agent balance disclosure grants (enforced directly by local MCP).
    func manageAgentBalanceGrant(
        action: String,
        wrapperAddress: String? = nil,
        label: String? = nil,
        grantId: String? = nil,
        expiresAtUnix: Int64? = nil
    ) async {
        struct GrantP: Encodable, Sendable {
            let dataDir: String
            let action: String
            let network: String
            let wrapperAddress: String?
            let label: String?
            let grantId: String?
            let expiresAtUnix: Int64?
        }
        struct EmptyR: Decodable, Sendable {}
        await runBusy { opID in
            try await OwnerAuth.authenticateForSigning(
                reason: "update local Zama agent balance disclosure grant",
                bypassGrace: true
            )
            guard activeOpID == opID else { return }
            let _: EmptyR = try await CloakFFI.invokeDetached(
                "zama.manage_access_grant",
                params: GrantP(
                    dataDir: Launch.layout.support.path,
                    action: action,
                    network: network.rawValue,
                    wrapperAddress: wrapperAddress,
                    label: label,
                    grantId: grantId,
                    expiresAtUnix: expiresAtUnix
                )
            )
            await refreshStatus()
            idleMonitor.touchActivity()
        }
    }

    private func disclosureSummary(observer: ZamaObserverPolicyDTO, publicTransition: Bool) -> ZamaDisclosureDTO {
        let viewers = activeDecryptionGrants().count
        let amountLine = publicTransition
            ? "Public conversion amount: entering or exiting a confidential wrapper reveals the converted amount onchain."
            : (viewers == 0
                ? "Only you can see confidential amounts (no delegated viewers active)."
                : "You and \(viewers) authorized viewer(s) can see confidential amounts.")
        return ZamaDisclosureDTO(
            amountVisibility: amountLine,
            tokenObservers: "Token observers: \(observer.summaryText)",
            publicInformation: "Public information: sender/recipient addresses, wrapper contract, and transaction activity remain visible onchain.",
            encryptedAmountSigningCaveat: "Confidential amounts are encrypted inside the payload; hardware-wallet screens alone cannot verify the encrypted amount — review intent in Cloak."
        )
    }

    private func ensureLiveAllowed() throws {
        guard liveAllowed else {
            throw ZamaWalletError.policyBlocked(
                transportDecision.reasonMessage ?? "Zama network requests are blocked under the current posture."
            )
        }
    }

    private func runBusy(_ work: (UUID) async throws -> Void) async {
        guard !busy, !signing else { return }
        let opID = UUID()
        activeOpID = opID
        lastError = nil
        busy = true
        defer {
            if activeOpID == opID {
                activeOpID = nil
                busy = false
            }
        }
        do {
            try await work(opID)
        } catch {
            if activeOpID == opID { lastError = error.localizedDescription }
        }
    }

    private func resolvedWorkerBinaries() throws -> (nodeURL: URL, nodeSHA: String, workerURL: URL, workerSHA: String) {
        if let nodePin = Launch.supervisor.manifest.pin(for: .zamaNode),
           let workerPin = Launch.supervisor.manifest.pin(for: .zamaWorker) {
            let nodeURL = Launch.layout.url(nodePin)
            let workerURL = Launch.layout.url(workerPin)
            if FileManager.default.isReadableFile(atPath: nodeURL.path),
               FileManager.default.isReadableFile(atPath: workerURL.path) {
                return (nodeURL, nodePin.sha256, workerURL, workerPin.sha256)
            }
        }
        #if DEBUG
        let env = ProcessInfo.processInfo.environment
        if let nodeRaw = env["CLOAK_ZAMA_NODE_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           let workerRaw = env["CLOAK_ZAMA_WORKER_SCRIPT"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !nodeRaw.isEmpty, !workerRaw.isEmpty {
            let nodeSHA = env["CLOAK_ZAMA_NODE_SHA256"]?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
            let workerSHA = env["CLOAK_ZAMA_WORKER_SHA256"]?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
            let validHex: (String) -> Bool = { s in
                s.count == 64 && s.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
            }
            guard validHex(nodeSHA), validHex(workerSHA) else {
                throw ZamaWalletError.pinVerificationFailed("64-char hex CLOAK_ZAMA_NODE_SHA256 & CLOAK_ZAMA_WORKER_SHA256 required")
            }
            return (URL(filePath: nodeRaw), nodeSHA, URL(filePath: workerRaw), workerSHA)
        }
        #endif
        throw ZamaWalletError.packNotInstalled
    }

    private func startEngine() async throws -> ZamaWalletEngine {
        if let existing = engine, await existing.isRunning { return existing }
        let bins = try resolvedWorkerBinaries()
        let transport = try ZamaTransport.sandboxedNodeWorker(
            nodeBinaryURL: bins.nodeURL,
            expectedNodeSHA256: bins.nodeSHA,
            workerScriptURL: bins.workerURL,
            expectedWorkerSHA256: bins.workerSHA
        )
        sessionGen += 1
        let expectedGen = sessionGen
        let eng = ZamaWalletEngine(
            transport: transport,
            broker: { [weak self] req in
                await Self.executeBrokerRequest(req, wallet: self, expectedGen: expectedGen)
            },
            signer: { [weak self] req in
                await Self.executeSignerRequest(req, wallet: self, expectedGen: expectedGen)
            }
        )
        engine = eng
        return eng
    }

    private struct HostBrokerContext: Sendable {
        let decision: ZamaTransportDecision
        let preferTor: Bool
        let network: ZamaNetwork
        let pinnedEndpoints: [String: String]
        let relayerApiKey: String?
    }

    private func brokerContext(expectedGen: UInt64) -> HostBrokerContext? {
        guard sessionGen == expectedGen else { return nil }
        let key = network.requiresRelayerApiKey ? (try? keychain.readRelayerApiKey(network: network)) : nil
        return HostBrokerContext(
            decision: transportDecision,
            preferTor: preferTor,
            network: network,
            pinnedEndpoints: pinnedEndpoints(),
            relayerApiKey: key
        )
    }

    private func brokerPackTransport(expectedGen: UInt64) async throws -> PackDownloadTransport? {
        guard sessionGen == expectedGen else { return nil }
        return try await runtimePackTransport()
    }

    private func hostAccountAddress(expectedGen: UInt64) -> String? {
        guard sessionGen == expectedGen else { return nil }
        return accountAddress
    }

    private nonisolated static func executeBrokerRequest(
        _ req: ZamaBrokerRequest,
        wallet: ZamaWallet?,
        expectedGen: UInt64
    ) async -> ZamaBrokerReply {
        do {
            guard let ctx = await wallet?.brokerContext(expectedGen: expectedGen) else {
                return .failure(id: req.id, code: "stopped", message: "Zama session locked.")
            }
            guard ctx.decision.isAllowed else {
                return .failure(
                    id: req.id,
                    code: "policy_blocked",
                    message: ctx.decision.reasonMessage ?? "Zama network request blocked by Cloak posture."
                )
            }
            guard let url = ZamaBrokerPolicy.allowsBrokerURL(
                req.url,
                role: req.role,
                pinnedEndpoints: ctx.pinnedEndpoints,
                decision: ctx.decision
            ) else {
                return .failure(id: req.id, code: "unpinned_broker_origin", message: "Blocked unpinned or disallowed Zama endpoint URL.")
            }
            // Host-only API key injection: ONLY on host-verified zama_relayer origin, NEVER passed to worker.
            var injected: [String: String] = [:]
            if req.role == "zama_relayer", ctx.network.requiresRelayerApiKey, let key = ctx.relayerApiKey {
                injected["x-api-key"] = key
            }
            let session: URLSession
            let cleanup: @Sendable () -> Void
            if ctx.preferTor {
                guard let route = try await wallet?.brokerPackTransport(expectedGen: expectedGen) else {
                    return .failure(id: req.id, code: "stopped", message: "Zama session locked.")
                }
                guard case .torUnixSocket = route else {
                    return .failure(id: req.id, code: "tor_unavailable", message: "Tor circuit unavailable for Zama.")
                }
                let built = try await RuntimePackManager.makeSessionAsync(
                    for: route,
                    delegate: CloakNoRedirectDelegate.shared
                )
                session = built.session
                cleanup = built.cleanup
            } else {
                let directSession = ZamaBrokerHTTP.makeDirectNoRedirectSession()
                session = directSession
                cleanup = { directSession.invalidateAndCancel() }
            }
            defer { cleanup() }
            return await ZamaBrokerHTTP.perform(req, url: url, session: session, injectedHeaders: injected)
        } catch {
            return .failure(id: req.id, code: "broker_http_error", message: error.localizedDescription)
        }
    }

    private nonisolated static func executeSignerRequest(
        _ req: ZamaSignerRequest,
        wallet: ZamaWallet?,
        expectedGen: UInt64
    ) async -> ZamaSignerReply {
        guard let addr = await wallet?.hostAccountAddress(expectedGen: expectedGen) else {
            return .failure(id: req.id, code: "account_not_set", message: "Configure your Cloak EVM account address first.")
        }
        switch req.action {
        case "get_address":
            return .success(id: req.id, fields: ["address": addr])
        case "sign_typed_data":
            return .failure(
                id: req.id,
                code: "native_signer_pending_wallet_link",
                message: "Cloak custody boundary is active; linking a funded Cloak EVM signer is required for live Sepolia EIP-712 decryption."
            )
        default:
            return .failure(id: req.id, code: "unsupported_signer_action", message: "Unsupported Zama GenericSigner action.")
        }
    }
}
#endif
