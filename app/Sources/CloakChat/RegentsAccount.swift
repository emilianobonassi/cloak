import CloakControl
import CloakFFI
import CryptoKit
import Darwin
import Foundation
import Security

public enum RegentsAccountConstants {
    public static let defaultAPIBase = URL(string: "https://regents.sh")!, signDomain = "cloak-regents-link-v1"
    public static let defaultV1Scopes = ["identity:read", "devices:pair", "wallets:read"], defaultTTLSeconds: Int64 = 300
}

public enum RegentsAccountError: Error, LocalizedError, Equatable, Sendable {
    case profileBlocked(String), invalidEndpoint(String), httpsRequired, challengeExpired
    case challengeRejected(String), network(String), protocolError(String), storage(String)

    public var errorDescription: String? {
        switch self {
        case .profileBlocked(let msg), .challengeRejected(let msg), .network(let msg): msg
        case .invalidEndpoint(let msg): "Invalid Regents account endpoint: \(msg)"
        case .httpsRequired: "HTTPS is required for Regents account links (no HTTP or redirects)."
        case .challengeExpired: "This QR code expired. Generate a fresh code to continue."
        case .protocolError(let msg): "Unexpected Regents server response: \(msg)"
        case .storage(let msg): "Could not access local Keychain storage: \(msg)"
        }
    }
}

public struct LinkedPrivyWallet: Codable, Equatable, Hashable, Identifiable, Sendable {
    public var id: String { "\(chainType):\(address.lowercased())" }
    public let chainType: String, address: String, walletClientType: String, readOnly: Bool

    public init(chainType: String, address: String, walletClientType: String, readOnly: Bool = true) {
        self.chainType = chainType; self.address = address; self.walletClientType = walletClientType; self.readOnly = true
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        chainType = try c.decode(String.self, forKey: .chainType); address = try c.decode(String.self, forKey: .address)
        walletClientType = try c.decode(String.self, forKey: .walletClientType); _ = try c.decodeIfPresent(Bool.self, forKey: .readOnly); readOnly = true
    }
}

public struct LinkedRegentsDevice: Codable, Equatable, Hashable, Identifiable, Sendable {
    public var id: String { deviceId }
    public let deviceId: String, platform: String, label: String, boxPubKeyB64Url: String, lastSeenAtUnix: Int64
    public init(deviceId: String, platform: String, label: String, boxPubKeyB64Url: String = "", lastSeenAtUnix: Int64) {
        self.deviceId = deviceId; self.platform = platform; self.label = label; self.boxPubKeyB64Url = boxPubKeyB64Url; self.lastSeenAtUnix = lastSeenAtUnix
    }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        deviceId = try c.decode(String.self, forKey: .deviceId); platform = try c.decode(String.self, forKey: .platform)
        label = try c.decode(String.self, forKey: .label); boxPubKeyB64Url = (try? c.decodeIfPresent(String.self, forKey: .boxPubKeyB64Url)) ?? ""
        lastSeenAtUnix = try c.decode(Int64.self, forKey: .lastSeenAtUnix)
    }
}

public struct RegentsAccountSummary: Codable, Equatable, Sendable {
    public let privyUserId: String, handle: String?, displayName: String?, linkedWallets: [LinkedPrivyWallet], linkedDevices: [LinkedRegentsDevice]

    public init(privyUserId: String, handle: String? = nil, displayName: String? = nil, linkedWallets: [LinkedPrivyWallet] = [], linkedDevices: [LinkedRegentsDevice] = []) {
        self.privyUserId = privyUserId; self.handle = handle; self.displayName = displayName
        self.linkedWallets = linkedWallets.map { LinkedPrivyWallet(chainType: $0.chainType, address: $0.address, walletClientType: $0.walletClientType, readOnly: true) }
        self.linkedDevices = linkedDevices
    }

    public var primaryLabel: String {
        [handle, displayName].compactMap { $0 }.first { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } ?? privyUserId
    }
}

public struct PendingRegentsDeviceLink: Sendable, CustomDebugStringConvertible {
    public let linkId: String, shortCode: String, qrUrl: URL, pollIntervalSeconds: Int, expiresAtUnix: Int64
    public let requestedScopes: [String], deviceSigningPubKeyB64Url: String, deviceBoxPubKeyB64Url: String
    let pkceVerifier: String, signingPrivateKeyRaw: Data

    public var debugDescription: String {
        "PendingRegentsDeviceLink(linkId: \(linkId), shortCode: \(shortCode), qrUrl: \(qrUrl.absoluteString), expiresAtUnix: \(expiresAtUnix), pkceVerifier: <redacted>, signingPrivateKeyRaw: <redacted>)"
    }
}

public enum RegentsDeviceLinkPollStatus: Equatable, Sendable {
    case pending(expiresAtUnix: Int64), approved(deviceId: String, account: RegentsAccountSummary), denied, expired, consumed
}

public struct RegentsAccountStatus: Equatable, Sendable {
    public let connected: Bool, suspendedByProfile: Bool, allowedInCurrentProfile: Bool
    public let profileNotice: String?, deviceId: String?, account: RegentsAccountSummary?, sessionExpiresAtUnix: Int64?
}

public struct SealedRegentsAccountSession: Codable, Equatable, Sendable, CustomDebugStringConvertible {
    public let version: Int, deviceId: String, deviceSessionToken: String, sessionExpiresAtUnix: Int64
    public let deviceSigningPubKeyB64Url: String, deviceBoxPubKeyB64Url: String
    public var account: RegentsAccountSummary

