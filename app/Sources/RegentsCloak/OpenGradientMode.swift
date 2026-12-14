import AppKit
import CloakChat
import CloakControl
import CloakEVMSignerCore
import CloakFFI
import Foundation
import Observation
import Security

struct OpenGradientTeeSummaryDTO: Codable, Equatable, Identifiable, Sendable {
    let teeId, endpoint, paymentAddress, pcrHash: String; let ohttpKeyId: UInt8; let hasOhttp, hasTlsPin: Bool; var id: String { teeId }
}
struct OpenGradientModelInfoDTO: Codable, Equatable, Identifiable, Sendable {
    let id, name, upstreamProvider: String; let contextLength: UInt64; let supportsTools, supportsStructuredOutputs, ohttpSupported, x402Supported: Bool
}
struct OpenGradientProofReceiptDTO: Codable, Equatable, Identifiable, Sendable {
    let operationId, mode, model, upstreamProvider, teeId, teeEndpoint, pcrHash, requestHash, outputHash, signatureB64, costStatus, disclosure, recordedAt: String
    let timestamp: UInt64; let verifiedLocally, tlsCertPinned, relaySawPlaintext, enclaveSawClientIp, upstreamProviderReceivedPlaintext: Bool
    let settlementMode, paymentTxHash, processingHash, settlementTxHash, settlementBlobId, costOpgWei, chargeNotice: String?; let costUsd: Double?; var id: String { operationId }
}
struct OpenGradientOpgWalletStatusDTO: Codable, Equatable, Sendable {
    let address: String?; let opgBalanceWei, opgBalanceDisplay, permit2AllowanceWei, permit2AllowanceDisplay, ethBalanceWei: String; let hasMinimumGas: Bool
}
struct OpenGradientSuiteStatusDTO: Codable, Equatable, Sendable {
    let allowedInCurrentProfile: Bool; let profileNotice, accountEmail, expectedPcrHash, walletAddress: String?
    let authKind, relayUrl, registryRpcUrl, registryAddress, settlementMode: String
    let sendModelHint, verifyBeforeRelease, torQualified, paymentUncertainPending: Bool; let unresolvedOperations: Int; let recentReceipts: [OpenGradientProofReceiptDTO]
}
struct OpenGradientChatResultDTO: Codable, Equatable, Sendable { let operationId, text: String; let receipt: OpenGradientProofReceiptDTO }

@MainActor @Observable
final class OpenGradientMode: EVMWalletMode {
    typealias WalletNS = OpenGradientWalletKeychain
    var status: OpenGradientSuiteStatusDTO?
    var models: [OpenGradientModelInfoDTO] = []
    var activeTees: [OpenGradientTeeSummaryDTO] = []
    var opgWallet: OpenGradientOpgWalletStatusDTO?
    var presence: WalletPresence = .looking
    var walletAddress: String? { presence.address }
    var lastResult: OpenGradientChatResultDTO?
    var doctorSummary: String?
    var progressStage: String?
    var busyMessage: String?
    var errorMessage: String?
    private var cliAuthPollTask: Task<Void, Never>?

    var isPrivateConfigured: Bool { status?.authKind == "developerApiKey" || status?.authKind == "chatSession" }
    private var dataDirPath: String { Launch.layout.support.path }
    private func profileRaw() -> String { AppSettings.standard.effectiveSecurityProfile.rawValue }
    private func torProxyURL() -> String? { Launch.supervisor.torProxyURL(enabled: AppSettings.standard.tokenTor) }

    func willProvisionWallet() { errorMessage = nil }
    func didProvisionWallet() async { refreshStatus(); refreshOpgWalletStatus() }
    func didFailProvisionWallet(_ error: RemoteStop) { errorMessage = error.localizedDescription }

    private func runFFI<P: Encodable & Sendable, R: Decodable & Sendable>(
        _ op: String, params: P, busy: String? = nil, refreshAfter: Bool = false, recordError: Bool = true, clearError: Bool = true,
        onSuccess: @escaping @MainActor (R) -> Void = { _ in }
    ) {
        if let busy { busyMessage = busy }
        if recordError && clearError { errorMessage = nil }
        Task { [weak self] in
            guard let self else { return }
            defer { if busy != nil { self.busyMessage = nil } }
            do {
                let res: R = try await CloakFFI.invokeDetached(op, params: params)
                onSuccess(res)
                if refreshAfter { self.refreshStatus() }
            } catch {
                if recordError { self.errorMessage = error.localizedDescription }
            }
        }
    }

