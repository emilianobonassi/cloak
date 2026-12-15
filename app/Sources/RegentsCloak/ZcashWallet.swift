import CloakChat
import CloakControl
import CloakSupervisor
import Foundation
@MainActor @Observable
final class ZcashWallet {
    private static var _shared: ZcashWallet?
    static var ifInitialized: ZcashWallet? { _shared }
    static var shared: ZcashWallet {
        if let existing = _shared { return existing }
        let created = ZcashWallet()
        _shared = created
        return created
    }
    enum State: Equatable {
        case locked, offline, synchronizing(height: UInt64, tip: UInt64), ready, pendingIncoming, pendingOutgoing, migrationRequired(String), networkDisagreement(String), outcomeUnknown(txids: [String])
        var label: String {
            switch self {
            case .locked: "Locked"; case .offline: "Offline"
            case .synchronizing(let h, let t): t > 0 ? "Syncing \(h.formatted()) / \(t.formatted())" : "Synchronizing…"
            case .ready: "Ready"; case .pendingIncoming: "Pending incoming"; case .pendingOutgoing: "Pending outgoing"
            case .migrationRequired: "Migration required"; case .networkDisagreement: "Network disagreement"; case .outcomeUnknown: "Outcome unknown — reconcile"
            }
        }
    }
    private(set) var state: State = .locked; private(set) var hasWallet = false; private(set) var network: ZcashNetwork = .testnet
    private(set) var opened: ZcashWalletOpened? {
        didSet { clearReadings() }
    }
    private(set) var balances: ZcashBalances?
    private(set) var syncState: ZcashSyncState?
    // Keep the last displayable reading separate from the balance used by wallet actions.
    private(set) var displayedBalance: ZcashBalances?
    private(set) var balanceIsCurrent = false
    enum ReadStatus { case unavailable, lastKnown, current }
    private(set) var historyStatus: ReadStatus = .unavailable
    // A new display request can supersede another without replacing the open wallet.
    @ObservationIgnored private var readSession = UUID()
    @ObservationIgnored private var readingID = UUID()
    private(set) var isReading = false
    var showsWalletDetails: Bool { hasWallet && opened != nil && state != .locked }
    var readDisagreement: String? {
        if case .networkDisagreement(let detail) = state { return detail }
        if let detail = syncState?.networkDisagreement, !detail.isEmpty { return detail }
        return nil
    }
    private(set) var receiveAddress: ZcashReceiveAddress?; private(set) var history: [ZcashHistoryItem] = []; private(set) var pendingReview: ZcashPreparedPayment?; private(set) var pendingTxids: [String] = []
    private(set) var proving = false; private(set) var busy = false; private(set) var torBootstrapping = false; var lastError: String?; private(set) var lastBroadcastNotice: String?
    @ObservationIgnored private let vault = ZcashWalletVault(); @ObservationIgnored private let torLauncher = SingleFlightTorLauncher()
    @ObservationIgnored private var engine: ZcashWalletEngine?
    @ObservationIgnored private var sessionGen: UInt64 = 0; @ObservationIgnored private var routeEpoch = UUID().uuidString
    @ObservationIgnored private var reviewSessionGen: UInt64 = 0; @ObservationIgnored private var reviewRouteEpoch = ""
    @ObservationIgnored private var activeTask: Task<Void, Never>?; @ObservationIgnored private var activeTaskID: UUID?
    @ObservationIgnored private var activeSendCancel: (() -> Void)?
    @ObservationIgnored private var activeSendID: UUID?
    @ObservationIgnored private lazy var idleSleepMonitor = PrivateWalletIdleSleepMonitor { [weak self] _ in
        self?.lock()
    }
    private static let directOptInKey = "zcashWalletAllowDirectWithoutTor", customEndpointPrefix = "zcashWalletCustomEndpoint."
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @ObservationIgnored private var breakUITransportOverride: ShieldedWalletTransportDecision?; @ObservationIgnored private var breakUIEndpointOverride: ShieldedWalletEndpoint?; @ObservationIgnored private var breakUIHasHelperOverride: Bool?
    init(breakUIFixture: Bool) { _ = breakUIFixture }
    func applyBreakUIFixture(hasWallet: Bool, state: State, opened: ZcashWalletOpened?, balances: ZcashBalances?, syncState: ZcashSyncState?, receiveAddress: ZcashReceiveAddress?, history: [ZcashHistoryItem], pendingTxids: [String] = [], transport: ShieldedWalletTransportDecision = .torRequired, endpoint: ShieldedWalletEndpoint? = nil, torBootstrapping: Bool = false, proving: Bool = false, hasHelper: Bool = true, lastError: String? = nil, lastBroadcastNotice: String? = nil) {
        self.hasWallet = hasWallet; self.state = state; self.opened = opened; self.balances = balances; self.syncState = syncState; self.receiveAddress = receiveAddress; self.history = history; self.pendingTxids = pendingTxids
        displayedBalance = balances
        balanceIsCurrent = balances != nil
        historyStatus = opened == nil ? .unavailable : .current
        if readDisagreement != nil { markReadingsStale() }
        breakUITransportOverride = transport; breakUIEndpointOverride = endpoint; self.torBootstrapping = torBootstrapping; self.proving = proving; breakUIHasHelperOverride = hasHelper; self.lastError = lastError; self.lastBroadcastNotice = lastBroadcastNotice
    }
    #endif
    private init() { refreshLocalPresence() }
    static var currentTransportDecision: ShieldedWalletTransportDecision {
        if let existing = _shared { return existing.transportDecision }
        return ShieldedWalletTransportPolicy.decide(
            profile: AppSettings.standard.effectiveSecurityProfile,
            allowDirectWithoutTor: UserDefaults.standard.bool(forKey: directOptInKey)
        )
    }
    var securityProfile: SecurityProfile { AppSettings.standard.effectiveSecurityProfile }
    var isTorLocked: Bool { securityProfile == .anonCloud }
    var allowDirectWithoutTor: Bool {
        get { access(keyPath: \.allowDirectWithoutTor); return UserDefaults.standard.bool(forKey: Self.directOptInKey) }
        set { withMutation(keyPath: \.allowDirectWithoutTor) { UserDefaults.standard.set(newValue, forKey: Self.directOptInKey) }; invalidateRouteAndLock() }
    }
    var transportDecision: ShieldedWalletTransportDecision {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = breakUITransportOverride { return ov }
        #endif
        return ShieldedWalletTransportPolicy.decide(profile: securityProfile, allowDirectWithoutTor: allowDirectWithoutTor)
    }
    var online: Bool { transportDecision != .offline }
    var customEndpointText: String {
        get { access(keyPath: \.customEndpointText); return UserDefaults.standard.string(forKey: Self.customEndpointPrefix + network.rawValue) ?? "" }
        set { withMutation(keyPath: \.customEndpointText) { UserDefaults.standard.set(newValue.trimmingCharacters(in: .whitespacesAndNewlines), forKey: Self.customEndpointPrefix + network.rawValue) }; invalidateRouteAndLock() }
    }
    var activeEndpoint: ShieldedWalletEndpoint? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = breakUIEndpointOverride { return ov }
        #endif
        let c = customEndpointText.trimmingCharacters(in: .whitespacesAndNewlines); return c.isEmpty ? network.defaultEndpoint : Self.parseEndpoint(c)
    }
    static func parseEndpoint(_ raw: String) -> ShieldedWalletEndpoint? {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "https://", with: "").replacingOccurrences(of: "http://", with: "")
        guard let idx = s.lastIndex(of: ":") else { return nil }
        let host = String(s[..<idx]).lowercased()
        guard let port = UInt16(s[s.index(after: idx)...]), Self.isValidDomainHost(host), ShieldedWalletEndpoint.validatedTLSPort(port) else { return nil }
        return ShieldedWalletEndpoint(host: host, port: port)
    }
    static func isValidDomainHost(_ host: String) -> Bool {
        guard !host.isEmpty, host.count <= 253, host.contains("."), !host.hasPrefix("."), !host.hasSuffix("."),
              !host.contains(":"), !host.contains("/"), !host.contains(where: \.isWhitespace) else { return false }
        if host == "localhost" || host.hasSuffix(".localhost") || host.hasSuffix(".local") || host.hasSuffix(".internal") { return false }
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count >= 2 else { return false }
        let allNumeric = labels.allSatisfy { !$0.isEmpty && $0.utf8.allSatisfy((48...57).contains) }
        guard !allNumeric else { return false }
        return labels.allSatisfy { l in
            !l.isEmpty && l.count <= 63 && !l.hasPrefix("-") && !l.hasSuffix("-") && l.utf8.allSatisfy { (48...57).contains($0) || (97...122).contains($0) || $0 == 45 }
        }
    }
    var dataDirectory: URL { Places.support.appending(path: "Zcash Wallet/\(network.rawValue)") }
    var torDirectory: URL { Places.support.appending(path: "Zcash Wallet/tor") }
    var torPID: pid_t? { torLauncher.pid }
    func refreshLocalPresence() {
        hasWallet = (try? vault.exists(network: network)) ?? false
        if !hasWallet { state = .locked; opened = nil; balances = nil; history = []; receiveAddress = nil; pendingReview = nil } else if !online && engine == nil { state = .offline }
    }
    func securityProfileChanged() { invalidateRouteAndLock() }
    func stopForQuit() { lock(); stopTor() }
    private func invalidateRouteAndLock() { routeEpoch = UUID().uuidString; pendingReview = nil; lock(); if !online { state = .offline } }
    private func stopTor() { torLauncher.stop(); torBootstrapping = false }
    private func cancelActiveTasks() {
        activeTask?.cancel()
        activeTask = nil
        activeTaskID = nil
        activeSendCancel?()
        activeSendCancel = nil
        activeSendID = nil
    }
    private var idleState: State { !pendingTxids.isEmpty ? .outcomeUnknown(txids: pendingTxids) : (online ? .ready : .offline) }
    func lock() {
        sessionGen += 1
        idleSleepMonitor.cancelTimer()
        cancelActiveTasks()
        proving = false
        busy = false
        pendingReview = nil
        opened = nil
        receiveAddress = nil
        ShieldedWalletClipboard.shared.clearNowIfOwned()
        if let eng = engine {
            engine = nil
            Task { await eng.stop() }
        }
        stopTor()
        state = online ? .locked : .offline
    }
    func runtimePackTransport(allowTorAutoStart: Bool = true) async throws -> PackDownloadTransport {
        switch transportDecision {
        case .offline: return .offline
        case .directClearnetOptIn: return .direct
        case .torRequired:
            if let sock = Launch.supervisor.torSocket, !sock.isEmpty { return .torUnixSocket(path: sock) }
            guard allowTorAutoStart else {
                return .torRequiredUnavailable("Downloads over Tor so GitHub and your ISP don’t log Private Money opt-in.")
            }
            return .torUnixSocket(path: try await ensureTor(forPackDownload: true).socketPath)
        }
    }
    func stopTemporaryPackTorIfIdle() {
        guard engine == nil, !busy, !Launch.supervisor.runtimePacks.state(for: .zcash).isBusy else { return }
        stopTor()
    }
    func installRuntimePack() async { lastError = nil; busy = true; defer { busy = false }; do { try await Launch.supervisor.runtimePacks.ensureInstalled(.zcash, transport: try await runtimePackTransport()) } catch { lastError = error.localizedDescription } }
    var hasLocalHelperBinary: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = breakUIHasHelperOverride { return ov }
        #endif
        if Launch.supervisor.manifest.pack(.zcash) != nil, !Launch.supervisor.runtimePacks.state(for: .zcash).isReady { return false }
        return (try? resolvedHelperBinary()) != nil
    }
    func clearBroadcastNotice() { lastBroadcastNotice = nil }
    func generateFreshReceiveAddress() async {
        guard let eng = engine else { return }; idleSleepMonitor.touchActivity(); lastError = nil
        let session = readSession
        do {
            let addr = try await eng.newReceiveAddress()
            if session == readSession, addr.shieldedOnly { receiveAddress = addr }
        } catch {
            if session == readSession { lastError = error.localizedDescription }
        }
    }
    private func resolvedHelperBinary() throws -> (url: URL, sha256: String) {
        if let pin = Launch.supervisor.manifest.pin(for: .zcashWallet) { let url = Launch.layout.url(pin); if FileManager.default.isReadableFile(atPath: url.path) { return (url, pin.sha256) } }
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        let env = ProcessInfo.processInfo.environment
        if let raw = env["CLOAK_ZCASH_WALLET_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
            let url = URL(filePath: raw); guard FileManager.default.isReadableFile(atPath: url.path) else { throw ZcashWalletError.packNotInstalled }
            let pin = env["CLOAK_ZCASH_WALLET_SHA256"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            guard !pin.isEmpty else { throw ZcashWalletError.pinVerificationFailed("CLOAK_ZCASH_WALLET_SHA256 is required with CLOAK_ZCASH_WALLET_BIN") }
            return (url, pin)
        }
        #endif
        throw ZcashWalletError.packNotInstalled
    }
    private func ensureTor(forPackDownload: Bool = false) async throws -> ShieldedWalletTor {
        guard transportDecision == .torRequired else { throw ZcashWalletError.offline }
        let startGen = sessionGen
        return try await torLauncher.ensureRunning(
            dataDirectory: torDirectory,
            onStart: { torBootstrapping = true },
            stillValid: { transportDecision == .torRequired && sessionGen == startGen && (!forPackDownload || busy || engine != nil || Launch.supervisor.runtimePacks.state(for: .zcash).isBusy) },
            onConnected: { torBootstrapping = false },
            onError: { _ in torBootstrapping = false })
    }
    private func startEngine(online onlineSession: Bool) async throws -> ZcashWalletEngine {
        if let existing = engine, await existing.isRunning { return existing }
        guard let ep = activeEndpoint else { throw ZcashWalletError.invalidEndpoint }
        let (binURL, sha256) = try resolvedHelperBinary(); try Places.makeOwnerOnly(dataDirectory)
        let startGen = sessionGen
        let tunnel: ShieldedWalletTunnel?
        if onlineSession {
            switch transportDecision {
            case .offline: throw ZcashWalletError.offline
            case .directClearnetOptIn: tunnel = try await ShieldedWalletTunnel.start(allowingEndpoints: [ep], transport: .directClearnet)
            case .torRequired: tunnel = try await ShieldedWalletTunnel.start(allowingEndpoints: [ep], transport: .tor(socketPath: try await ensureTor().socketPath))
            }
        } else { tunnel = nil }
        guard sessionGen == startGen, !Task.isCancelled else { tunnel?.stop(); throw CancellationError() }
        do {
            let transport = try SandboxedZcashTransport(binaryURL: binURL, expectedSHA256: sha256, tunnel: tunnel, dataDirectory: dataDirectory); sessionGen += 1
            let eng = ZcashWalletEngine(transport: transport, network: network, sessionGeneration: sessionGen) { await MainActor.run { if Launch.supervisor.loadedLocalModel != nil { Launch.supervisor.unloadLocalModels() } } }
            clearReadings()
            engine = eng; return eng
        } catch { tunnel?.stop(); throw error }
    }
    private func authenticateOwner(reason: String) async throws {
        do { try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true) }
        catch .cancelled { throw ZcashWalletError.authenticationCancelled }
    }
    func generateNewSeedForBackup() async throws -> ZcashCreatedWallet {
        if network == .mainnet && !ZcashNetwork.isMainnetEnabled { throw ZcashWalletError.mainnetDisabled }
        guard hasLocalHelperBinary else { throw ZcashWalletError.packNotInstalled }
        let (binURL, sha256) = try resolvedHelperBinary(), scratch = FileManager.default.temporaryDirectory.appending(path: "cloak-zcash-preview-\(UUID().uuidString)")
        try Places.makeOwnerOnly(scratch); defer { try? FileManager.default.removeItem(at: scratch) }
        let previewEngine = ZcashWalletEngine(transport: try SandboxedZcashTransport(binaryURL: binURL, expectedSHA256: sha256, tunnel: nil, dataDirectory: scratch), network: network, sessionGeneration: 0)
        var tmp = [UInt8](repeating: 0, count: 32); guard SecRandomCopyBytes(kSecRandomDefault, 32, &tmp) == errSecSuccess else { await previewEngine.stop(); throw ZcashWalletError.keychain }
        let hexKey = tmp.cloakHexString; Places.zeroize(&tmp)
        do { let created = try await previewEngine.createWallet(dbKeyHex: hexKey, endpoint: nil); await previewEngine.stop(); return created } catch { await previewEngine.stop(); throw error }
    }
    func saveVerifiedNewWallet(mnemonic24: String, birthdayHeight: UInt64, useQsk: Bool = true) async throws {
        try await persistAndOpenNewWallet(
            record: try ZcashSeedRecord.normalized(phrase: mnemonic24, metadata: ZcashRecoveryMetadata(network: network, useQsk: useQsk, birthdayHeight: birthdayHeight)),
            birthdayHeight: birthdayHeight, useQsk: useQsk, clearClipboard: true)
    }
    func restoreWallet(mnemonic24: String, birthdayHeight: UInt64?, passphrase: String? = nil) async throws {
        try await persistAndOpenNewWallet(
            record: try ZcashSeedRecord.normalized(phrase: mnemonic24, metadata: ZcashRecoveryMetadata(network: network, useQsk: true, birthdayHeight: birthdayHeight ?? 0), passphrase: passphrase),
            birthdayHeight: birthdayHeight, useQsk: nil, clearClipboard: false)
    }
    private func persistAndOpenNewWallet(record: ZcashSeedRecord, birthdayHeight: UInt64?, useQsk: Bool?, clearClipboard: Bool) async throws {
        if network == .mainnet && !ZcashNetwork.isMainnetEnabled { throw ZcashWalletError.mainnetDisabled }
        guard hasLocalHelperBinary else { throw ZcashWalletError.packNotInstalled }
        try vault.saveNewWallet(record: record, network: network); hasWallet = true
        if clearClipboard { ShieldedWalletClipboard.shared.clearNowIfOwned() }
        do {
            guard let dbKey = try vault.readDBKeyHex(network: network) else { throw ZcashWalletError.keychain }
            let eng = try await startEngine(online: online)
            let res = try await eng.restoreWallet(mnemonic24: record.mnemonic24, dbKeyHex: dbKey, birthdayHeight: birthdayHeight, useQsk: useQsk, endpoint: online ? activeEndpoint.map { "https://\($0.host):\($0.port)" } : nil)
            await eng.setWalletId(res.walletId); opened = res; applyPostOpenState(res); await refreshBalancesAndHistory()
        } catch {
            try? vault.delete(network: network)
            try? FileManager.default.removeItem(at: dataDirectory)
            hasWallet = false; lock(); throw error
        }
    }
    func unlock() async throws {
        lastError = nil; busy = true; defer { busy = false }
        guard try vault.exists(network: network) else { throw ZcashWalletError.noWallet }
        try await authenticateOwner(reason: "unlock your Cloak Zcash wallet")
        guard let dbKey = try vault.readDBKeyHex(network: network) else { throw ZcashWalletError.noWallet }
        let eng = try await startEngine(online: online), res = try await eng.openWallet(dbKeyHex: dbKey, endpoint: online ? activeEndpoint.map { "https://\($0.host):\($0.port)" } : nil)
        await eng.setWalletId(res.walletId)
        opened = res
        applyPostOpenState(res)
        idleSleepMonitor.touchActivity()
        await refreshBalancesAndHistory()
    }
    private func applyPostOpenState(_ res: ZcashWalletOpened) { pendingTxids = res.pendingTxids ?? []; state = idleState }
    func startSync() async {
        guard online else { lastError = ZcashWalletError.offline.localizedDescription; state = .offline; return }
        guard state != .locked else { return }
        idleSleepMonitor.touchActivity()
        activeTask?.cancel()
        let taskID = UUID()
        markReadingsStale()
        let displayID = readingID
        let task = Task { [weak self] in
            guard let self else { return }
            defer { if self.activeTaskID == taskID { self.activeTask = nil; self.activeTaskID = nil } }
            self.lastError = nil
            self.state = .synchronizing(height: self.syncState?.syncedHeight ?? 0, tip: self.syncState?.chainTipHeight ?? 0)
            var session = self.readSession
            do {
                let eng = try await self.startEngine(online: true)
                let gen = self.sessionGen
                session = self.readSession
                try Task.checkCancellation()
                let st = try await eng.startSync()
                guard session == self.readSession,
                      ZcashSessionStateReducer.shouldApplySyncResult(startedGen: gen, currentGen: self.sessionGen, isLocked: self.state == .locked) else { return }
                if self.readingID == displayID, !Task.isCancelled { self.syncState = st }
                if let diag = st.networkDisagreement, !diag.isEmpty {
                    self.markReadingsStale()
                    self.state = .networkDisagreement(diag)
                    return
                }
                await self.refreshBalancesAndHistory(syncID: displayID)
                guard session == self.readSession,
                      ZcashSessionStateReducer.shouldApplySyncResult(startedGen: gen, currentGen: self.sessionGen, isLocked: self.state == .locked) else { return }
                self.state = !self.pendingTxids.isEmpty ? .outcomeUnknown(txids: self.pendingTxids) : ((self.balances?.pendingZatoshis ?? 0) > 0 ? .pendingIncoming : .ready)
            } catch is CancellationError {
                guard session == self.readSession, self.state != .locked else { return }
                self.state = self.idleState
            } catch {
                guard session == self.readSession, self.state != .locked else { return }
                self.lastError = error.localizedDescription
                self.state = self.idleState
            }
        }
        activeTaskID = taskID
        activeTask = task
        await task.value
    }
    func pauseSync() async {
        guard let eng = engine, state != .locked else { return }
        idleSleepMonitor.touchActivity()
        let gen = sessionGen
        let session = readSession
        markReadingsStale()
        let displayID = readingID
        do {
            let st = try await eng.pauseSync()
            guard session == readSession,
                  ZcashSessionStateReducer.shouldApplySyncResult(startedGen: gen, currentGen: sessionGen, isLocked: state == .locked) else { return }
            if readingID == displayID, !Task.isCancelled { syncState = st }
            state = idleState
        } catch {
            if session == readSession, sessionGen == gen, state != .locked { lastError = error.localizedDescription }
        }
    }
    private func clearReadings() {
        readSession = UUID()
        isReading = false
        displayedBalance = nil
        history = []
        syncState = nil
        balanceIsCurrent = false
        historyStatus = .unavailable
    }

    private func markReadingsStale(_ id: UUID = UUID()) {
        readingID = id
        isReading = false
        balanceIsCurrent = false
        if historyStatus == .current { historyStatus = .lastKnown }
    }

    func refreshBalancesAndHistory(syncID: UUID? = nil) async {
        guard let eng = engine else { return }
        let session = readSession
        let id = syncID ?? UUID()
        if syncID == nil, !Task.isCancelled { markReadingsStale(id) }
        if readingID == id, !Task.isCancelled { isReading = true }
        defer { if session == readSession, readingID == id { isReading = false } }

        // Preserve completion order for action inputs, even across Sync and Pause.
        let nextBalance = try? await eng.getBalances()
        if session != readSession { return }
        if let nextBalance { balances = nextBalance }
        if receiveAddress == nil {
            let address = try? await eng.newReceiveAddress()
            if session != readSession { return }
            if let address, address.shieldedOnly { receiveAddress = address }
        }
        let nextHistory = try? await eng.getHistory(limit: 50)
        if session != readSession { return }
        let nextSync = try? await eng.getSyncState()

        // Only this presentation decision depends on the newest request.
        if session != readSession || readingID != id || Task.isCancelled { return }
        if let nextSync { syncState = nextSync }
        if readDisagreement != nil { return }
        if let nextBalance {
            displayedBalance = nextBalance
            balanceIsCurrent = true
        }
        if let nextHistory {
            history = nextHistory.items
            historyStatus = .current
        }
    }
    func prepareSend(recipient: String, amountText: String, memo: String?) async throws -> ZcashPreparedPayment {
        guard online else { throw ZcashWalletError.offline }
        let validatedRecipient = try ZcashPaymentInputValidator.validateRecipient(recipient, network: network)
        guard let zats = ZcashZatoshis.parse(amountText), zats > 0 else { throw ZcashWalletError.invalidAmount }
        let validatedMemo = try ZcashPaymentInputValidator.validateMemo(memo)
        idleSleepMonitor.touchActivity()
        let p = try await startEngine(online: true).preparePayment(recipient: validatedRecipient, amountZatoshis: zats, memo: validatedMemo, routeEpoch: routeEpoch)
        guard ZcashZatoshis.exactTotal(amount: p.amountZatoshis, fee: p.feeZatoshis) == p.totalZatoshis else { throw ZcashWalletError.unreadable }
        pendingReview = p; reviewSessionGen = sessionGen; reviewRouteEpoch = routeEpoch; return p
    }
    func authorizeAndSend(reviewId: String) async throws -> ZcashBroadcastResult {
        guard Places.isWalletPreview || AppSettings.standard.anonFundsTermsAccepted else { pendingReview = nil; throw ZcashWalletError.staleReview }
        guard online else { throw ZcashWalletError.offline }
        guard let r = pendingReview, r.reviewId == reviewId, reviewSessionGen == sessionGen, reviewRouteEpoch == routeEpoch else { pendingReview = nil; throw ZcashWalletError.staleReview }
        try await authenticateOwner(reason: "authorize Zcash shielded send of \(ZcashZatoshis.format(r.amountZatoshis)) (fee \(ZcashZatoshis.format(r.feeZatoshis)))")
        idleSleepMonitor.touchActivity()
        guard Places.isWalletPreview || AppSettings.standard.anonFundsTermsAccepted else { pendingReview = nil; throw ZcashWalletError.staleReview }
        guard online else { pendingReview = nil; throw ZcashWalletError.offline }
        guard pendingReview?.reviewId == reviewId, reviewSessionGen == sessionGen, reviewRouteEpoch == routeEpoch else { throw ZcashWalletError.staleReview }
        let eng = try await startEngine(online: true)
        let gen = sessionGen
        pendingReview = nil; proving = true; state = .pendingOutgoing; lastError = nil
        let sendTask = Task<ZcashBroadcastResult, any Error> {
            var persistedTxids: [String] = []
            do {
                guard try await eng.authorizePayment(reviewId: reviewId, approvalToken: "macos-lacontext-\(reviewId)").authorized else { throw ZcashWalletError.authenticationCancelled }
                try Task.checkCancellation()
                let signed = try await eng.signAndPersist(reviewId: reviewId)
                guard signed.durablyPersisted, !signed.transactionIds.isEmpty else {
                    throw ZcashWalletError.worker(code: "persist-failed", message: "Pre-broadcast durable journal commit failed; broadcast aborted (0 bytes sent).")
                }
                persistedTxids = signed.transactionIds
                try Task.checkCancellation()
                let res = try await eng.broadcast(transactionIds: signed.transactionIds)
                await MainActor.run {
                    self.pendingTxids = ZcashSessionStateReducer.mergePendingTxids(existing: self.pendingTxids, adding: res.outcomeUnknown)
                    if self.sessionGen == gen, self.state != .locked {
                        self.state = self.pendingTxids.isEmpty ? .pendingOutgoing : .outcomeUnknown(txids: self.pendingTxids)
                    }
                    self.lastBroadcastNotice = res.outcomeUnknown.isEmpty ? "Broadcast submitted (\(res.submitted.count) tx). Awaiting shielded confirmations." : "Transaction persisted locally, but broadcast confirmation is unknown. Reconcile before retrying."
                }
                await self.refreshBalancesAndHistory()
                return res
            } catch {
                await MainActor.run {
                    let outcome = ZcashSessionStateReducer.outcomeAfterSendError(existingPending: self.pendingTxids, newlyPersisted: persistedTxids, online: self.online)
                    switch outcome {
                    case .outcomeUnknown(let txids):
                        self.pendingTxids = txids
                        if !persistedTxids.isEmpty {
                            self.lastBroadcastNotice = "Transaction persisted locally, but broadcast confirmation is unknown. Reconcile before retrying."
                        }
                        if self.state != .locked { self.state = .outcomeUnknown(txids: txids) }
                    case .ready, .offline:
                        if self.sessionGen == gen, self.state != .locked { self.state = outcome == .ready ? .ready : .offline }
                    }
                }
                throw error
            }
        }
        let sendID = UUID()
        activeSendID = sendID
        activeSendCancel = { sendTask.cancel() }
        defer {
            if activeSendID == sendID {
                proving = false
                activeSendCancel = nil
                activeSendID = nil
            }
        }
        return try await sendTask.value
    }
    func cancelPreparedOrProving() {
        pendingReview = nil
        cancelActiveTasks()
        if proving {
            proving = false
            lock()
        }
    }
    func reconcilePending() async {
        guard online, state != .locked, !pendingTxids.isEmpty else { return }
        let gen = sessionGen
        lastError = nil
        busy = true
        idleSleepMonitor.touchActivity()
        defer {
            if sessionGen == gen {
                busy = false
            }
        }
        do {
            let res = try await startEngine(online: true).reconcile(transactionIds: pendingTxids)
            guard ZcashSessionStateReducer.shouldApplySyncResult(startedGen: gen, currentGen: sessionGen, isLocked: state == .locked) else { return }
            pendingTxids = res.outcomeUnknown
            state = !res.outcomeUnknown.isEmpty ? .outcomeUnknown(txids: res.outcomeUnknown) : (!res.pending.isEmpty ? .pendingOutgoing : .ready)
            if res.outcomeUnknown.isEmpty && res.pending.isEmpty { lastBroadcastNotice = "Reconciliation complete (\(res.confirmed.count) confirmed, \(res.expired.count) expired)." }
            await refreshBalancesAndHistory()
        } catch {
            if sessionGen == gen, state != .locked { lastError = error.localizedDescription }
        }
    }
    func revealRecoveryPhrase() async throws -> ZcashSeedRecord {
        try await authenticateOwner(reason: "reveal your isolated 24-word Zcash recovery phrase")
        guard let record = try vault.readSeed(network: network) else { throw ZcashWalletError.noWallet }; return record
    }
    func exportRecovery(passphrase: String) async throws -> ZcashRecoveryExport {
        guard passphrase.trimmingCharacters(in: .whitespacesAndNewlines).count >= 12 else { throw ZcashWalletError.worker(code: "weak-passphrase", message: "Use a recovery passphrase of at least 12 non-whitespace characters.") }
        try await authenticateOwner(reason: "export an encrypted Zcash recovery backup")
        idleSleepMonitor.touchActivity()
        return try await startEngine(online: false).exportRecovery(passphrase: passphrase)
    }
    func forgetWallet() {
        lock(); lastError = nil
        do { try vault.delete(network: network); try? FileManager.default.removeItem(at: dataDirectory); hasWallet = false; balances = nil; history = []; pendingTxids = []; lastBroadcastNotice = nil }
        catch { lastError = error.localizedDescription }
    }
}
