import AppKit
import CloakChat
import CloakControl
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
    var pendingCliAuthURL: URL?
    private var cliAuthPollTask: Task<Void, Never>?

    var isPrivateConfigured: Bool { status?.authKind == "developerApiKey" || status?.authKind == "chatSession" }
    var hasPrivateSession: Bool { isPrivateConfigured || status?.authKind == "refreshUncertain" }
    var cliAuthPolling: Bool { cliAuthPollTask != nil }

    nonisolated static func validatedCliAuthURL(_ raw: String) -> URL? {
        guard let c = URLComponents(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              c.scheme?.lowercased() == "https", c.user == nil, c.password == nil, c.port == nil, c.fragment == nil,
              c.host?.lowercased() == "chat.opengradient.ai", c.path == "/cli-auth",
              let cbRaw = c.queryItems?.first(where: { $0.name == "callback" })?.value,
              let cb = URLComponents(string: cbRaw),
              cb.scheme?.lowercased() == "http", cb.user == nil, cb.password == nil, cb.host == "127.0.0.1", cb.path == "/callback",
              let port = cb.port, port > 0 else { return nil }
        return c.url
    }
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

    nonisolated static func validateOpgCap(_ raw: String, allowZero: Bool = false) -> String? {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return "Enter a positive $OPG cap." }
        if allowZero && t == "0" { return nil }
        guard let v = Double(t), v.isFinite, v > 0, v <= 1_000_000 else { return "Cap must be a positive number up to 1,000,000 OPG." }
        return nil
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
        cancelCliAuth(clearSummary: false)
        struct Req: Encodable, Sendable { let dataDir, profile: String; let apiKey: String? }
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        runFFI("opengradient.set_api_key", params: Req(dataDir: dataDirPath, profile: profileRaw(), apiKey: trimmed.isEmpty ? nil : trimmed), refreshAfter: true) { (_: OpenGradientSuiteStatusDTO) in }
    }

    func disconnectPrivate() {
        cancelCliAuth(clearSummary: false)
        runFFI("opengradient.disconnect", params: CloakFFIDataDirParams(dataDir: dataDirPath), refreshAfter: true) { (_: IgnoredRes) in }
    }

    func cancelCliAuth(clearSummary: Bool = true) {
        cliAuthPollTask?.cancel(); cliAuthPollTask = nil; pendingCliAuthURL = nil
        if clearSummary { doctorSummary = nil }
    }

    func openBrowserCliAuth() {
        guard preflight(.ohttp) != nil else { return }
        errorMessage = nil; cancelCliAuth(clearSummary: false)
        struct Req: Encodable, Sendable { let dataDir, profile: String; let callbackPort: UInt16 }
        struct Res: Decodable, Sendable { let authUrl: String; let callbackPort: UInt16 }
        runFFI("opengradient.start_cli_auth", params: Req(dataDir: dataDirPath, profile: profileRaw(), callbackPort: 17661)) { (res: Res) in
            guard AppSettings.standard.effectiveSecurityProfile == .privateCloud else { return }
            guard let url = Self.validatedCliAuthURL(res.authUrl) else {
                self.errorMessage = "Refused unexpected OpenGradient sign-in URL."
                return
            }
            self.pendingCliAuthURL = url
            self.doctorSummary = "Confirm browser sign-in to connect OpenGradient (listening on 127.0.0.1:\(res.callbackPort))…"
        }
    }

    func startCliAuthPolling(for url: URL) {
        guard AppSettings.standard.effectiveSecurityProfile == .privateCloud else { cancelCliAuth(clearSummary: false); return }
        NSWorkspace.shared.open(url)
        cliAuthPollTask?.cancel()
        cliAuthPollTask = Task { [weak self] in
            guard let self else { return }
            defer { self.cliAuthPollTask = nil }
            for _ in 0..<80 {
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                guard !Task.isCancelled, AppSettings.standard.effectiveSecurityProfile == .privateCloud else { return }
                self.refreshStatus()
                if self.status?.authKind == "chatSession" { self.doctorSummary = "OpenGradient connected."; return }
            }
            self.doctorSummary = "Browser sign-in timed out after 2 minutes. Try signing in again if needed."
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

    private enum ActionKind { case ohttp, permit2, x402 }

    private func preflight(_ action: ActionKind) -> SpendPolicy? {
        func fail(_ msg: String) -> SpendPolicy? { errorMessage = msg; return nil }
        guard AppSettings.standard.effectiveSecurityProfile == .privateCloud else { return fail(AppSettings.standard.effectiveSecurityProfile.refusalMessage(for: "OpenGradient")) }
        let policy = AppSettings.spendPolicy(in: .standard)
        guard action != .ohttp else { return policy }
        guard AppSettings.standard.walletTermsAccepted else {
            return fail(action == .permit2 ? "Accept Beta Wallet Terms before approving a Base $OPG Permit2 cap." : "Accept Beta Wallet Terms before spending Base $OPG via x402.")
        }
        guard status?.paymentUncertainPending != true else {
            return fail(action == .permit2 ? "Clear the pending Base $OPG payment guard after checking your balance before approving Permit2." : "Clear the pending Base $OPG payment guard after checking your balance before sending another paid turn.")
        }
        guard !policy.enabled || policy.allowedNetworks.contains(.base) else { return fail("Blocked by Spend Guardrails: Base is disabled under Settings → Connected Apps → Allowed networks.") }
        return policy
    }

    private func authenticatePaidBase(_ action: ActionKind, expectedAddress: String?, reason: String) async -> SpendPolicy? {
        do throws(OwnerAuth.Failure) {
            try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
        } catch {
            if error != .cancelled { self.errorMessage = error.localizedDescription }
            return nil
        }
        guard let policy = preflight(action), walletAddress == expectedAddress else { return nil }
        return policy
    }

    func approvePermit2(opgCap: String) {
        guard busyMessage == nil, preflight(.permit2) != nil else { return }
        let trimmedCap = opgCap.trimmingCharacters(in: .whitespacesAndNewlines), isRevoke = trimmedCap == "0"
        if let capErr = Self.validateOpgCap(trimmedCap, allowZero: true) { errorMessage = capErr; return }
        guard let addr = walletAddress else { errorMessage = "Create an OpenGradient Base wallet first."; return }
        let dir = dataDirPath
        let authReason = isRevoke
            ? "Authenticate to revoke your OpenGradient $OPG Permit2 allowance on Base."
            : "Authenticate to approve a \(trimmedCap) $OPG Permit2 cap on Base."
        busyMessage = isRevoke ? "Authenticating Base $OPG Permit2 revocation…" : "Authenticating Base $OPG Permit2 approval…"
        errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            guard let freshPolicy = await self.authenticatePaidBase(.permit2, expectedAddress: addr, reason: authReason) else { return }
            let prof = self.profileRaw(), tor = self.torProxyURL(), viaTor = AppSettings.standard.tokenTor
            let ffiPolicy = TMFFISpendPolicy(from: freshPolicy)
            self.busyMessage = isRevoke ? "Revoking $OPG Permit2 allowance on Base…" : "Broadcasting bounded $OPG Permit2 approval on Base…"
            struct Req: Encodable, Sendable { let dataDir, profile, address, privateKeyHex, opgCap: String; let torSocksProxy: String?; let viaTor: Bool; let spendPolicy: TMFFISpendPolicy }
            struct Res: Decodable, Sendable { let txHash: String; let confirmed: Bool? }
            do {
                let res: Res = try await Task.detached(priority: .userInitiated) {
                    var keyData = try OpenGradientWalletKeychain.key(); defer { Places.zeroize(&keyData) }
                    return try CloakFFI.invoke(
                        "opengradient.opg_approve_permit2",
                        params: Req(dataDir: dir, profile: prof, address: addr, privateKeyHex: keyData.cloakHexString, opgCap: trimmedCap, torSocksProxy: tor, viaTor: viaTor, spendPolicy: ffiPolicy)
                    )
                }.value
                let verb = isRevoke ? "revocation" : "approval"
                self.doctorSummary = (res.confirmed == true)
                    ? "Permit2 \(verb) confirmed on Base: \(res.txHash)"
                    : "Permit2 \(verb) broadcast on Base (still confirming): \(res.txHash) — select Refresh Balances shortly."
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
        guard busyMessage == nil, let initialPolicy = preflight(verifiedX402 ? .x402 : .ohttp) else { return }
        let dir = dataDirPath, addr = walletAddress, settlement = status?.settlementMode ?? "private"
        if verifiedX402 && addr == nil { errorMessage = "Create an isolated OpenGradient Base wallet first."; return }
        errorMessage = nil
        progressStage = verifiedX402 ? "Authenticating Base $OPG x402 payment…" : "Encrypting → Running in TEE → Verifying…"
        busyMessage = progressStage
        Task {
            defer { self.busyMessage = nil; self.progressStage = nil }
            let effectivePolicy: TMFFISpendPolicy
            if verifiedX402 {
                guard let freshPolicy = await self.authenticatePaidBase(.x402, expectedAddress: addr, reason: "Authenticate to sign a Base $OPG x402 payment for OpenGradient.") else { return }
                effectivePolicy = TMFFISpendPolicy(from: freshPolicy)
                self.progressStage = "Pinning TLS & signing $OPG x402 → Verifying…"
                self.busyMessage = self.progressStage
            } else {
                effectivePolicy = TMFFISpendPolicy(from: initialPolicy)
            }
            let prof = self.profileRaw(), tor = self.torProxyURL(), viaTor = AppSettings.standard.tokenTor
            let op = verifiedX402 ? "opengradient.run_verified_chat" : "opengradient.run_private_chat"
            do {
                self.lastResult = try await Task.detached(priority: .userInitiated) {
                    var payload: [String: Any] = ["dataDir": dir, "profile": prof, "viaTor": viaTor, "body": ["model": model, "messages": [["role": "user", "content": prompt]], "max_tokens": 512, "stream": !verifiedX402]]
                    if let polData = try? JSONEncoder().encode(effectivePolicy), let polObj = try? JSONSerialization.jsonObject(with: polData) { payload["spendPolicy"] = polObj }
                    if let tor { payload["torSocksProxy"] = tor }
                    if verifiedX402, let addr {
                        var keyData = try OpenGradientWalletKeychain.key(); defer { Places.zeroize(&keyData) }
                        payload["walletAddress"] = addr; payload["privateKeyHex"] = keyData.cloakHexString; payload["settlementMode"] = settlement
                    }
                    let rawParams = String(decoding: try JSONSerialization.data(withJSONObject: payload), as: UTF8.self)
                    return try JSONDecoder().decode(OpenGradientChatResultDTO.self, from: try CloakFFI.invokeRawJSONData(op, rawParamsJSON: rawParams))
                }.value
                self.refreshStatus()
            } catch { self.errorMessage = error.localizedDescription }
        }
    }
}