    public var debugDescription: String {
        "SealedRegentsAccountSession(version: \(version), deviceId: \(deviceId), deviceSessionToken: <redacted>, sessionExpiresAtUnix: \(sessionExpiresAtUnix), account: \(account.privyUserId))"
    }
}
private func decodeFlexibleID<K: CodingKey>(_ c: KeyedDecodingContainer<K>, forKey key: K) -> String {
    if let s = try? c.decode(String.self, forKey: key) { return s }
    if let i = try? c.decode(Int64.self, forKey: key) { return String(i) }
    return ""
}
public struct RegentsDirectoryEntry: Codable, Equatable, Identifiable, Sendable {
    public var id: String { deviceId }
    public let deviceId, platform, label: String
    public var boxPubKeyB64Url, tailscaleOrigin, fingerprint: String?
    public var activeAtKeyboard: Bool?, lastSeenAtUnix: Int64?
}
public struct RegentsDirectorySprite: Codable, Equatable, Identifiable, Sendable {
    public let id, spriteName, status: String; public let url, observedAt: String?; public let wakeOnOpenOnly: Bool
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = decodeFlexibleID(c, forKey: .id); spriteName = (try? c.decode(String.self, forKey: .spriteName)) ?? ""
        url = try? c.decodeIfPresent(String.self, forKey: .url); status = (try? c.decode(String.self, forKey: .status)) ?? "stopped"
        observedAt = try? c.decodeIfPresent(String.self, forKey: .observedAt); wakeOnOpenOnly = (try? c.decode(Bool.self, forKey: .wakeOnOpenOnly)) ?? true
    }
}
public struct RegentsDirectoryAgent: Codable, Equatable, Identifiable, Sendable {
    public let id, name, harness, wallet: String; public let lastContactAt: String?
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = decodeFlexibleID(c, forKey: .id); name = (try? c.decode(String.self, forKey: .name)) ?? ""
        harness = (try? c.decode(String.self, forKey: .harness)) ?? ""; wallet = (try? c.decode(String.self, forKey: .wallet)) ?? ""
        lastContactAt = try? c.decodeIfPresent(String.self, forKey: .lastContactAt)
    }
}
public struct RegentsDirectoryResponse: Codable, Equatable, Sendable {
    public var privyUserId: String = "", desktopActiveAtKeyboard: Bool = false
    public var cloakDesktops: [RegentsDirectoryEntry] = [], cloudSprites: [RegentsDirectorySprite] = [], siwaAgents: [RegentsDirectoryAgent] = []
}
public struct RegentsInboxItem: Codable, Equatable, Identifiable, Sendable {
    public let id, kind: String
    public var approvalKind, externalId, machineId, machineName: String?
    public let title, summary, status: String
    public var pushSuppressedReason, createdAt, expiresAt, updatedAt: String?
}
public struct RegentsInboxResponse: Codable, Equatable, Sendable {
    public var desktopActiveAtKeyboard: Bool = false, items: [RegentsInboxItem] = []
}
public struct RegentsInboxCreateResponse: Codable, Equatable, Sendable {
    public let item: RegentsInboxItem; public let suppressMobilePush: Bool
}
public struct RegentsInboxApprovalRequest: Codable, Equatable, Sendable {
    public var kind: String = "cloak_approval", approvalKind, externalId, machineId, machineName: String?
    public let title, summary: String
    public var expiresAt: String?
}
public struct RegentsTechtreeOrder: Codable, Equatable, Identifiable, Sendable {
    public let id, title, lane, state: String
    public let offer, paymentRail, payerWallet, paymentTransactionHash, preferredModel: String?
    public let stage, verdict, requestedAt, deliveredAt: String?
    public let progressPercent: Int?
    public let active, packageReady: Bool
    public let packageFilename, packageSha256, downloadUrl, orderUrl, fileverseOutputUrl: String?

    enum CodingKeys: String, CodingKey {
        case id, title, lane, offer, state, active, stage, verdict
        case paymentRail = "payment_rail"
        case payerWallet = "payer_wallet"
        case paymentTransactionHash = "payment_transaction_hash"
        case preferredModel = "preferred_model"
        case progressPercent = "progress_percent"
        case requestedAt = "requested_at"
        case deliveredAt = "delivered_at"
        case packageReady = "package_ready"
        case packageFilename = "package_filename"
        case packageSha256 = "package_sha256"
        case downloadUrl = "download_url"
        case orderUrl = "order_url"
        case fileverseOutputUrl = "fileverse_output_url"
    }

    public var paymentRailDisplay: String {
        switch paymentRail {
        case "base_x402": "Base x402"
        case "tempo_mpp": "Tempo MPP"
        case "arc_x402": "Arc x402"
        case "arc_mpp": "Arc MPP"
        case "stripe_mpp": "Stripe MPP"
        case "stripe_checkout": "Stripe"
        default: paymentRail ?? lane.capitalized
        }
    }
}

public struct RegentsTechtreeOrdersResponse: Codable, Equatable, Sendable {
    public let orders: [RegentsTechtreeOrder]
}

public struct RegentsTechtreeDownloadResult: Equatable, Sendable {
    public let orderId: String
    public let savedURL: URL
    public let filename: String
    public let sha256: String
    public let sizeBytes: Int
}