    private struct IgnoredRes: Decodable, Sendable {}
    private struct ContextReq: Encodable, Sendable {
        let dataDir, profile: String
        let torSocksProxy, walletAddress, address: String?
        let viaTor: Bool?
    }

    private func contextReq(walletAddress: String? = nil, address: String? = nil, viaTor: Bool? = nil) -> ContextReq {
        ContextReq(dataDir: dataDirPath, profile: profileRaw(), torSocksProxy: torProxyURL(), walletAddress: walletAddress, address: address, viaTor: viaTor)
    }

    private func authenticateOwner(reason: String) async -> Bool {
        do throws(OwnerAuth.Failure) {
            try await OwnerAuth.authenticateForSigning(reason: reason)
            return true
        } catch {
            if error != .cancelled { self.errorMessage = error.localizedDescription }
            return false
        }
    }

    func refreshAll() { Task { await findWallet(); refreshStatus(); loadModels() } }

    func refreshStatus() {
        runFFI("opengradient.status", params: contextReq(walletAddress: walletAddress), clearError: false) {
            self.status = $0
        }
    }

    func loadModels() {
        runFFI("opengradient.list_models", params: CloakFFIDataDirParams(dataDir: dataDirPath), recordError: false) {
            self.models = $0
        }
    }

    func saveApiKey(_ key: String) {
        struct Req: Encodable, Sendable { let dataDir, profile: String; let apiKey: String? }
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        runFFI("opengradient.set_api_key", params: Req(dataDir: dataDirPath, profile: profileRaw(), apiKey: trimmed.isEmpty ? nil : trimmed), refreshAfter: true) { (_: OpenGradientSuiteStatusDTO) in }
    }

    func disconnectPrivate() {
        runFFI("opengradient.disconnect", params: CloakFFIDataDirParams(dataDir: dataDirPath), refreshAfter: true) { (_: IgnoredRes) in }
    }

