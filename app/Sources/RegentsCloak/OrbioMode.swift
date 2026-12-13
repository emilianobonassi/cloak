import AppKit
import CloakChat
import CloakControl
import CloakFFI
import Foundation
import Observation

struct OrbioAccountKeyInfoDTO: Codable, Equatable, Sendable {
    let balanceUsd, usageUsd, limitUsd: Double?; let appFeeBps: UInt32?; let label: String?; let scopes: [String]; let checkedAt: String
}
struct OrbioConnectionStatusDTO: Codable, Equatable, Sendable {
    let state: String; let allowedInCurrentProfile: Bool; let profileNotice: String?; let clientId: String
    let grantedScopes: [String]; let expiresAtUnix: Int64?; let keyInfo: OrbioAccountKeyInfoDTO?; let uncertainReason: String?
}
struct OrbioEvidenceScopeDTO: Codable, Equatable, Sendable {
    let provider, softwareTrust, keySource, upstreamEvidence: String; let composePinned, keyCustodyAppraised: Bool; let honestyNote: String
}
struct OrbioVerificationReceiptDTO: Codable, Equatable, Identifiable, Sendable {
    let operationId: String; let receiptId: String?; let servingProvider, model, protocolName, outcome: String
    let scope: OrbioEvidenceScopeDTO; let attestationChecks, receiptChecks: [String]
    let promptTokens, completionTokens: UInt64?; let costStatus: String; let chargeNotice: String?; let recordedAt: String
    var id: String { operationId }
    private enum CodingKeys: String, CodingKey {
        case operationId, receiptId, servingProvider, model, outcome, scope, attestationChecks, receiptChecks, promptTokens, completionTokens, costStatus, chargeNotice, recordedAt
        case protocolName = "protocol"
    }
}
struct OrbioSuiteStatusDTO: Codable, Equatable, Sendable {
    let connection: OrbioConnectionStatusDTO; let incognitoWorkerReady: Bool; let incognitoWorkerDetail: String
    let torQualified: Bool; let recentReceipts: [OrbioVerificationReceiptDTO]; let unresolvedOperations: Int
}
struct OrbioPendingOAuthDTO: Codable, Equatable, Sendable {
    let state, redirectUri, authUrl: String; let requestedScopes: [String]; let expiresAtUnix: Int64
}
struct OrbioPrivateModelDTO: Codable, Equatable, Identifiable, Sendable {
    let provider, id, name: String; let contextLength, maxOutputTokens: UInt64?; let inputUsdPerMtok, outputUsdPerMtok: Double?
}
struct OrbioGatewayModelDTO: Codable, Equatable, Identifiable, Sendable {
    let id, name: String; let contextLength: UInt64?; let supportsTools, supportsVision: Bool; let inputUsdPerMtok, outputUsdPerMtok: Double?
}
struct OrbioPrivateTextResultDTO: Codable, Equatable, Sendable {
    let operationId, provider, model, text: String; let reasoning: String?; let receipt: OrbioVerificationReceiptDTO
}
struct OrbioToolSpecDTO: Codable, Equatable, Identifiable, Sendable {
    let name, description, category: String; let requiresSocialScope, requiresPublishConsent: Bool; let estimatedCostMicroUsd: UInt64?; var id: String { name }
}
struct OrbioInfraToolSpecDTO: Codable, Equatable, Identifiable, Sendable {
    let name, description: String; let mutatesRemoteState, requiresExpiryConsent: Bool; var id: String { name }
}

@MainActor @Observable
final class OrbioMode {
    var status: OrbioSuiteStatusDTO?
    var privateModels: [OrbioPrivateModelDTO] = []
    var gatewayModels: [OrbioGatewayModelDTO] = []
    var tools: [OrbioToolSpecDTO] = []
    var infraTools: [OrbioInfraToolSpecDTO] = []
    var lastPrivateResult: OrbioPrivateTextResultDTO?
    var lastToolOutput: String?
    var lastInfraOutput: String?
    var doctorSummary: String?
    var busyMessage: String?
    var errorMessage: String?
    var pendingRedirectURL: URL?
    var activeOperationId: String?
    @ObservationIgnored private var handledOAuthStates: Set<String> = []