public protocol RegentsAccountSessionStorage: Sendable {
    func load() throws(RegentsAccountError) -> SealedRegentsAccountSession?
    func save(_ session: SealedRegentsAccountSession) throws(RegentsAccountError)
    func clear() throws(RegentsAccountError)
}

public struct KeychainRegentsAccountStorage: RegentsAccountSessionStorage {
    private let service: String, accountName: String, label: String

    public init(service: String = KeychainStore.service("sh.regents.cloak.regents-account"), accountName: String = "regents-account-session-v1", label: String = "Regents Cloak Account Session") {
        self.service = service; self.accountName = accountName; self.label = label
    }

    private var item: [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: accountName] }

    public func load() throws(RegentsAccountError) -> SealedRegentsAccountSession? {
        let r = KeychainStore.readData(matching: item, migrationLabel: label)
        if r.status == errSecItemNotFound { return nil }
        guard r.status == errSecSuccess, let data = r.data else { throw .storage("status \(r.status)") }
        do { return try JSONDecoder().decode(SealedRegentsAccountSession.self, from: data) } catch { throw .protocolError("saved session unreadable") }
    }

    public func save(_ session: SealedRegentsAccountSession) throws(RegentsAccountError) {
        let data: Data; do { data = try JSONEncoder().encode(session) } catch { throw .storage("encode failed") }
        let s = KeychainStore.upsert(base: item, label: label, data: data); guard s == errSecSuccess else { throw .storage("save status \(s)") }
    }

    public func clear() throws(RegentsAccountError) {
        let s = KeychainStore.delete(matching: item); guard s == errSecSuccess || s == errSecItemNotFound else { throw .storage("delete status \(s)") }
    }
}

public enum RegentsAccountLimits {
    public static let maxJSONResponseBytes = 2 * 1024 * 1024
    public static let maxTechtreePackageBytes = 32 * 1024 * 1024
}

private func formatByteLimit(_ bytes: Int) -> String {
    bytes % (1024 * 1024) == 0 ? "\(bytes / (1024 * 1024)) MiB" : "\(bytes) bytes"
}

public struct RegentsHTTPResponse: Sendable {
    public let statusCode: Int, body: Data, headers: [String: String]
    public init(statusCode: Int, body: Data, headers: [String: String] = [:]) {
        self.statusCode = statusCode; self.body = body
        var normalized: [String: String] = [:]
        for (k, v) in headers { normalized[k.lowercased()] = v }
        self.headers = normalized
    }
}

public protocol RegentsAccountTransport: Sendable {
    func send(_ request: URLRequest) async throws(RegentsAccountError) -> RegentsHTTPResponse
    func send(_ request: URLRequest, maxResponseBytes: Int) async throws(RegentsAccountError) -> RegentsHTTPResponse
}

public extension RegentsAccountTransport {
    func send(_ request: URLRequest, maxResponseBytes: Int) async throws(RegentsAccountError) -> RegentsHTTPResponse {
        let resp = try await send(request)
        guard resp.body.count <= maxResponseBytes else {
            throw .protocolError("response exceeded \(formatByteLimit(maxResponseBytes)) limit")
        }
        return resp
    }
}

public final class NoRedirectRegentsTransport: RegentsAccountTransport, Sendable {
    public static let defaultMaxResponseBytes = RegentsAccountLimits.maxJSONResponseBytes
    private let session = URLSession.cloakEphemeralNoRedirect(requestTimeout: 20, resourceTimeout: 60) {
        $0.httpCookieAcceptPolicy = .never
    }
    public init() {}

    public func send(_ request: URLRequest) async throws(RegentsAccountError) -> RegentsHTTPResponse {
        try await send(request, maxResponseBytes: Self.defaultMaxResponseBytes)
    }

    public func send(_ request: URLRequest, maxResponseBytes: Int) async throws(RegentsAccountError) -> RegentsHTTPResponse {
        do {
            let (data, http) = try await session.cloakBoundedData(for: request, maxBytes: maxResponseBytes)
            guard data.count <= maxResponseBytes else {
                throw RegentsAccountError.protocolError("response exceeded \(formatByteLimit(maxResponseBytes)) limit")
            }
            var normalizedHeaders: [String: String] = [:]
            for (k, v) in http.allHeaderFields {
                if let ks = k as? String, let vs = v as? String {
                    normalizedHeaders[ks.lowercased()] = vs
                }
            }
            return RegentsHTTPResponse(statusCode: http.statusCode, body: data, headers: normalizedHeaders)
        } catch let err as RegentsAccountError {
            throw err
        } catch let err as URLError where err.code == .dataLengthExceedsMaximum {
            throw .protocolError("response exceeded \(formatByteLimit(maxResponseBytes)) limit")
        } catch let err as URLError where err.code == .badServerResponse {
            throw .protocolError("non-HTTP response")
        } catch {
            throw .network(error.localizedDescription)
        }
    }
}

public enum RegentsAccountCrypto {
    private struct PKCEPairRes: Decodable { let verifier, challenge: String }
    private struct VerifierReq: Encodable { let verifier: String }
    private struct ChallengeRes: Decodable { let challenge: String }
    private struct PollMsgReq: Encodable { let linkId, pkceVerifier: String }
    private struct MsgRes: Decodable { let message: String }
    private struct VerifyReq: Encodable { let publicKeyB64, signatureB64, linkId, pkceVerifier: String }
    private struct ValidRes: Decodable { let valid: Bool }

