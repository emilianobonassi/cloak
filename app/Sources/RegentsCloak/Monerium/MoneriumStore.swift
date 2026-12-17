import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation

enum MoneriumWorkspaceTab: String, CaseIterable, Identifiable, Sendable {
    case overview = "Overview & IBAN"
    case send = "Send SEPA"
    case activity = "Activity"
    var id: Self { self }
}

/// `@MainActor` coordinator for `Private -> Monerium`.
///
/// Enforces:
/// - Explicit `isVisible` lifecycle (pauses background polling when hidden).
/// - Monotonic `(generation, revision)` token checked before every async state write & notice.
/// - Unconditional teardown on `Local only` or `Offline Session` (cancels tasks, wipes volatile previews).
/// - Sandbox-first defaults (`api.monerium.dev`); Production (`api.monerium.app`) requires
///   explicit opt-in + live Touch ID confirmation (`OwnerAuth.authenticateForSigning`).
@MainActor @Observable
final class MoneriumStore {
    private static var _shared: MoneriumStore?
    static var ifInitialized: MoneriumStore? { _shared }
    static var shared: MoneriumStore {
        if let existing = _shared { return existing }
        let created = MoneriumStore()
        _shared = created
        return created
    }

    private(set) var environment: MoneriumEnvironment = .sandbox
    private(set) var preferTor = true
    private(set) var selectedChain: MoneriumChain = .gnosis
    private(set) var selectedAccountKind: MoneriumAccountKind = .selfCustodyEoa
    private(set) var productionOptedIn = false
    private(set) var status: MoneriumStatusDTO?
    private(set) var pendingOAuth: MoneriumOAuthStartDTO?
    private(set) var pendingSiwe: MoneriumSiweChallengeDTO?
    private(set) var pendingReview: MoneriumPreparedOrderDTO?
    private(set) var linkedAddressInput = ""
    private(set) var busy = false
    private(set) var signing = false
    private(set) var isVisible = false
    private(set) var sessionToken = MoneriumSessionToken()
    var lastError: String?
    var lastAttentionNotice: String?

    @ObservationIgnored private let ownerPrincipalID = UUID()
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private var startupReconciled = false
    @ObservationIgnored private lazy var idleMonitor = PrivateWalletIdleSleepMonitor { [weak self] _ in
        self?.forceTeardown(reason: "Monerium review state cleared after idle lock.")
    }

    private init() {}

    var securityProfile: SecurityProfile { AppSettings.standard.effectiveSecurityProfile }
    var offlineSessionEnforced: Bool { AppSettings.standard.offlineSessionEnforced }

    var liveTorSocketPath: String? {
        if let sock = Launch.supervisor.torSocket, !sock.isEmpty {
            return sock
        }
        return nil
    }

    var torAvailable: Bool { liveTorSocketPath != nil }
    var routingViaTor: Bool { preferTor && torAvailable }

    func setPreferTor(_ enabled: Bool) {
        guard preferTor != enabled else { return }
        preferTor = enabled
        lastError = nil
        Task { await refreshStatus() }
    }

    var transportDecision: MoneriumTransportDecision {
        MoneriumPolicyEvaluator.decide(
            profile: securityProfile,
            offlineSessionEnforced: offlineSessionEnforced,
            preferTor: preferTor,
            torAvailable: torAvailable,
            environment: environment,
            productionOptedIn: productionOptedIn,
            isConsequentialWrite: false
        )
    }

    var liveAllowed: Bool { transportDecision.isAllowed }

    var pendingDrafts: [MoneriumOrderDraftDTO] {
        (status?.journal.drafts ?? []).filter { $0.status == "pendingOwnerApproval" }
    }

    var ibans: [MoneriumIbanDTO] { status?.journal.ibans ?? [] }
    var balances: [MoneriumBalanceDTO] { status?.journal.balances ?? [] }
    var orders: [MoneriumOrderDTO] { status?.journal.orders ?? [] }
    var intents: [MoneriumOrderIntentDTO] { status?.journal.intents ?? [] }
    var isConnected: Bool { status?.session.connected ?? false }