    func openBrowserCliAuth() {
        guard AppSettings.standard.effectiveSecurityProfile == .privateCloud else { errorMessage = AppSettings.standard.effectiveSecurityProfile.refusalMessage(for: "OpenGradient"); return }
        errorMessage = nil; cliAuthPollTask?.cancel()
        struct Req: Encodable, Sendable { let dataDir, profile: String; let callbackPort: UInt16 }
        struct Res: Decodable, Sendable { let authUrl: String; let callbackPort: UInt16 }
        let req = Req(dataDir: dataDirPath, profile: profileRaw(), callbackPort: 17661)
        cliAuthPollTask = Task { [weak self] in
            guard let self else { return }
            do {
                let res: Res = try await CloakFFI.invokeDetached("opengradient.start_cli_auth", params: req)
                guard let url = URL(string: res.authUrl), url.scheme?.lowercased() == "https" else {
                    self.errorMessage = "Invalid OpenGradient sign-in URL returned."
                    return
                }
                NSWorkspace.shared.open(url)
                self.doctorSummary = "Browser sign-in opened (listening on 127.0.0.1:\(res.callbackPort) for callback)…"
                for _ in 0..<80 {
                    try? await Task.sleep(nanoseconds: 1_500_000_000)
                    guard !Task.isCancelled else { return }
                    self.refreshStatus()
                    if self.status?.authKind == "chatSession" {
                        self.doctorSummary = "OpenGradient CLI-Auth connected."
                        return
                    }
                }
            } catch {
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func savePcrPin(_ pin: String) {
        struct Req: Encodable, Sendable { let dataDir: String; let pcrHash: String? }
        let trimmed = pin.trimmingCharacters(in: .whitespacesAndNewlines)
        runFFI("opengradient.set_pcr_pin", params: Req(dataDir: dataDirPath, pcrHash: trimmed.isEmpty ? nil : trimmed), refreshAfter: true) { (_: IgnoredRes) in }
    }

    func setSettlementMode(_ mode: String) {
        struct Req: Encodable, Sendable { let dataDir, settlementMode: String }
        runFFI("opengradient.set_settlement_mode", params: Req(dataDir: dataDirPath, settlementMode: mode), refreshAfter: true) { (_: IgnoredRes) in }
    }

    func clearPaymentGuard() {
        runFFI("opengradient.clear_payment_guard", params: CloakFFIDataDirParams(dataDir: dataDirPath), refreshAfter: true) { (_: IgnoredRes) in
            self.doctorSummary = "Cleared pending Base $OPG payment guard after verification."
        }
    }

    func createIsolatedBaseWallet() {
        guard AppSettings.standard.walletTermsAccepted else { errorMessage = "Accept Beta Wallet Terms before creating an OpenGradient Base $OPG wallet."; return }
        busyMessage = "Creating isolated OpenGradient Base wallet…"
        Task { defer { self.busyMessage = nil }; await self.createWallet() }
    }

    func refreshOpgWalletStatus() {
        guard let addr = walletAddress else { return }
        runFFI("opengradient.opg_status", params: contextReq(address: addr, viaTor: AppSettings.standard.tokenTor), busy: "Checking Base $OPG balance & Permit2 allowance…") {
            self.opgWallet = $0
        }
    }

    private func preflightPaidBase(termsMsg: String, guardMsg: String) -> SpendPolicy? {
        guard AppSettings.standard.effectiveSecurityProfile == .privateCloud else { errorMessage = AppSettings.standard.effectiveSecurityProfile.refusalMessage(for: "OpenGradient"); return nil }
        guard AppSettings.standard.walletTermsAccepted else { errorMessage = termsMsg; return nil }
        guard status?.paymentUncertainPending != true else { errorMessage = guardMsg; return nil }
        let policy = AppSettings.spendPolicy(in: .standard)
        guard !policy.enabled || policy.allowedNetworks.contains(.base) else { errorMessage = "Blocked by Spend Guardrails: Base is disabled under Settings → Connected Apps → Allowed networks."; return nil }
        return policy
    }

    func approvePermit2(opgCap: String) {
        guard busyMessage == nil,
              let policy = preflightPaidBase(
                  termsMsg: "Accept Beta Wallet Terms before approving a Base $OPG Permit2 cap.",
                  guardMsg: "Clear the pending Base $OPG payment guard after checking your balance before approving Permit2."
              ) else { return }
        let trimmedCap = opgCap.trimmingCharacters(in: .whitespacesAndNewlines)
        let isRevoke = trimmedCap == "0"
        if !isRevoke {
            guard let v = Double(trimmedCap), v.isFinite, v > 0, v <= 1_000_000 else {
                errorMessage = "Cap must be a positive number up to 1,000,000 OPG."
                return
            }
        }
        guard let addr = walletAddress else { errorMessage = "Create an OpenGradient Base wallet first."; return }
        let authReason = isRevoke
            ? "Authenticate to revoke your OpenGradient $OPG Permit2 allowance on Base."
            : "Authenticate to approve a \(trimmedCap) $OPG Permit2 cap on Base."
        let busyText = isRevoke
            ? "Revoking $OPG Permit2 allowance on Base…"
            : "Broadcasting bounded $OPG Permit2 approval on Base…"
        let dir = dataDirPath, prof = profileRaw(), tor = torProxyURL(), viaTor = AppSettings.standard.tokenTor
        let ffiPolicy = TMFFISpendPolicy(from: policy)
        busyMessage = isRevoke ? "Authenticating Base $OPG Permit2 revocation…" : "Authenticating Base $OPG Permit2 approval…"
        errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            guard await self.authenticateOwner(reason: authReason) else { return }
            self.busyMessage = busyText
            struct PrepReq: Encodable, Sendable { let dataDir, profile, address, opgCap: String; let torSocksProxy: String?; let viaTor: Bool; let spendPolicy: TMFFISpendPolicy }
            struct PrepRes: Decodable, Sendable { let chainId, nonce, gasLimit: UInt64; let maxPriorityFeeWei, maxFeeWei, to, valueWei, dataHex, approvedOpgWei: String }
            struct BcastReq: Encodable, Sendable { let dataDir, profile, rawTxHex, approvedOpgWei: String; let torSocksProxy: String?; let viaTor: Bool; let spendPolicy: TMFFISpendPolicy }
            struct Res: Decodable, Sendable { let txHash: String }
            do {
                let prep: PrepRes = try await CloakFFI.invokeDetached(
                    "opengradient.prepare_opg_permit2_approve",
                    params: PrepReq(dataDir: dir, profile: prof, address: addr, opgCap: trimmedCap, torSocksProxy: tor, viaTor: viaTor, spendPolicy: ffiPolicy)
                )
                let signed = try await EVMSignerXPCClient.shared.signTransaction(EVMSignerSignTransactionRequest(
                    slot: .opengradient, chainId: prep.chainId, nonce: prep.nonce,
                    maxPriorityFeeWei: prep.maxPriorityFeeWei, maxFeeWei: prep.maxFeeWei, gasLimit: prep.gasLimit,
                    to: prep.to, valueWei: prep.valueWei, dataHex: prep.dataHex,
                    purpose: isRevoke ? "opengradient_revoke_opg_permit2" : "opengradient_approve_opg_permit2",
                    expectedAddress: addr
                ))
                let res: Res = try await CloakFFI.invokeDetached(
                    "opengradient.broadcast_opg_permit2_approve",
                    params: BcastReq(dataDir: dir, profile: prof, rawTxHex: signed.rawTxHex, approvedOpgWei: prep.approvedOpgWei, torSocksProxy: tor, viaTor: viaTor, spendPolicy: ffiPolicy)
                )
                self.doctorSummary = isRevoke
                    ? "Permit2 allowance revoked on Base: \(res.txHash)"
                    : "Permit2 approved on Base: \(res.txHash)"
                self.refreshOpgWalletStatus()
            } catch { self.errorMessage = error.localizedDescription }
        }
    }

    func runDoctor() {
        let viaTor = AppSettings.standard.tokenTor
        let req = contextReq(walletAddress: walletAddress, viaTor: viaTor)
        busyMessage = "Querying on-chain TEERegistry…"; errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            do {
                self.activeTees = try await CloakFFI.invokeDetached("opengradient.list_active_tees", params: req)
                let raw = try await Task.detached { try CloakFFI.invokeRawJSONData("opengradient.doctor", params: req) }.value
                self.doctorSummary = String(decoding: raw, as: UTF8.self)
            } catch { self.errorMessage = error.localizedDescription }
        }
    }

    func runTestPrompt(verifiedX402: Bool, model: String, prompt: String) {
        guard busyMessage == nil else { return }
        let spendPolicy: SpendPolicy
        if verifiedX402 {
            guard let pol = preflightPaidBase(termsMsg: "Accept Beta Wallet Terms before spending Base $OPG via x402.", guardMsg: "Clear the pending Base $OPG payment guard after checking your balance before sending another paid turn.") else { return }
            spendPolicy = pol
        } else {
            guard AppSettings.standard.effectiveSecurityProfile == .privateCloud else { errorMessage = AppSettings.standard.effectiveSecurityProfile.refusalMessage(for: "OpenGradient"); return }
            spendPolicy = AppSettings.spendPolicy(in: .standard)
        }
        let dir = dataDirPath, prof = profileRaw(), tor = torProxyURL(), viaTor = AppSettings.standard.tokenTor, addr = walletAddress, settlement = status?.settlementMode ?? "private"
        if verifiedX402 && addr == nil { errorMessage = "Create an isolated OpenGradient Base wallet first."; return }
        errorMessage = nil
        progressStage = verifiedX402 ? "Authenticating Base $OPG x402 payment…" : "Encrypting → Running in TEE → Verifying…"
        busyMessage = progressStage
        Task {
            defer { self.busyMessage = nil; self.progressStage = nil }
            if verifiedX402 {
                guard await self.authenticateOwner(reason: "Authenticate to sign a Base $OPG x402 payment for OpenGradient.") else { return }
                self.progressStage = "Pinning TLS & signing $OPG x402 → Verifying…"
                self.busyMessage = self.progressStage
            }
            do {
                if verifiedX402, let addr {
                    let bodyObj: [String: Any] = ["model": model, "messages": [["role": "user", "content": prompt]], "max_tokens": 512, "stream": false]
                    let rawRes = try await Self.runVerifiedChatViaXPC(
                        dataDir: dir, profile: prof, viaTor: viaTor, torSocksProxy: tor,
                        skipInnerSpendLedger: false, spendPolicyData: try JSONEncoder().encode(spendPolicy),
                        bodyData: try JSONSerialization.data(withJSONObject: bodyObj),
                        walletAddress: addr, settlementMode: settlement
                    )
                    self.lastResult = try JSONDecoder().decode(OpenGradientChatResultDTO.self, from: rawRes)
                } else {
                    self.lastResult = try await Task.detached(priority: .userInitiated) {
                        var payload: [String: Any] = ["dataDir": dir, "profile": prof, "viaTor": viaTor, "body": ["model": model, "messages": [["role": "user", "content": prompt]], "max_tokens": 512, "stream": true]]
                        if let polData = try? JSONEncoder().encode(spendPolicy), let polObj = try? JSONSerialization.jsonObject(with: polData) { payload["spendPolicy"] = polObj }
                        if let tor { payload["torSocksProxy"] = tor }
                        let rawParams = String(decoding: try JSONSerialization.data(withJSONObject: payload), as: UTF8.self)
                        return try JSONDecoder().decode(OpenGradientChatResultDTO.self, from: try CloakFFI.invokeRawJSONData("opengradient.run_private_chat", rawParamsJSON: rawParams))
                    }.value
                }
                self.refreshStatus()
            } catch { self.errorMessage = error.localizedDescription }
        }
    }

    /// Executes OpenGradient verified Base `$OPG` x402 inference without reading raw private keys in `RegentsCloak`:
    /// probe TEE (no key) -> sign Base `$OPG` Permit2 typed data strictly inside `CloakEVMSigner.xpc` -> submit signed turn.
    nonisolated static func runVerifiedChatViaXPC(
        dataDir: String, profile: String, viaTor: Bool, torSocksProxy: String?, skipInnerSpendLedger: Bool,
        spendPolicyData: Data, bodyData: Data, walletAddress: String, settlementMode: String
    ) async throws -> Data {
        let basePayload = { () throws -> [String: Any] in
            var p: [String: Any] = [
                "dataDir": dataDir, "profile": profile, "viaTor": viaTor,
                "skipInnerSpendLedger": skipInnerSpendLedger,
                "spendPolicy": try JSONSerialization.jsonObject(with: spendPolicyData),
                "body": try JSONSerialization.jsonObject(with: bodyData),
                "walletAddress": walletAddress, "settlementMode": settlementMode,
            ]
            if let torSocksProxy { p["torSocksProxy"] = torSocksProxy }
            return p
        }
        let probeParams = String(decoding: try JSONSerialization.data(withJSONObject: try basePayload()), as: UTF8.self)
        let probeData = try await Task.detached(priority: .userInitiated) {
            try CloakFFI.invokeRawJSONData("opengradient.probe_verified_x402", rawParamsJSON: probeParams)
        }.value
        guard let probe = try JSONSerialization.jsonObject(with: probeData) as? [String: Any],
              let status = probe["status"] as? String else {
            throw NSError(domain: "sh.regents.cloak.opengradient", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid OpenGradient x402 probe response."])
        }
        if status == "completed", let resultObj = probe["result"] {
            return try JSONSerialization.data(withJSONObject: resultObj)
        }
        guard status == "needs_signature",
              let teeId = probe["teeId"] as? String,
              let typedDataJSON = probe["typedDataJson"] as? String,
              let prHeader = probe["paymentRequiredHeader"] as? String,
              let nonceDec = probe["nonceDecimal"] as? String,
              let validAfter = (probe["validAfter"] as? NSNumber)?.uint64Value,
              let deadline = (probe["deadline"] as? NSNumber)?.uint64Value else {
            throw NSError(domain: "sh.regents.cloak.opengradient", code: 2, userInfo: [NSLocalizedDescriptionKey: "Incomplete OpenGradient x402 signature challenge."])
        }
        let sig = try await EVMSignerXPCClient.shared.signTypedData(
            slot: .opengradient, typedDataJSON: typedDataJSON, policy: .baseOpgPermit2Upto, expectedAddress: walletAddress
        )
        var submitPayload = try basePayload()
        submitPayload["teeId"] = teeId
        submitPayload["paymentRequiredHeader"] = prHeader
        submitPayload["nonceDecimal"] = nonceDec
        submitPayload["validAfter"] = validAfter
        submitPayload["deadline"] = deadline
        submitPayload["signatureHex"] = sig.signatureHex
        let submitParams = String(decoding: try JSONSerialization.data(withJSONObject: submitPayload), as: UTF8.self)
        return try await Task.detached(priority: .userInitiated) {
            try CloakFFI.invokeRawJSONData("opengradient.submit_verified_x402", rawParamsJSON: submitParams)
        }.value
    }
}