    var isConnected: Bool { status?.connection.state == "connected" }
    var isRefreshUncertain: Bool { status?.connection.state == "refreshUncertain" }
    var isRevoked: Bool { status?.connection.state == "revoked" }
    var redirectURI: String { Bundle.main.bundleIdentifier?.lowercased().contains(".dev") == true ? "cloak-dev://oauth/orbio/callback" : "cloak://oauth/orbio/callback" }
    private var dataDirPath: String { Launch.layout.support.path }
    private func profileRaw() -> String { AppSettings.standard.securityProfile.rawValue }
    private func wantsTor() -> Bool { AppSettings.standard.orbioTor }
    private func torProxyURL() -> String? { Launch.supervisor.torProxyURL(enabled: AppSettings.standard.orbioTor) }

    func refreshStatus() {
        struct Req: Encodable, Sendable { let dataDir, profile: String; let torSocksProxy: String? }
        let req = Req(dataDir: dataDirPath, profile: profileRaw(), torSocksProxy: torProxyURL())
        Task { [weak self] in
            guard let self else { return }
            do {
                let next: OrbioSuiteStatusDTO = try await CloakFFI.invokeDetached("orbio.status", params: req)
                self.status = next
            } catch {
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func refreshStatusAsync() {
        struct Req: Encodable, Sendable { let dataDir, profile: String; let torSocksProxy: String? }
        let req = Req(dataDir: dataDirPath, profile: profileRaw(), torSocksProxy: torProxyURL())
        Task { [weak self] in
            do { let st: OrbioSuiteStatusDTO = try await CloakFFI.invokeDetached("orbio.status", params: req); self?.status = st }
            catch { self?.errorMessage = error.localizedDescription }
        }
    }

    func startOAuth(extraScopes: [String] = []) {
        guard busyMessage == nil else { return }
        errorMessage = nil
        struct Req: Encodable, Sendable { let dataDir, profile, redirectUri: String; let extraScopes: [String] }
        let req = Req(dataDir: dataDirPath, profile: profileRaw(), redirectUri: redirectURI, extraScopes: extraScopes)
        let shouldStartTor = wantsTor()
        Task { [weak self] in
            guard let self else { return }
            do {
                let pending: OrbioPendingOAuthDTO = try await CloakFFI.invokeDetached("orbio.start_oauth", params: req)
                if shouldStartTor, Launch.supervisor.torSocket == nil, Launch.supervisor.phase.state != .preparing {
                    _ = Launch.supervisor.send(.start)
                }
                guard let url = URL(string: pending.authUrl), url.scheme?.lowercased() == "https" else {
                    self.errorMessage = "Invalid Orbio sign-in URL returned."
                    return
                }
                self.pendingRedirectURL = url
                NSWorkspace.shared.open(url)
            } catch {
                self.errorMessage = error.localizedDescription
            }
        }
    }

    func handleOAuthCallback(url: URL) {
        guard let comps = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return }
        let items = Dictionary((comps.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
        if let err = items["error"], !err.isEmpty { errorMessage = "Orbio sign-in cancelled: \(err)"; return }
        guard let state = items["state"], let code = items["code"], !state.isEmpty, !code.isEmpty else { errorMessage = "Orbio OAuth callback missing state or code."; return }
        guard handledOAuthStates.insert(state).inserted else { return }
        let iss = items["iss"], dataDir = dataDirPath, profile = profileRaw(), viaTor = wantsTor()
        busyMessage = viaTor && Launch.supervisor.torSocket == nil ? "Starting Tor to complete Orbio sign-in…" : "Completing Orbio sign-in…"; errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            if viaTor, Launch.supervisor.torSocket == nil {
                if Launch.supervisor.phase.state != .preparing { _ = Launch.supervisor.send(.start) }
                _ = await Launch.supervisor.settled()
            }
            let tor = self.torProxyURL(); self.busyMessage = "Completing Orbio sign-in…"
            struct Req: Encodable { let dataDir, profile, state, code: String; let iss: String?; let viaTor: Bool; let torSocksProxy: String? }
            do {
                let _: OrbioConnectionStatusDTO = try await Task.detached { try CloakFFI.invoke("orbio.complete_oauth", params: Req(dataDir: dataDir, profile: profile, state: state, code: code, iss: iss, viaTor: viaTor, torSocksProxy: tor)) }.value
                self.refreshStatus()
            } catch {
                self.handledOAuthStates.remove(state)
                self.errorMessage = error.localizedDescription
            }
        }
    }

    private struct BasicReq: Encodable, Sendable { let dataDir, profile: String; let viaTor: Bool; let torSocksProxy: String? }
    private struct ScopedReq<Inner: Encodable & Sendable>: Encodable, Sendable { let dataDir, profile: String; let request: Inner; let spendPolicy: SpendPolicy; let torSocksProxy: String? }

    private func runOrbio<P: Encodable & Sendable, Res: Decodable & Sendable>(
        _ op: String, params: P, busy: String, refreshAfter: Bool = false,
        onError: (@MainActor () -> Void)? = nil, onSuccess: @escaping @MainActor (Res) -> Void
    ) {
        guard busyMessage == nil else { return }
        busyMessage = busy; errorMessage = nil
        Task {
            defer { self.busyMessage = nil }
            do { let res: Res = try await CloakFFI.invokeDetached(op, params: params); onSuccess(res) }
            catch { onError?(); self.errorMessage = error.localizedDescription }
            if refreshAfter { self.refreshStatusAsync() }
        }
    }
    private func runOrbio<Res: Decodable & Sendable>(_ op: String, busy: String, onSuccess: @escaping @MainActor (Res) -> Void) {
        runOrbio(op, params: BasicReq(dataDir: dataDirPath, profile: profileRaw(), viaTor: wantsTor(), torSocksProxy: torProxyURL()), busy: busy, onSuccess: onSuccess)
    }
    private func scopedReq<Inner: Encodable & Sendable>(_ inner: Inner) -> ScopedReq<Inner> {
        ScopedReq(dataDir: dataDirPath, profile: profileRaw(), request: inner, spendPolicy: AppSettings.spendPolicy(in: .standard), torSocksProxy: torProxyURL())
    }
    private func parseArgsJSON(_ raw: String, errorLabel: String) -> AnyCodableValue? {
        guard let data = raw.data(using: .utf8), let parsed = try? JSONDecoder().decode(AnyCodableValue.self, from: data) else {
            errorMessage = "\(errorLabel) arguments must be valid JSON."; return nil
        }
        return parsed
    }

    func refreshBalance() { runOrbio("orbio.refresh_key_info", busy: "Refreshing Orbio balance…") { (_: OrbioAccountKeyInfoDTO) in self.refreshStatus() } }
    func disconnectLocal() {
        errorMessage = nil
        struct Res: Decodable, Sendable { let disconnected: Bool }
        let params = CloakFFIDataDirParams(dataDir: dataDirPath)
        Task { [weak self] in
            guard let self else { return }
            do {
                let _: Res = try await CloakFFI.invokeDetached("orbio.disconnect_local", params: params)
                self.lastPrivateResult = nil
                self.refreshStatus()
            } catch {
                self.errorMessage = error.localizedDescription
            }
        }
    }
    func revokeUpstream() {
        struct Res: Decodable, Sendable { let revoked: Bool }
        runOrbio("orbio.revoke_upstream", busy: "Revoking Orbio access upstream…") { (_: Res) in self.lastPrivateResult = nil; self.refreshStatus() }
    }
    func refreshPrivateModels() { runOrbio("orbio.list_private_models", busy: "Fetching Orbio Incognito models…") { self.privateModels = $0 } }
    func refreshGatewayModels() { runOrbio("orbio.list_gateway_models", busy: "Fetching Orbio Gateway models…") { self.gatewayModels = $0 } }

    func runDoctor(provider: String, model: String) {
        struct Req: Encodable, Sendable { let dataDir, profile, provider, model: String; let viaTor: Bool; let torSocksProxy: String? }
        doctorSummary = nil
        runOrbio("orbio.doctor", params: Req(dataDir: dataDirPath, profile: profileRaw(), provider: provider, model: model, viaTor: wantsTor(), torSocksProxy: torProxyURL()), busy: "Checking attestation evidence for \(provider)…") { (raw: [String: AnyCodableValue]) in
            self.doctorSummary = "Attestation doctor succeeded for \(provider) (\(raw.count) fields verified)."
        }
    }

    func cancelActiveOperation() {
        guard let opId = activeOperationId else { return }; let dataDir = dataDirPath
        struct Req: Encodable { let dataDir, operationId: String }; struct Res: Decodable { let cancelled: Bool }
        Task.detached { let _: Res? = try? CloakFFI.invoke("orbio.cancel", params: Req(dataDir: dataDir, operationId: opId)) }
    }

    func runPrivateText(provider: String, model: String, prompt: String, maxTokens: UInt32?) {
        guard busyMessage == nil else { return }
        struct InnerReq: Encodable, Sendable { let provider, model, prompt: String; let maxTokens: UInt32?; let viaTor: Bool; let operationId: String }
        let opId = UUID().uuidString.lowercased(); activeOperationId = opId
        let req = scopedReq(InnerReq(provider: provider, model: model, prompt: prompt, maxTokens: maxTokens, viaTor: wantsTor(), operationId: opId))
        busyMessage = "Checking evidence → Encrypting → Enclave → Verifying…"; errorMessage = nil
        Task {
            defer { self.busyMessage = nil; if self.activeOperationId == opId { self.activeOperationId = nil } }
            do { self.lastPrivateResult = try await CloakFFI.invokeDetached("orbio.run_private_text", params: req) }
            catch { self.errorMessage = error.localizedDescription }
            self.refreshStatusAsync()
        }
    }

    func refreshTools() { runOrbio("orbio.list_tools", busy: "Fetching Orbio Hosted Tools…") { self.tools = $0 } }

    func invokeTool(name: String, argsJSON: String, publishConfirmed: Bool) {
        guard let parsed = parseArgsJSON(argsJSON, errorLabel: "Tool") else { return }
        struct InnerReq: Encodable, Sendable { let toolName: String; let arguments: AnyCodableValue; let publishConfirmed, viaTor: Bool }
        struct Res: Decodable, Sendable { let result: AnyCodableValue }
        runOrbio("orbio.call_tool", params: scopedReq(InnerReq(toolName: name, arguments: parsed, publishConfirmed: publishConfirmed, viaTor: wantsTor())), busy: "Running Orbio tool \(name)…") { (res: Res) in
            self.lastToolOutput = res.result.prettyText
        }
    }

    func refreshInfraTools() { runOrbio("orbio.list_infra_tools", busy: "Fetching Orbio Infra tools…") { self.infraTools = $0 } }

    func invokeInfra(name: String, argsJSON: String, expiryAccepted: Bool, nonAbortableAccepted: Bool) {
        guard let parsed = parseArgsJSON(argsJSON, errorLabel: "Infra") else { return }
        struct InnerReq: Encodable, Sendable { let toolName: String; let arguments: AnyCodableValue; let expiryDeletionAccepted, nonAbortableAccepted, viaTor: Bool }
        struct Res: Decodable, Sendable { let result: AnyCodableValue; let chargeNotice: String? }
        runOrbio("orbio.call_infra", params: scopedReq(InnerReq(toolName: name, arguments: parsed, expiryDeletionAccepted: expiryAccepted, nonAbortableAccepted: nonAbortableAccepted, viaTor: wantsTor())), busy: "Running Orbio infra \(name)…", refreshAfter: true) { (res: Res) in
            self.lastInfraOutput = res.result.prettyText + (res.chargeNotice.map { "\n\n[\($0)]" } ?? "")
        }
    }
}

enum AnyCodableValue: Codable, Equatable, Sendable {
    case string(String), int(Int64), double(Double), bool(Bool), array([AnyCodableValue]), object([String: AnyCodableValue]), null
    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null } else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let i = try? c.decode(Int64.self) { self = .int(i) } else if let d = try? c.decode(Double.self) { self = .double(d) }
        else if let s = try? c.decode(String.self) { self = .string(s) } else if let a = try? c.decode([AnyCodableValue].self) { self = .array(a) }
        else if let o = try? c.decode([String: AnyCodableValue].self) { self = .object(o) } else { self = .null }
    }
    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .string(let s): try c.encode(s); case .int(let i): try c.encode(i); case .double(let d): try c.encode(d)
        case .bool(let b): try c.encode(b); case .array(let a): try c.encode(a); case .object(let o): try c.encode(o); case .null: try c.encodeNil()
        }
    }
    var prettyText: String {
        let enc = JSONEncoder(); enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        return (try? String(data: enc.encode(self), encoding: .utf8)) ?? ""
    }
}