    public static func base64URLNoPad(_ data: Data) -> String {
        data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }
    public static func generatePKCEPair() -> (verifier: String, challengeS256: String) {
        if let p: PKCEPairRes = try? CloakFFI.invoke("regents_account.generate_pkce_pair") { return (p.verifier, p.challenge) }
        var bytes = [UInt8](repeating: 0, count: 32)
        if SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) != errSecSuccess {
            bytes = (0..<32).map { _ in UInt8.random(in: 0...255) }
        }
        let verifier = base64URLNoPad(Data(bytes))
        return (verifier, pkceS256Challenge(for: verifier))
    }
    public static func pkceS256Challenge(for verifier: String) -> String {
        if let res: ChallengeRes = try? CloakFFI.invoke("regents_account.compute_pkce_s256_challenge", params: VerifierReq(verifier: verifier)) {
            return res.challenge
        }
        return base64URLNoPad(Data(SHA256.hash(data: Data(verifier.utf8))))
    }
    public static func canonicalPollMessage(linkId: String, pkceVerifier: String) -> String {
        if let res: MsgRes = try? CloakFFI.invoke("regents_account.canonical_link_poll_message", params: PollMsgReq(linkId: linkId, pkceVerifier: pkceVerifier)) {
            return res.message
        }
        return "\(RegentsAccountConstants.signDomain):\(linkId):\(pkceVerifier)"
    }
    public static func verifyPollSignature(publicKeyB64Url: String, linkId: String, pkceVerifier: String, signatureB64Url: String) -> Bool {
        (try? CloakFFI.invoke("regents_account.verify_link_poll_signature", params: VerifyReq(publicKeyB64: publicKeyB64Url, signatureB64: signatureB64Url, linkId: linkId, pkceVerifier: pkceVerifier)) as ValidRes)?.valid ?? false
    }
}

public struct RegentsAccountClient: Sendable {
    public let apiBase: URL, allowLoopbackHTTPForTests: Bool
    public let storage: any RegentsAccountSessionStorage, transport: any RegentsAccountTransport, nowUnix: @Sendable () -> Int64

    public init(
        apiBase: URL = RegentsAccountConstants.defaultAPIBase, allowLoopbackHTTPForTests: Bool = false,
        storage: any RegentsAccountSessionStorage = KeychainRegentsAccountStorage(),
        transport: any RegentsAccountTransport = NoRedirectRegentsTransport(),
        nowUnix: @escaping @Sendable () -> Int64 = { Int64(Date().timeIntervalSince1970) }
    ) throws(RegentsAccountError) {
        try Self.validateURL(apiBase, allowLoopbackHTTP: allowLoopbackHTTPForTests)
        self.apiBase = apiBase; self.allowLoopbackHTTPForTests = allowLoopbackHTTPForTests; self.storage = storage; self.transport = transport; self.nowUnix = nowUnix
    }

    public static func assertAllowed(in profile: SecurityProfile) throws(RegentsAccountError) {
        guard profile.allowsCloudIntegrations else { throw .profileBlocked(profile.refusalMessage(for: "Regents Account (Privy)")) }
    }

    public static func validateURL(_ url: URL, allowLoopbackHTTP: Bool) throws(RegentsAccountError) {
        guard let c = URLComponents(url: url, resolvingAgainstBaseURL: true), let scheme = c.scheme?.lowercased(), let host = c.host?.lowercased(), !host.isEmpty else {
            throw .invalidEndpoint(url.absoluteString)
        }
        if c.user != nil || c.password != nil { throw .invalidEndpoint("embedded URL credentials are not allowed") }
        if scheme == "https" || (scheme == "http" && allowLoopbackHTTP && (host == "127.0.0.1" || host == "localhost")) { return }
        throw .httpsRequired
    }

    public static func validateSameOrigin(_ url: URL, base: URL) throws(RegentsAccountError) {
        guard let cand = URLComponents(url: url, resolvingAgainstBaseURL: true),
              let origin = URLComponents(url: base, resolvingAgainstBaseURL: true),
              let cScheme = cand.scheme?.lowercased(), let oScheme = origin.scheme?.lowercased(),
              let cHost = cand.host?.lowercased(), let oHost = origin.host?.lowercased() else {
            throw .invalidEndpoint(url.absoluteString)
        }
        let cPort = cand.port ?? (cScheme == "https" ? 443 : 80)
        let oPort = origin.port ?? (oScheme == "https" ? 443 : 80)
        guard cScheme == oScheme, cHost == oHost, cPort == oPort else {
            throw .invalidEndpoint("qrUrl origin does not match configured Regents API base")
        }
    }

    public func status(in profile: SecurityProfile) throws(RegentsAccountError) -> RegentsAccountStatus {
        let allowed = profile.allowsCloudIntegrations
        guard let s = try storage.load() else {
            return RegentsAccountStatus(connected: false, suspendedByProfile: false, allowedInCurrentProfile: allowed,
                                        profileNotice: allowed ? nil : profile.refusalMessage(for: "Regents Account (Privy)"),
                                        deviceId: nil, account: nil, sessionExpiresAtUnix: nil)
        }
        if nowUnix() >= s.sessionExpiresAtUnix {
            return RegentsAccountStatus(connected: false, suspendedByProfile: false, allowedInCurrentProfile: allowed,
                                        profileNotice: "Regents Account session expired; reconnect to refresh.",
                                        deviceId: nil, account: nil, sessionExpiresAtUnix: s.sessionExpiresAtUnix)
        }
        return RegentsAccountStatus(connected: true, suspendedByProfile: !allowed, allowedInCurrentProfile: allowed,
                                    profileNotice: allowed ? nil : "Regents Account paused under \(profile.title) (zero background requests).",
                                    deviceId: s.deviceId, account: s.account, sessionExpiresAtUnix: s.sessionExpiresAtUnix)
    }

