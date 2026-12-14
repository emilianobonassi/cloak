#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import CloakChat
import CloakControl
import CloakSupervisor
import Foundation

extension AztecNetwork {
    var title: String { self == .sandbox ? "Local Sandbox" : (self == .testnet ? "Testnet Alpha" : "Mainnet") }
    var defaultNodeURL: String { self == .sandbox ? "http://127.0.0.1:8080" : "https://testnet-node.aztec.network" }
    var defaultL1RpcURL: String { self == .sandbox ? "http://127.0.0.1:8545" : "https://ethereum-sepolia-rpc.publicnode.com" }
}

struct AztecBalancesSnapshot: Codable, Equatable, Sendable {
    struct FeeCredit: Codable, Equatable, Sendable {
        let asset, amountAtomic: String
        let isPublicL2Balance: Bool
    }
    struct TxItem: Codable, Equatable, Identifiable, Sendable {
        let txHash, actionKind, status: String
        var id: String { txHash }
    }
    let accountAddress, status: String
    let syncedBlock: UInt64
    let feeCredit: FeeCredit
    let recentTransactions: [TxItem]
}

struct AztecPaymentRequestResult: Codable, Equatable, Sendable {
    let requestId, paymentRequestUri: String
}

struct AztecPreparedAction: Codable, Equatable, Sendable {
    struct WhoCanSeeThis: Codable, Equatable, Sendable {
        let recipient, publicNetwork, outsideServices: String
    }
    let reviewId, proposalDigest, feeRail: String
    let whoCanSeeThis: WhoCanSeeThis
}