    func setVisible(_ visible: Bool) {
        guard isVisible != visible else { return }
        isVisible = visible
        if visible {
            idleMonitor.installSleepObservers()
            startVisibilityPolling()
            Task { await reconcileStartupIfNeededAndRefresh() }
        } else {
            pollTask?.cancel()
            pollTask = nil
        }
    }

    func selectEnvironment(_ next: MoneriumEnvironment) {
        guard next != environment else { return }
        _ = sessionToken.bumpGeneration()
        environment = next
        if next == .sandbox {
            productionOptedIn = false
        }
        status = nil
        pendingOAuth = nil
        pendingSiwe = nil
        pendingReview = nil
        lastError = nil
        lastAttentionNotice = nil
        if isVisible {
            startVisibilityPolling()
        }
        Task { await refreshStatus() }
    }

    func selectChain(_ next: MoneriumChain) {
        selectedChain = next
    }

    func selectAccountKind(_ next: MoneriumAccountKind) {
        selectedAccountKind = next
    }

    func setLinkedAddress(_ raw: String) {
        linkedAddressInput = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func securityProfileChanged() {
        if offlineSessionEnforced || securityProfile == .localOnly || securityProfile == .anonCloud {
            forceTeardown(reason: transportDecision.reasonMessage)
            return
        }
        Task { await refreshStatus() }
    }

    /// Unconditional teardown on `Local only`, `Offline Session`, idle sleep, or quit.
    func forceTeardown(reason: String? = nil) {
        pollTask?.cancel()
        pollTask = nil
        _ = sessionToken.bumpGeneration()
        busy = false
        signing = false
        productionOptedIn = false
        status = nil
        linkedAddressInput = ""
        pendingOAuth = nil
        pendingSiwe = nil
        pendingReview = nil
        lastError = nil
        if let reason, !reason.isEmpty {
            lastAttentionNotice = reason
        }
    }

    func stopForQuit() {
        forceTeardown(reason: nil)
    }

    func cancelPendingReview() {
        pendingReview = nil
    }

    private func startVisibilityPolling() {
        pollTask?.cancel()
        let capturedGen = sessionToken.generation
        pollTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(45))
                guard let self, !Task.isCancelled, self.isVisible else { break }
                guard self.sessionToken.generation == capturedGen else { break }
                if self.liveAllowed && self.isConnected && !self.busy && !self.signing {
                    await self.syncFromMonerium(silent: true)
                }
            }
        }
    }

    private func reconcileStartupIfNeededAndRefresh() async {
        let captured = sessionToken.bumpRevision()
        if !startupReconciled {
            startupReconciled = true
            struct RecP: Encodable, Sendable { let dataDir: String }
            struct RecR: Decodable, Sendable { let reconciledCount: Int }
            if let res: RecR = try? await CloakFFI.invokeDetached(
                "monerium.reconcile_startup",
                params: RecP(dataDir: Launch.layout.support.path)
            ), res.reconciledCount > 0, sessionToken.matchesGeneration(captured) {
                lastAttentionNotice = "Recovered \(res.reconciledCount) in-flight SEPA order(s) "
                    + "into reconciliation so nothing can be sent twice."
            }
        }
        guard sessionToken.matchesGeneration(captured) else { return }
        await refreshStatus()
    }

    private struct NetParams: Encodable, Sendable {
        let dataDir: String
        let environment: String
        let securityProfile: String
        let offlineSessionEnforced: Bool
        let preferTor: Bool
        let torSocksProxy: String?
        let productionOptedIn: Bool
    }

    private func currentNetParams() -> NetParams {
        NetParams(
            dataDir: Launch.layout.support.path,
            environment: environment.rawValue,
            securityProfile: securityProfile.rawValue,
            offlineSessionEnforced: offlineSessionEnforced,
            preferTor: preferTor,
            torSocksProxy: liveTorSocketPath,
            productionOptedIn: productionOptedIn
        )
    }

    func refreshStatus() async {
        let captured = sessionToken.bumpRevision()
        do {
            let next: MoneriumStatusDTO = try await CloakFFI.invokeDetached(
                "monerium.status",
                params: currentNetParams()
            )
            guard sessionToken.matches(captured) else { return }
            status = next
            if linkedAddressInput.isEmpty, let firstIbanAddr = next.journal.ibans.first?.address {
                linkedAddressInput = firstIbanAddr
            }
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func enableProductionWithTouchID() async {
        let captured = sessionToken.bumpRevision()
        guard environment == .production, !busy, !signing else { return }
        signing = true
        defer {
            if sessionToken.matchesGeneration(captured) {
                signing = false
            }
        }
        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "unlock Monerium Production (live EUR mainnet)",
                bypassGrace: true
            )
            guard sessionToken.matches(captured) else { return }
            productionOptedIn = true
            lastAttentionNotice = "Production mainnet safety gate unlocked for this session."
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func startOAuthSignIn(clientId: String?, email: String?) async -> URL? {
        struct StartP: Encodable, Sendable {
            let dataDir, environment, securityProfile: String
            let offlineSessionEnforced, preferTor, productionOptedIn, skipKycSandbox: Bool
            let ownerVerified: Bool
            let torSocksProxy, clientId, prefillEmail: String?
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        busy = true
        defer {
            if sessionToken.matchesGeneration(captured) { busy = false }
        }
        do {
            if environment.isProduction {
                try await OwnerAuth.authenticateForSigning(
                    reason: "connect Monerium Production (live EUR mainnet)",
                    bypassGrace: true
                )
                guard sessionToken.matches(captured) else { return nil }
            }
            let net = currentNetParams()
            let started: MoneriumOAuthStartDTO = try await CloakFFI.invokeDetached(
                "monerium.start_oauth",
                params: StartP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: net.productionOptedIn,
                    skipKycSandbox: environment == .sandbox,
                    ownerVerified: environment.isProduction,
                    torSocksProxy: net.torSocksProxy,
                    clientId: clientId?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
                    prefillEmail: email?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
                )
            )
            guard sessionToken.matches(captured) else { return nil }
            pendingOAuth = started
            return URL(string: started.authUrl)
        } catch {
            guard sessionToken.matches(captured) else { return nil }
            lastError = error.localizedDescription
            return nil
        }
    }

    func completeOAuth(code: String, state: String) async {
        struct CompleteP: Encodable, Sendable {
            let dataDir, environment, securityProfile, state, code: String
            let offlineSessionEnforced, preferTor, productionOptedIn: Bool
            let torSocksProxy: String?
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        busy = true
        defer {
            if sessionToken.matchesGeneration(captured) { busy = false }
        }
        do {
            let net = currentNetParams()
            let _: MoneriumSessionDTO = try await CloakFFI.invokeDetached(
                "monerium.complete_oauth",
                params: CompleteP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    state: state.trimmingCharacters(in: .whitespacesAndNewlines),
                    code: code.trimmingCharacters(in: .whitespacesAndNewlines),
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: net.productionOptedIn,
                    torSocksProxy: net.torSocksProxy
                )
            )
            guard sessionToken.matches(captured) else { return }
            pendingOAuth = nil
            lastAttentionNotice = "Connected Monerium \(environment.displayName) session (tokens sealed in macOS Keychain)."
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func disconnectSession() async {
        let captured = sessionToken.bumpRevision()
        lastError = nil
        busy = true
        defer {
            if sessionToken.matchesGeneration(captured) { busy = false }
        }
        do {
            let _: MoneriumSessionDTO = try await CloakFFI.invokeDetached(
                "monerium.disconnect",
                params: currentNetParams()
            )
            guard sessionToken.matches(captured) else { return }
            pendingOAuth = nil
            pendingSiwe = nil
            pendingReview = nil
            lastAttentionNotice = "Disconnected Monerium \(environment.displayName) session and erased sealed tokens."
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func buildSiweChallenge(address: String) async {
        struct SiweP: Encodable, Sendable {
            let environment, chain, address: String
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        busy = true
        defer {
            if sessionToken.matchesGeneration(captured) { busy = false }
        }
        do {
            let challenge: MoneriumSiweChallengeDTO = try await CloakFFI.invokeDetached(
                "monerium.build_siwe_link",
                params: SiweP(
                    environment: environment.rawValue,
                    chain: selectedChain.rawValue,
                    address: address.trimmingCharacters(in: .whitespacesAndNewlines)
                )
            )
            guard sessionToken.matches(captured) else { return }
            pendingSiwe = challenge
            linkedAddressInput = challenge.address
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func submitAddressLink(profileId: String, address: String, signature: String) async {
        struct LinkP: Encodable, Sendable {
            let dataDir, environment, securityProfile, profileId, address, chain, signature: String
            let offlineSessionEnforced, preferTor, productionOptedIn, ownerVerified: Bool
            let torSocksProxy: String?
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        signing = true
        defer {
            if sessionToken.matchesGeneration(captured) { signing = false }
        }
        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "link wallet \(address.prefix(10))… to Monerium \(environment.displayName)",
                bypassGrace: true
            )
            guard sessionToken.matches(captured) else { return }
            let net = currentNetParams()
            struct AckR: Decodable, Sendable {}
            let _: AckR = try await CloakFFI.invokeDetached(
                "monerium.link_address",
                params: LinkP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    profileId: profileId,
                    address: address,
                    chain: selectedChain.rawValue,
                    signature: signature,
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: net.productionOptedIn,
                    ownerVerified: true,
                    torSocksProxy: net.torSocksProxy
                )
            )
            guard sessionToken.matches(captured) else { return }
            pendingSiwe = nil
            lastAttentionNotice = "Linked \(selectedChain.displayName) address to Monerium profile."
            await syncFromMonerium(silent: false)
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func provisionIban(address: String) async {
        struct ProvP: Encodable, Sendable {
            let dataDir, environment, securityProfile, address, chain: String
            let offlineSessionEnforced, preferTor, productionOptedIn, ownerVerified: Bool
            let torSocksProxy: String?
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        signing = true
        defer {
            if sessionToken.matchesGeneration(captured) { signing = false }
        }
        do {
            let reason = "provision Monerium \(environment.displayName) IBAN on "
                + "\(selectedChain.displayName) for \(address.prefix(10))…"
            try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
            guard sessionToken.matches(captured) else { return }
            let net = currentNetParams()
            struct AckR: Decodable, Sendable {}
            let _: AckR = try await CloakFFI.invokeDetached(
                "monerium.provision_iban",
                params: ProvP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    address: address,
                    chain: selectedChain.rawValue,
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: net.productionOptedIn,
                    ownerVerified: true,
                    torSocksProxy: net.torSocksProxy
                )
            )
            guard sessionToken.matches(captured) else { return }
            lastAttentionNotice = "Requested dedicated SEPA Instant IBAN on \(selectedChain.displayName)."
            await syncFromMonerium(silent: false)
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func syncFromMonerium(silent: Bool) async {
        struct SyncP: Encodable, Sendable {
            let dataDir, environment, securityProfile: String
            let offlineSessionEnforced, preferTor, productionOptedIn: Bool
            let torSocksProxy, fallbackAddress: String?
        }
        struct SyncR: Decodable, Sendable { let journal: MoneriumJournalDTO }
        let captured = sessionToken.bumpRevision()
        if !silent { lastError = nil }
        busy = true
        defer {
            if sessionToken.matchesGeneration(captured) { busy = false }
        }
        do {
            let net = currentNetParams()
            let _: SyncR = try await CloakFFI.invokeDetached(
                "monerium.sync",
                params: SyncP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: net.productionOptedIn,
                    torSocksProxy: net.torSocksProxy,
                    fallbackAddress: linkedAddressInput.nilIfEmpty
                )
            )
            guard sessionToken.matches(captured) else { return }
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            if !silent { lastError = error.localizedDescription }
        }
    }

    func prepareSepaOrder(
        sourceAddress: String,
        recipientName: String,
        recipientIban: String,
        amountEur: String,
        memo: String?,
        sourceDraftId: String? = nil
    ) async {
        struct PrepP: Encodable, Sendable {
            let dataDir, environment, securityProfile, chain, accountKind: String
            let sourceAddress, recipientName, recipientIban, amountEur: String
            let memo, sourceDraftId, torSocksProxy: String?
            let approvingPrincipalId, approvingDeviceId: String
            let offlineSessionEnforced, preferTor, productionOptedIn: Bool
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        busy = true
        defer {
            if sessionToken.matchesGeneration(captured) { busy = false }
        }
        do {
            let net = currentNetParams()
            let prepared: MoneriumPreparedOrderDTO = try await CloakFFI.invokeDetached(
                "monerium.prepare_order",
                params: PrepP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    chain: selectedChain.rawValue,
                    accountKind: selectedAccountKind.rawValue,
                    sourceAddress: sourceAddress,
                    recipientName: recipientName,
                    recipientIban: recipientIban,
                    amountEur: amountEur,
                    memo: memo?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
                    sourceDraftId: sourceDraftId,
                    torSocksProxy: net.torSocksProxy,
                    approvingPrincipalId: ownerPrincipalID.uuidString,
                    approvingDeviceId: "mac-local-touchid",
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: net.productionOptedIn
                )
            )
            guard sessionToken.matches(captured) else { return }
            pendingReview = prepared
            idleMonitor.touchActivity()
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func approveAndExecutePendingOrder(
        signatureHex: String,
        riskAcknowledged: Bool,
        productionConfirmed: Bool,
        submitRemote: Bool
    ) async {
        guard let review = pendingReview, !signing else { return }
        struct ExecP: Encodable, Sendable {
            let dataDir, environment, securityProfile, intentId, signature: String
            let offlineSessionEnforced, preferTor, productionOptedIn: Bool
            let riskAcknowledged, ownerVerified, submitRemote: Bool
            let torSocksProxy: String?
        }
        struct ExecR: Decodable, Sendable {
            let intent: MoneriumOrderIntentDTO
            let submittedRemote: Bool
        }
        let captured = sessionToken.bumpRevision()
        lastError = nil
        signing = true
        defer {
            if sessionToken.matchesGeneration(captured) { signing = false }
        }
        do {
            idleMonitor.touchActivity()
            let prompt = "approve Monerium \(environment.displayName) SEPA transfer "
                + "\(review.intent.preview.amountEurFormatted) to "
                + "\(review.intent.preview.recipientIbanDisplay)"
            try await OwnerAuth.authenticateForSigning(reason: prompt, bypassGrace: true)
            guard sessionToken.matches(captured) else { return }
            let net = currentNetParams()
            let effProdOptIn = productionOptedIn || productionConfirmed
            let res: ExecR = try await CloakFFI.invokeDetached(
                "monerium.execute_order",
                params: ExecP(
                    dataDir: net.dataDir,
                    environment: net.environment,
                    securityProfile: net.securityProfile,
                    intentId: review.intent.intentId,
                    signature: signatureHex,
                    offlineSessionEnforced: net.offlineSessionEnforced,
                    preferTor: net.preferTor,
                    productionOptedIn: effProdOptIn,
                    riskAcknowledged: riskAcknowledged,
                    ownerVerified: true,
                    submitRemote: submitRemote,
                    torSocksProxy: net.torSocksProxy
                )
            )
            guard sessionToken.matches(captured) else { return }
            pendingReview = nil
            lastAttentionNotice = res.submittedRemote
                ? "Submitted SEPA order \(res.intent.moneriumOrderId ?? res.intent.intentId.prefix(8).description)."
                : "Verified ApprovalBindingV3 & reserved daily EUR budget locally (remote submit paused)."
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func dismissDraft(_ draftID: String) async {
        struct DismissP: Encodable, Sendable { let dataDir, environment, draftId: String }
        let captured = sessionToken.bumpRevision()
        do {
            let _: MoneriumOrderDraftDTO = try await CloakFFI.invokeDetached(
                "monerium.dismiss_draft",
                params: DismissP(
                    dataDir: Launch.layout.support.path,
                    environment: environment.rawValue,
                    draftId: draftID
                )
            )
            guard sessionToken.matches(captured) else { return }
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }

    func clearDisplayHistory() async {
        struct ClearP: Encodable, Sendable { let dataDir, environment: String }
        let captured = sessionToken.bumpRevision()
        do {
            let _: MoneriumJournalDTO = try await CloakFFI.invokeDetached(
                "monerium.clear_history",
                params: ClearP(
                    dataDir: Launch.layout.support.path,
                    environment: environment.rawValue
                )
            )
            guard sessionToken.matches(captured) else { return }
            lastAttentionNotice = "Cleared displayed order list. Durable daily EUR limits remain intact."
            await refreshStatus()
        } catch {
            guard sessionToken.matches(captured) else { return }
            lastError = error.localizedDescription
        }
    }
}

private extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}