    public static func validateOptionalTailscaleOrigin(_ raw: String?) throws(RegentsAccountError) -> String? {
        guard let t = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty else { return nil }
        guard CloakPairingPayload.isValidTailscaleOrigin(t) else { throw .invalidEndpoint("tailscaleOrigin must be an https://*.ts.net origin.") }
        return t.hasSuffix("/") ? String(t.dropLast()) : t
    }

    public func startDeviceLink(profile: SecurityProfile, deviceLabel: String, platform: String = "macos", cloakVersion: String, tailscaleOrigin: String? = nil, fingerprint: String? = nil) async throws(RegentsAccountError) -> PendingRegentsDeviceLink {
        try Self.assertAllowed(in: profile)
        let validTS = try Self.validateOptionalTailscaleOrigin(tailscaleOrigin)
        let cleanFP = fingerprint.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.flatMap { $0.isEmpty ? nil : $0 }
        let signingKey = Curve25519.Signing.PrivateKey(), boxKey = Curve25519.KeyAgreement.PrivateKey()
        let signingPubB64 = RegentsAccountCrypto.base64URLNoPad(signingKey.publicKey.rawRepresentation)
        let boxPubB64 = RegentsAccountCrypto.base64URLNoPad(boxKey.publicKey.rawRepresentation)
        let (verifier, challenge) = RegentsAccountCrypto.generatePKCEPair()
        struct StartBody: Encodable { let deviceLabel, platform, cloakVersion, deviceSigningPubKeyB64Url, deviceBoxPubKeyB64Url, pkceChallengeS256: String; let requestedScopes: [String]; let tailscaleOrigin, fingerprint: String? }
        struct StartReply: Decodable { let linkId, shortCode, qrUrl: String; let pollIntervalSeconds: Int?; let expiresAtUnix: Int64 }

        let startBody = try encodeJSON(StartBody(deviceLabel: deviceLabel.trimmingCharacters(in: .whitespacesAndNewlines), platform: platform, cloakVersion: cloakVersion,
                                                 deviceSigningPubKeyB64Url: signingPubB64, deviceBoxPubKeyB64Url: boxPubB64, pkceChallengeS256: challenge,
                                                 requestedScopes: RegentsAccountConstants.defaultV1Scopes, tailscaleOrigin: validTS, fingerprint: cleanFP), error: "could not encode start request")
        let resp = try await sendRequest(path: "api/v1/cloak/device-link/start", method: "POST", bodyData: startBody)
        guard (200..<300).contains(resp.statusCode) else { throw .network("Regents link service returned HTTP \(resp.statusCode).") }
        let wire: StartReply = try decodeJSON(resp.body, error: "malformed start reply")
        guard let qrURL = URL(string: wire.qrUrl) else { throw .protocolError("invalid qrUrl") }
        try Self.validateURL(qrURL, allowLoopbackHTTP: allowLoopbackHTTPForTests)
        try Self.validateSameOrigin(qrURL, base: apiBase)
        return PendingRegentsDeviceLink(linkId: wire.linkId, shortCode: wire.shortCode, qrUrl: qrURL, pollIntervalSeconds: max(1, min(30, wire.pollIntervalSeconds ?? 2)),
                                        expiresAtUnix: wire.expiresAtUnix, requestedScopes: RegentsAccountConstants.defaultV1Scopes,
                                        deviceSigningPubKeyB64Url: signingPubB64, deviceBoxPubKeyB64Url: boxPubB64, pkceVerifier: verifier, signingPrivateKeyRaw: signingKey.rawRepresentation)
    }

    public func pollDeviceLink(profile: SecurityProfile, pending: PendingRegentsDeviceLink, currentProfile: (@Sendable () -> SecurityProfile)? = nil) async throws(RegentsAccountError) -> RegentsDeviceLinkPollStatus {
        try Self.assertAllowed(in: profile)
        if nowUnix() >= pending.expiresAtUnix { throw .challengeExpired }
        let sigB64: String
        do {
            let key = try Curve25519.Signing.PrivateKey(rawRepresentation: pending.signingPrivateKeyRaw)
            sigB64 = RegentsAccountCrypto.base64URLNoPad(try key.signature(for: Data(RegentsAccountCrypto.canonicalPollMessage(linkId: pending.linkId, pkceVerifier: pending.pkceVerifier).utf8)))
        } catch { throw .protocolError("could not sign poll request") }
        struct PollBody: Encodable { let linkId, pkceVerifier, deviceSignatureB64Url: String }
        struct PollReply: Decodable { let status: String; let expiresAtUnix, sessionExpiresAtUnix: Int64?; let deviceId, deviceSessionToken: String?; let account: RegentsAccountSummary? }

        let pollBody = try encodeJSON(PollBody(linkId: pending.linkId, pkceVerifier: pending.pkceVerifier, deviceSignatureB64Url: sigB64), error: "could not encode poll request")
        let resp = try await sendRequest(path: "api/v1/cloak/device-link/poll", method: "POST", bodyData: pollBody)
        try Self.assertAllowed(in: currentProfile?() ?? profile)
        if resp.statusCode == 410 { return .expired }
        if resp.statusCode >= 400 && resp.statusCode != 403 {
            throw .network("Regents poll service returned HTTP \(resp.statusCode).")
        }
        let wire: PollReply = try decodeJSON(resp.body, error: "malformed poll reply")
        switch wire.status {
        case "pending" where (200..<300).contains(resp.statusCode): return .pending(expiresAtUnix: wire.expiresAtUnix ?? pending.expiresAtUnix)
        case "denied": return .denied; case "expired": return .expired; case "consumed": return .consumed
        case "approved" where (200..<300).contains(resp.statusCode):
            guard let deviceId = wire.deviceId, let token = wire.deviceSessionToken, let account = wire.account else { throw .protocolError("incomplete approved reply") }
            let normalized = normalizeAccount(account)
            try storage.save(SealedRegentsAccountSession(version: 1, deviceId: deviceId, deviceSessionToken: token,
                                                         sessionExpiresAtUnix: wire.sessionExpiresAtUnix ?? (nowUnix() + 30 * 86_400),
                                                         deviceSigningPubKeyB64Url: pending.deviceSigningPubKeyB64Url, deviceBoxPubKeyB64Url: pending.deviceBoxPubKeyB64Url, account: normalized))
            return .approved(deviceId: deviceId, account: normalized)
        default: throw .protocolError("unknown or disallowed poll status \(wire.status) (HTTP \(resp.statusCode))")
        }
    }