/// Dev-gated `@MainActor` coordinator for sandboxed Aztec Private Alpha (non-eager `ifInitialized`).
@MainActor @Observable
final class AztecWallet {
    private nonisolated static let blockedRequestHeaders: Set<String> = ["host", "cookie", "proxy-authorization", "proxy-connection"]
    private nonisolated static let maxBrokerResponseBytes = 12 << 20
    private static var _shared: AztecWallet?
    static var ifInitialized: AztecWallet? { _shared }
    static var shared: AztecWallet {
        if let existing = _shared { return existing }
        let created = AztecWallet()
        _shared = created
        return created
    }
    private(set) var network: AztecNetwork = .testnet
    private(set) var hasWallet = false
    private(set) var account: AztecAccountSummary?
    private(set) var balances: AztecBalancesSnapshot?
    private(set) var paymentRequest: AztecPaymentRequestResult?
    private(set) var pendingReview: AztecPreparedAction?
    private(set) var busy = false
    private(set) var proving = false
    private(set) var torBootstrapping = false
    private(set) var cachedDebugHelperReady = false
    var lastError: String?
    @ObservationIgnored private let vault = AztecWalletVault()
    @ObservationIgnored private let torLauncher = SingleFlightTorLauncher()
    @ObservationIgnored private var engine: AztecWalletEngine?
    @ObservationIgnored private var sessionGen: UInt64 = 0
    @ObservationIgnored private var routeEpoch = UUID().uuidString
    @ObservationIgnored private var activeOpID: UUID?
    @ObservationIgnored private lazy var idleMonitor = PrivateWalletIdleSleepMonitor { [weak self] _ in self?.lock() }
    private init() { refreshLocalPresence() }
    var securityProfile: SecurityProfile { AppSettings.standard.effectiveSecurityProfile }
    var offlineSessionEnforced: Bool { AppSettings.standard.offlineSessionEnforced }
    var transportDecision: ShieldedWalletTransportDecision {
        AztecBrokerPolicy.decide(profile: securityProfile, offlineSessionEnforced: offlineSessionEnforced)
    }
    var online: Bool { transportDecision != .offline }
    var torPID: pid_t? { torLauncher.pid }
    var dataDirectory: URL { Places.support.appending(path: "Aztec Wallet/\(network.rawValue)") }
    var hasLocalHelperBinary: Bool {
        if Launch.supervisor.manifest.pack(.aztec) != nil {
            return Launch.supervisor.runtimePacks.state(for: .aztec).isReady
        }
        return cachedDebugHelperReady
    }
    func refreshLocalPresence() {
        hasWallet = (try? vault.exists(network: network)) ?? false
        cachedDebugHelperReady = (try? resolvedHelperBinary()) != nil
    }
    func selectNetwork(_ next: AztecNetwork) {
        guard next != network else { return }
        if next == .mainnet && !AztecNetwork.isMainnetEnabled {
            lastError = AztecWalletError.mainnetDisabled.localizedDescription
            return
        }
        network = next
        lock()
        balances = nil
        lastError = nil
        refreshLocalPresence()
    }
    func clearPendingReview() {
        guard !proving else { return }
        pendingReview = nil
    }
    func securityProfileChanged() {
        routeEpoch = UUID().uuidString
        lock()
    }
    func stopForQuit() { lock() }
    func lock() {
        sessionGen += 1
        activeOpID = nil
        idleMonitor.cancelTimer()
        torBootstrapping = false
        proving = false
        busy = false
        pendingReview = nil
        account = nil
        paymentRequest = nil
        ShieldedWalletClipboard.shared.clearNowIfOwned()
        if let eng = engine {
            engine = nil
            Task { await eng.stop() }
        }
        torLauncher.stop()
    }
    func runtimePackTransport() async throws -> PackDownloadTransport {
        guard transportDecision == .torRequired else { return .offline }
        let gen = sessionGen
        let tor = try await torLauncher.ensureRunning(
            dataDirectory: Places.support.appending(path: "Aztec Wallet/tor"),
            onStart: { [weak self] in self?.torBootstrapping = true },
            stillValid: { [weak self] in
                guard let self else { return false }
                return self.transportDecision == .torRequired && self.sessionGen == gen
            },
            onConnected: { [weak self] in self?.torBootstrapping = false },
            onError: { [weak self] _ in self?.torBootstrapping = false }
        )
        return .torUnixSocket(path: tor.socketPath)
    }
    func installRuntimePack() async {
        await runBusy { _ in
            try await Launch.supervisor.runtimePacks.ensureInstalled(.aztec, transport: try await runtimePackTransport())
            refreshLocalPresence()
        }
    }
    func openOrCreateAccount(create: Bool) async {
        await runBusy { opID in
            try await OwnerAuth.authenticateForSigning(reason: create ? "create Aztec Private account" : "unlock Aztec Private account", bypassGrace: true)
            guard activeOpID == opID else { return }
            let dbKey = try vault.ensureDBKeyHex(network: network)
            let eng = try await startEngine()
            do {
                let opened = try await eng.openOrCreate(create: create, dbPath: dataDirectory.appending(path: "custody.sqlite").path, dbKeyHex: dbKey)
                guard activeOpID == opID else { return }
                account = opened
                hasWallet = true
                let snap: AztecBalancesSnapshot = try await eng.call(.Balances, params: AztecWalletEngine.EmptyParams())
                guard activeOpID == opID else { return }
                balances = snap
                idleMonitor.touchActivity()
            } catch {
                if engine === eng { engine = nil }
                await eng.stop()
                throw error
            }
        }
    }
    func syncAndReconcile() async {
        struct SyncP: Encodable { let nodeRpcUrl: String }
        struct RecP: Encodable { let l1RpcUrl, nodeRpcUrl: String? }
        await runBusy { opID in
            guard online else { throw AztecWalletError.offline }
            guard let eng = engine else { return }
            idleMonitor.touchActivity()
            let currentStatus = balances?.status ?? account?.status
            let needRec = currentStatus == "reconciling" || currentStatus == "outcome_unknown" || !(account?.pendingTxHashes ?? []).isEmpty
            if needRec {
                let _: AztecAck = try await eng.call(.Reconcile, params: RecP(l1RpcUrl: network.defaultL1RpcURL, nodeRpcUrl: network.defaultNodeURL))
            } else {
                let _: AztecAck = try await eng.call(.SyncState, params: SyncP(nodeRpcUrl: network.defaultNodeURL))
            }
            let snap: AztecBalancesSnapshot = try await eng.call(.Balances, params: AztecWalletEngine.EmptyParams())
            guard activeOpID == opID else { return }
            balances = snap
        }
    }
    func generatePaymentRequest(tokenAddress: String, amountAtomic: String) async {
        struct ReqP: Encodable { let tokenAddress, amountAtomic: String }
        await runBusy { opID in
            guard let eng = engine else { return }
            idleMonitor.touchActivity()
            let req: AztecPaymentRequestResult = try await eng.call(.CreatePaymentRequest, params: ReqP(tokenAddress: tokenAddress, amountAtomic: amountAtomic))
            guard activeOpID == opID else { return }
            paymentRequest = req
        }
    }
    func approveAndSendPending() async {
        struct SubP: Encodable { let txHash, nodeRpcUrl: String }
        guard online, !busy, !proving, let eng = engine, let prepared = pendingReview else { return }
        let gen = sessionGen
        let epoch = routeEpoch
        let opID = UUID()
        activeOpID = opID
        lastError = nil
        proving = true
        defer {
            if activeOpID == opID {
                activeOpID = nil
                proving = false
            }
        }
        do {
            idleMonitor.touchActivity()
            try await OwnerAuth.authenticateForSigning(reason: "authorize Aztec shielded transfer", bypassGrace: true)
            guard sessionGen == gen, routeEpoch == epoch, online else { throw AztecWalletError.stopped }
            let signed = try await eng.authorizeAndSign(reviewId: prepared.reviewId, proposalDigest: prepared.proposalDigest)
            guard sessionGen == gen else { return }
            pendingReview = nil
            let submitted: AztecSubmitResult = try await eng.call(.Submit, params: SubP(txHash: signed.txHash, nodeRpcUrl: network.defaultNodeURL))
            let snap: AztecBalancesSnapshot = try await eng.call(.Balances, params: AztecWalletEngine.EmptyParams())
            guard sessionGen == gen else { return }
            balances = snap
            if !submitted.outcomeUnknown.isEmpty {
                lastError = "Transaction broadcast outcome unknown; reconcile before sending again."
            }
        } catch {
            if sessionGen == gen { lastError = error.localizedDescription }
        }
    }
    private func runBusy(_ work: (UUID) async throws -> Void) async {
        guard !busy, !proving else { return }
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
    private func resolvedHelperBinary() throws -> (url: URL, sha256: String) {
        if let pin = Launch.supervisor.manifest.pin(for: .aztecHelper) {
            let url = Launch.layout.url(pin)
            if FileManager.default.isReadableFile(atPath: url.path) { return (url, pin.sha256) }
        }
        #if DEBUG
        let env = ProcessInfo.processInfo.environment
        if let raw = env["CLOAK_AZTEC_HELPER_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
            let url = URL(filePath: raw)
            let pin = env["CLOAK_AZTEC_HELPER_SHA256"]?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
            guard FileManager.default.isReadableFile(atPath: url.path) else { throw AztecWalletError.packNotInstalled }
            guard pin.count == 64, pin.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else {
                throw AztecWalletError.pinVerificationFailed("64-char hex CLOAK_AZTEC_HELPER_SHA256 required")
            }
            return (url, pin)
        }
        #endif
        throw AztecWalletError.packNotInstalled
    }
    private func startEngine() async throws -> AztecWalletEngine {
        if let existing = engine, await existing.isRunning { return existing }
        let (binURL, sha256) = try resolvedHelperBinary()
        let transport = try AztecTransport.sandboxed(binaryURL: binURL, expectedSHA256: sha256, dataDirectory: dataDirectory)
        sessionGen += 1
        let expectedGen = sessionGen
        let activeNet = network
        let eng = try AztecWalletEngine(
            transport: transport,
            network: activeNet,
            sessionGeneration: expectedGen,
            routeEpoch: routeEpoch,
            broker: { [weak self] req in
                await Self.executeBrokerRequest(req, wallet: self, network: activeNet, expectedGen: expectedGen)
            },
            beforeProving: {
                await MainActor.run {
                    if Launch.supervisor.loadedLocalModel != nil { Launch.supervisor.unloadLocalModels() }
                }
            }
        )
        engine = eng
        return eng
    }
    private func brokerDecision(expectedGen: UInt64) -> ShieldedWalletTransportDecision? {
        guard sessionGen == expectedGen else { return nil }
        return transportDecision
    }
    private func brokerTorTransport(expectedGen: UInt64) async throws -> PackDownloadTransport? {
        guard sessionGen == expectedGen else { return nil }
        return try await runtimePackTransport()
    }
    private nonisolated static func executeBrokerRequest(
        _ req: AztecBrokerRequest,
        wallet: AztecWallet?,
        network: AztecNetwork,
        expectedGen: UInt64
    ) async -> AztecBrokerReply {
        let method = req.method.uppercased()
        guard AztecBrokerRequest.allowedMethods.contains(method) else {
            return .failure(id: req.id, code: "disallowed_method", message: "Disallowed broker HTTP method.")
        }
        do {
            guard let decision = await wallet?.brokerDecision(expectedGen: expectedGen) else {
                return .failure(id: req.id, code: "stopped", message: "Aztec wallet locked.")
            }
            guard decision != .offline else {
                return .failure(id: req.id, code: "offline", message: AztecWalletError.offline.localizedDescription)
            }
            guard let url = AztecBrokerPolicy.allowsBrokerURL(req.url, network: network, decision: decision) else {
                return .failure(id: req.id, code: "invalid_url", message: "Blocked disallowed Aztec broker URL.")
            }
            let session: URLSession
            let cleanup: @Sendable () -> Void
            if network == .sandbox && url.scheme?.lowercased() == "http" && url.host?.lowercased() == "127.0.0.1" {
                let cfg = URLSessionConfiguration.ephemeral
                cfg.httpShouldSetCookies = false
                cfg.urlCache = nil
                cfg.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
                let localSession = URLSession(configuration: cfg)
                session = localSession
                cleanup = { localSession.invalidateAndCancel() }
            } else {
                guard let torRoute = try await wallet?.brokerTorTransport(expectedGen: expectedGen) else {
                    return .failure(id: req.id, code: "stopped", message: "Aztec wallet locked.")
                }
                guard case .torUnixSocket = torRoute else {
                    return .failure(id: req.id, code: "offline", message: AztecWalletError.offline.localizedDescription)
                }
                let built = try await RuntimePackManager.makeSessionAsync(for: torRoute)
                session = built.session
                cleanup = built.cleanup
            }
            defer { cleanup() }
            var urlReq = URLRequest(url: url)
            urlReq.httpMethod = method
            urlReq.timeoutInterval = 30
            urlReq.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
            urlReq.httpShouldHandleCookies = false
            for (k, v) in req.resolvedHeaders where !blockedRequestHeaders.contains(k.lowercased()) {
                urlReq.setValue(v, forHTTPHeaderField: k)
            }
            if let b64 = req.bodyBase64 {
                guard let body = Data(base64Encoded: b64) else {
                    return .failure(id: req.id, code: "invalid_body", message: "Broker request bodyBase64 was invalid.")
                }
                urlReq.httpBody = body
            }
            let (data, http) = try await session.cloakBoundedData(for: urlReq, maxBytes: maxBrokerResponseBytes)
            let code = UInt16(clamping: max(0, http.statusCode))
            return .success(id: req.id, status: code, body: data)
        } catch let urlErr as URLError where urlErr.code == .dataLengthExceedsMaximum {
            return .failure(id: req.id, code: "response_too_large", message: "Broker response exceeded 12 MiB cap.")
        } catch {
            return .failure(id: req.id, code: "broker_http_error", message: error.localizedDescription)
        }
    }
}
#endif
