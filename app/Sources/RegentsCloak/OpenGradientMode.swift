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
    private var cliAuthPollTask: Task<Void, Never>?

    var isPrivateConfigured: Bool { status?.authKind == "developerApiKey" || status?.authKind == "chatSession" }
    private var dataDirPath: String { Launch.layout.support.path }
    private func profileRaw() -> String { AppSettings.standard.securityProfile.rawValue }
    private func torProxyURL() -> String? { Launch.supervisor.torProxyURL(enabled: AppSettings.standard.tokenTor) }

    func willProvisionWallet() { errorMessage = nil }
    func didProvisionWallet() async { refreshStatus(); refreshOpgWalletStatus() }
    func didFailProvisionWallet(_ error: RemoteStop) { errorMessage = error.localizedDescription }

    private func runSync<P: Encodable & Sendable, R: Decodable & Sendable>(_ op: String, params: P, onSuccess: (@MainActor (R) -> Void)? = nil) {
        errorMessage = nil
        Task { [weak self] in
            guard let self else { return }
            do {
                let res: R = try await CloakFFI.invokeDetached(op, params: params)
                onSuccess?(res)
                self.refreshStatus()
            } catch {
                self.errorMessage = error.localizedDescription
            }
        }
    }
    private func runDetached<P: Encodable & Sendable, R: Decodable & Sendable>(_ op: String, params: P, busy: String, onSuccess: @escaping @MainActor (R) -> Void) {
        busyMessage = busy; errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            do { onSuccess(try await CloakFFI.invokeDetached(op, params: params)) }
            catch { self.errorMessage = error.localizedDescription }
        }
    }

    func refreshAll() { Task { await findWallet(); refreshStatus(); loadModels() } }

    func refreshStatus() {
        struct Req: Encodable, Sendable { let dataDir, profile: String; let torSocksProxy, walletAddress: String? }
        let req = Req(dataDir: dataDirPath, profile: profileRaw(), torSocksProxy: torProxyURL(), walletAddress: walletAddress)
        Task { [weak self] in
            guard let self else { return }
            do {
                self.status = try await CloakFFI.invokeDetached("opengradient.status", params: req)
            } catch {
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func loadModels() {
        let params = CloakFFIDataDirParams(dataDir: dataDirPath)
        Task { [weak self] in
            guard let self else { return }
            if let list: [OpenGradientModelInfoDTO] = try? await CloakFFI.invokeDetached("opengradient.list_models", params: params) {
                self.models = list
            }
        }
    }

    func saveApiKey(_ key: String) {
        struct Req: Encodable, Sendable { let dataDir, profile: String; let apiKey: String? }
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        runSync("opengradient.set_api_key", params: Req(dataDir: dataDirPath, profile: profileRaw(), apiKey: trimmed.isEmpty ? nil : trimmed)) { (_: OpenGradientSuiteStatusDTO) in }
    }

    func disconnectPrivate() {
        struct Res: Decodable, Sendable { let disconnected: Bool }
        runSync("opengradient.disconnect", params: CloakFFIDataDirParams(dataDir: dataDirPath)) { (_: Res) in }
    }

    func openBrowserCliAuth() {
        guard AppSettings.standard.securityProfile == .privateCloud else { errorMessage = AppSettings.standard.securityProfile.refusalMessage(for: "OpenGradient"); return }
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
        struct Res: Decodable, Sendable { let expectedPcrHash: String? }
        let trimmed = pin.trimmingCharacters(in: .whitespacesAndNewlines)
        runSync("opengradient.set_pcr_pin", params: Req(dataDir: dataDirPath, pcrHash: trimmed.isEmpty ? nil : trimmed)) { (_: Res) in }
    }

    func setSettlementMode(_ mode: String) {
        struct Req: Encodable, Sendable { let dataDir, settlementMode: String }
        struct Res: Decodable, Sendable { let settlementMode: String }
        runSync("opengradient.set_settlement_mode", params: Req(dataDir: dataDirPath, settlementMode: mode)) { (_: Res) in }
    }

    func clearPaymentGuard() {
        struct Res: Decodable, Sendable { let cleared: Bool }
        runSync("opengradient.clear_payment_guard", params: CloakFFIDataDirParams(dataDir: dataDirPath)) { (_: Res) in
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
        struct Req: Encodable, Sendable { let dataDir, profile, address: String; let torSocksProxy: String?; let viaTor: Bool }
        runDetached("opengradient.opg_status", params: Req(dataDir: dataDirPath, profile: profileRaw(), address: addr, torSocksProxy: torProxyURL(), viaTor: AppSettings.standard.tokenTor), busy: "Checking Base $OPG balance & Permit2 allowance…") {
            self.opgWallet = $0
        }
    }

    private func preflightPaidBase(termsMsg: String, guardMsg: String) -> SpendPolicy? {
        guard AppSettings.standard.securityProfile == .privateCloud else { errorMessage = AppSettings.standard.securityProfile.refusalMessage(for: "OpenGradient"); return nil }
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
            do throws(OwnerAuth.Failure) { try await OwnerAuth.authenticateForSigning(reason: authReason) }
            catch { if error != .cancelled { self.errorMessage = error.localizedDescription }; return }
            self.busyMessage = busyText
            struct Req: Encodable, Sendable { let dataDir, profile, address, privateKeyHex, opgCap: String; let torSocksProxy: String?; let viaTor: Bool; let spendPolicy: TMFFISpendPolicy }
            struct Res: Decodable, Sendable { let txHash: String }
            do {
                let res: Res = try await Task.detached(priority: .userInitiated) {
                    var keyData = try OpenGradientWalletKeychain.key(); defer { Places.zeroize(&keyData) }
                    return try CloakFFI.invoke(
                        "opengradient.opg_approve_permit2",
                        params: Req(dataDir: dir, profile: prof, address: addr, privateKeyHex: keyData.cloakHexString, opgCap: trimmedCap, torSocksProxy: tor, viaTor: viaTor, spendPolicy: ffiPolicy)
                    )
                }.value
                self.doctorSummary = isRevoke
                    ? "Permit2 allowance revoked on Base: \(res.txHash)"
                    : "Permit2 approved on Base: \(res.txHash)"
                self.refreshOpgWalletStatus()
            } catch { self.errorMessage = error.localizedDescription }
        }
    }

    func runDoctor() {
        let dir = dataDirPath, prof = profileRaw(), tor = torProxyURL(), viaTor = AppSettings.standard.tokenTor, addr = walletAddress
        busyMessage = "Querying on-chain TEERegistry…"; errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            struct Req: Encodable, Sendable { let dataDir, profile: String; let torSocksProxy, walletAddress: String?; let viaTor: Bool }
            struct TeesReq: Encodable, Sendable { let dataDir, profile: String; let torSocksProxy: String?; let viaTor: Bool }
            do {
                self.activeTees = try await CloakFFI.invokeDetached("opengradient.list_active_tees", params: TeesReq(dataDir: dir, profile: prof, torSocksProxy: tor, viaTor: viaTor))
                let raw = try await Task.detached { try CloakFFI.invokeRawJSONData("opengradient.doctor", params: Req(dataDir: dir, profile: prof, torSocksProxy: tor, walletAddress: addr, viaTor: viaTor)) }.value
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
            guard AppSettings.standard.securityProfile == .privateCloud else { errorMessage = AppSettings.standard.securityProfile.refusalMessage(for: "OpenGradient"); return }
            spendPolicy = AppSettings.spendPolicy(in: .standard)
        }
        let dir = dataDirPath, prof = profileRaw(), tor = torProxyURL(), viaTor = AppSettings.standard.tokenTor, addr = walletAddress, settlement = status?.settlementMode ?? "private"
        errorMessage = nil; progressStage = verifiedX402 ? "Pinning TLS & signing $OPG x402 → Verifying…" : "Encrypting → Running in TEE → Verifying…"; busyMessage = progressStage
        Task {
            defer { self.busyMessage = nil; self.progressStage = nil }
            do {
                let op = verifiedX402 ? "opengradient.run_verified_chat" : "opengradient.run_private_chat"
                if verifiedX402 && addr == nil { throw NSError(domain: "OpenGradient", code: 2, userInfo: [NSLocalizedDescriptionKey: "Create an isolated OpenGradient Base wallet first."]) }
                self.lastResult = try await Task.detached(priority: .userInitiated) {
                    var payload: [String: Any] = ["dataDir": dir, "profile": prof, "viaTor": viaTor, "body": ["model": model, "messages": [["role": "user", "content": prompt]], "max_tokens": 512, "stream": !verifiedX402]]
                    if let polData = try? JSONEncoder().encode(spendPolicy), let polObj = try? JSONSerialization.jsonObject(with: polData) { payload["spendPolicy"] = polObj }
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