    private func loadActiveSession() throws(RegentsAccountError) -> SealedRegentsAccountSession {
        guard let session = try storage.load() else { throw .challengeRejected("No Regents account is connected.") }
        if nowUnix() >= session.sessionExpiresAtUnix {
            try? storage.clear()
            throw .challengeExpired
        }
        return session
    }

    private func clearSessionIfMatches(_ token: String) {
        if let current = try? storage.load(), current.deviceSessionToken == token {
            try? storage.clear()
        }
    }

    private func sendAuthenticated(profile: SecurityProfile, path: String, method: String, bodyData: Data? = nil, label: String) async throws(RegentsAccountError) -> (SealedRegentsAccountSession, Data) {
        try Self.assertAllowed(in: profile)
        let session = try loadActiveSession()
        let resp = try await sendRequest(path: path, method: method, bearer: session.deviceSessionToken, bodyData: bodyData)
        if resp.statusCode == 401 || resp.statusCode == 403 {
            clearSessionIfMatches(session.deviceSessionToken)
            throw .challengeRejected("Regents session was revoked; local session cleared.")
        }
        guard (200..<300).contains(resp.statusCode) else { throw .network("\(label) returned HTTP \(resp.statusCode).") }
        return (session, resp.body)
    }

    public func refreshSummary(profile: SecurityProfile) async throws(RegentsAccountError) -> RegentsAccountSummary {
        var (session, body) = try await sendAuthenticated(profile: profile, path: "api/v1/cloak/account/summary", method: "GET", label: "Account summary")
        let normalized = normalizeAccount(try decodeJSON(body, error: "malformed account summary"))
        guard let current = try storage.load(), current.deviceSessionToken == session.deviceSessionToken else {
            throw .challengeRejected("Regents session was disconnected during refresh.")
        }
        session.account = normalized; try storage.save(session); return normalized
    }
    public func reportPresence(profile: SecurityProfile, activeAtKeyboard: Bool, idleSeconds: Int? = nil, tailscaleOrigin: String? = nil, fingerprint: String? = nil) async throws(RegentsAccountError) {
        try Self.assertAllowed(in: profile)
        let validTS = try Self.validateOptionalTailscaleOrigin(tailscaleOrigin)
        let cleanFP = fingerprint.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.flatMap { $0.isEmpty ? nil : $0 }
        struct PresenceBody: Encodable { let activeAtKeyboard: Bool; let idleSeconds: Int?; let tailscaleOrigin, fingerprint: String? }
        let body = try encodeJSON(PresenceBody(activeAtKeyboard: activeAtKeyboard, idleSeconds: idleSeconds.map { max(0, $0) }, tailscaleOrigin: validTS, fingerprint: cleanFP), error: "could not encode presence")
        _ = try await sendAuthenticated(profile: profile, path: "api/v1/cloak/presence", method: "POST", bodyData: body, label: "Presence update")
    }
    public func fetchDirectory(profile: SecurityProfile) async throws(RegentsAccountError) -> RegentsDirectoryResponse {
        let (_, body) = try await sendAuthenticated(profile: profile, path: "api/v1/cloak/directory", method: "GET", label: "Directory")
        return try decodeJSON(body, error: "malformed directory response")
    }
    public func fetchInbox(profile: SecurityProfile) async throws(RegentsAccountError) -> RegentsInboxResponse {
        let (_, body) = try await sendAuthenticated(profile: profile, path: "api/v1/cloak/inbox", method: "GET", label: "Inbox")
        return try decodeJSON(body, error: "malformed inbox response")
    }
    public func postInboxApproval(profile: SecurityProfile, request: RegentsInboxApprovalRequest) async throws(RegentsAccountError) -> RegentsInboxCreateResponse {
        let reqBody = try encodeJSON(request, error: "could not encode inbox approval")
        let (_, body) = try await sendAuthenticated(profile: profile, path: "api/v1/cloak/inbox", method: "POST", bodyData: reqBody, label: "Inbox approval")
        return try decodeJSON(body, error: "malformed inbox create response")
    }
    public func fetchTechtreeOrders(profile: SecurityProfile) async throws(RegentsAccountError) -> [RegentsTechtreeOrder] {
        let (_, body) = try await sendAuthenticated(profile: profile, path: "api/v1/account/techtree/orders", method: "GET", label: "Techtree orders")
        let reply: RegentsTechtreeOrdersResponse = try decodeJSON(body, error: "malformed Techtree orders response")
        return reply.orders
    }
    public func downloadTechtreeOrderPackage(
        profile: SecurityProfile,
        orderId: String,
        expectedSha256: String? = nil,
        preferredFilename: String? = nil,
        destinationDirectory: URL? = nil
    ) async throws(RegentsAccountError) -> RegentsTechtreeDownloadResult {
        try Self.assertAllowed(in: profile)
        let safeId = orderId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !safeId.isEmpty, safeId.count <= 64,
              safeId.unicodeScalars.allSatisfy({ CharacterSet(charactersIn: "0123456789abcdefABCDEF-").contains($0) })
        else { throw .invalidEndpoint("Invalid Techtree order id.") }

        let expectedSha: String?
        if let rawExpected = expectedSha256 {
            guard let parsed = Self.parseSHA256Hex(rawExpected) else {
                throw .protocolError("Order SHA-256 checksum is missing or malformed; download blocked.")
            }
            expectedSha = parsed
        } else {
            expectedSha = nil
        }

        let session = try loadActiveSession()
        let path = "api/v1/account/techtree/orders/\(safeId)/package"
        let resp = try await sendRequest(
            path: path,
            method: "GET",
            bearer: session.deviceSessionToken,
            accept: "application/gzip, application/octet-stream, */*",
            maxResponseBytes: RegentsAccountLimits.maxTechtreePackageBytes
        )
        if resp.statusCode == 401 || resp.statusCode == 403 {
            clearSessionIfMatches(session.deviceSessionToken)
            throw .challengeRejected("Regents session was revoked; local session cleared.")
        }
        if resp.statusCode == 409 { throw .protocolError("This Techtree order package is not delivered yet.") }
        guard (200..<300).contains(resp.statusCode) else { throw .network("Techtree package download returned HTTP \(resp.statusCode).") }

        guard let rawHeaderSha = resp.headers["x-package-sha256"],
              let headerSha = Self.parseSHA256Hex(rawHeaderSha)
        else {
            throw .protocolError("Downloaded Techtree package is missing a valid X-Package-SHA256 checksum header.")
        }
        let computedSha = SHA256.hash(data: resp.body).map { String(format: "%02x", $0) }.joined()
        guard computedSha == headerSha else {
            throw .protocolError("Downloaded Techtree package failed X-Package-SHA256 verification.")
        }
        if let expectedSha, expectedSha != headerSha || expectedSha != computedSha {
            throw .protocolError("Downloaded Techtree package SHA-256 did not match order digest.")
        }

        let headerFilename: String? = resp.headers["content-disposition"].flatMap { cd in
            guard let range = cd.range(of: "filename=") else { return nil }
            let tail = cd[range.upperBound...].split(separator: ";").first.map(String.init) ?? ""
            return tail.trimmingCharacters(in: CharacterSet(charactersIn: " \"'"))
        }
        let filename = Self.sanitizePackageFilename(preferredFilename ?? headerFilename, orderId: safeId)
        let dir = destinationDirectory ?? FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first ?? FileManager.default.temporaryDirectory
        let dest = try Self.saveVerifiedPackageAtomically(data: resp.body, in: dir, filename: filename)
        return RegentsTechtreeDownloadResult(orderId: safeId, savedURL: dest, filename: dest.lastPathComponent, sha256: computedSha, sizeBytes: resp.body.count)
    }

    private static func parseSHA256Hex(_ raw: String) -> String? {
        let normalized = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard normalized.utf8.count == 64,
              normalized.utf8.allSatisfy({ (0x30...0x39).contains($0) || (0x61...0x66).contains($0) })
        else { return nil }
        return normalized
    }

    private static func sanitizePackageFilename(_ raw: String?, orderId: String) -> String {
        let last = raw?.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? ""
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: ".-_"))
        var cleaned = String(last.unicodeScalars.filter { allowed.contains($0) }.prefix(88))
        while cleaned.hasPrefix(".") { cleaned.removeFirst() }
        if cleaned.isEmpty { cleaned = "techtree-order-\(orderId.prefix(8)).tar.gz" }
        if !cleaned.hasSuffix(".tar.gz") { cleaned += ".tar.gz" }
        return cleaned
    }

    private static func pathIsOccupied(_ url: URL) -> Bool {
        var st = stat()
        if lstat(url.path, &st) == 0 { return true }
        return errno != ENOENT
    }

    static func nonCollidingURL(in dir: URL, filename: String) -> URL {
        let first = dir.appendingPathComponent(filename)
        if !pathIsOccupied(first) { return first }
        let stem = filename.hasSuffix(".tar.gz") ? String(filename.dropLast(7)) : filename
        for idx in 2...999 {
            let next = dir.appendingPathComponent("\(stem)-\(idx).tar.gz")
            if !pathIsOccupied(next) { return next }
        }
        let suffix = UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(8).lowercased()
        return dir.appendingPathComponent("\(stem)-\(suffix).tar.gz")
    }

    private static func saveVerifiedPackageAtomically(data: Data, in dir: URL, filename: String) throws(RegentsAccountError) -> URL {
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        } catch {
            throw .storage("Could not prepare download folder: \(error.localizedDescription)")
        }

        var tmpURL: URL?
        var fd: Int32 = -1
        for _ in 0..<16 {
            let suffix = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
            let candidate = dir.appendingPathComponent(".\(filename).\(suffix).tmp")
            let opened = Darwin.open(candidate.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode_t(0o600))
            if opened >= 0 {
                tmpURL = candidate
                fd = opened
                break
            }
            if errno == EEXIST { continue }
            throw .storage("Could not create temporary package file: \(String(cString: strerror(errno)))")
        }
        guard let tempPath = tmpURL, fd >= 0 else {
            throw .storage("Could not allocate a unique temporary package file.")
        }

        var keepTemp = false
        defer { if !keepTemp { _ = Darwin.unlink(tempPath.path) } }

        _ = Darwin.fchmod(fd, mode_t(0o600))
        let writeErr: Int32? = data.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return nil }
            var offset = 0
            while offset < rawBuf.count {
                let written = Darwin.write(fd, base.advanced(by: offset), rawBuf.count - offset)
                if written < 0 {
                    if errno == EINTR { continue }
                    return errno
                }
                offset += written
            }
            return nil
        }
        let syncErr: Int32? = writeErr == nil && Darwin.fsync(fd) != 0 ? errno : nil
        let closeErr: Int32? = Darwin.close(fd) != 0 ? errno : nil
        if let err = writeErr ?? syncErr ?? closeErr {
            throw .storage("Could not write downloaded package: \(String(cString: strerror(err)))")
        }

        let stem = filename.hasSuffix(".tar.gz") ? String(filename.dropLast(7)) : filename
        var candidates: [URL] = [dir.appendingPathComponent(filename)]
        candidates.reserveCapacity(1015)
        for idx in 2...999 {
            candidates.append(dir.appendingPathComponent("\(stem)-\(idx).tar.gz"))
        }
        for _ in 0..<16 {
            let suffix = UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(8).lowercased()
            candidates.append(dir.appendingPathComponent("\(stem)-\(suffix).tar.gz"))
        }

        for candidate in candidates {
            if pathIsOccupied(candidate) { continue }
            if Darwin.link(tempPath.path, candidate.path) == 0 {
                return candidate
            }
            let linkErr = errno
            if linkErr == EEXIST { continue }
            if linkErr == ENOTSUP || linkErr == EOPNOTSUPP || linkErr == EXDEV || linkErr == ENOSYS {
                if pathIsOccupied(candidate) { continue }
                if Darwin.renamex_np(tempPath.path, candidate.path, UInt32(RENAME_EXCL)) == 0 {
                    keepTemp = true
                    return candidate
                }
                if errno == EEXIST { continue }
                throw .storage("Could not place downloaded package: \(String(cString: strerror(errno)))")
            }
            throw .storage("Could not save downloaded package: \(String(cString: strerror(linkErr)))")
        }
        throw .storage("Could not allocate a unique filename for downloaded Techtree package.")
    }
    @discardableResult
    public func disconnect(profile: SecurityProfile) async throws(RegentsAccountError) -> Bool {
        let previous = try? storage.load(); try storage.clear()
        guard profile.allowsCloudIntegrations, let previous else { return false }
        let endpoint = apiBase.appending(path: "api/v1/cloak/device-link/revoke")
        guard (try? Self.validateURL(endpoint, allowLoopbackHTTP: allowLoopbackHTTPForTests)) != nil else { return false }
        var req = URLRequest(url: endpoint); req.httpMethod = "POST"; req.setValue("Bearer \(previous.deviceSessionToken)", forHTTPHeaderField: "Authorization")
        return (try? await transport.send(req)).map { (200..<300).contains($0.statusCode) } ?? false
    }

    private func sendRequest(
        path: String,
        method: String,
        bearer: String? = nil,
        bodyData: Data? = nil,
        accept: String? = nil,
        maxResponseBytes: Int = NoRedirectRegentsTransport.defaultMaxResponseBytes
    ) async throws(RegentsAccountError) -> RegentsHTTPResponse {
        let endpoint = apiBase.appending(path: path); try Self.validateURL(endpoint, allowLoopbackHTTP: allowLoopbackHTTPForTests)
        var req = URLRequest(url: endpoint); req.httpMethod = method
        if let bearer { req.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization") }
        if let accept { req.setValue(accept, forHTTPHeaderField: "Accept") }
        if let bodyData { req.setValue("application/json", forHTTPHeaderField: "Content-Type"); req.httpBody = bodyData }
        let resp = try await transport.send(req, maxResponseBytes: maxResponseBytes)
        if (300..<400).contains(resp.statusCode) { throw .httpsRequired }
        return resp
    }

    private func encodeJSON<T: Encodable>(_ value: T, error message: String) throws(RegentsAccountError) -> Data { do { return try JSONEncoder().encode(value) } catch { throw .protocolError(message) } }
    private func decodeJSON<T: Decodable>(_ data: Data, error message: String) throws(RegentsAccountError) -> T { do { return try JSONDecoder().decode(T.self, from: data) } catch { throw .protocolError(message) } }
    private func normalizeAccount(_ raw: RegentsAccountSummary) -> RegentsAccountSummary {
        RegentsAccountSummary(privyUserId: raw.privyUserId, handle: raw.handle, displayName: raw.displayName, linkedWallets: raw.linkedWallets, linkedDevices: raw.linkedDevices)
    }
}
