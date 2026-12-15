import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import Foundation
import Observation

struct IMDSnapshot: Equatable, Sendable {
    let page: IMDPageView
    let summary: String
    let previous: String?
    let asOf: Date
    let fromCache: Bool
    let draftFresh, draftStale: String

    func stale(at now: Date) -> Bool { fromCache || now.timeIntervalSince(asOf) >= 60 }
    func draft(stale: Bool) -> String { stale ? draftStale : draftFresh }
}

@MainActor @Observable
final class IMDStore {
    struct PolicyContext: Equatable, Sendable {
        let dataDir, securityProfile: String
        let offline, viaTor: Bool
        let torProxy: String?
    }

    var section: IMDSection =
        AppSettings.standard.lastIMDSection.flatMap(IMDSection.init(rawValue:)) ?? .workers
    {
        didSet {
            guard section != oldValue else { return }
            AppSettings.standard.lastIMDSection = section.rawValue
            if section == .workers && route.section != .workers { show(.workers) }
            else if section == .activity && route.section != .activity { show(.activity) }
        }
    }

    var activityFilter: IMDActivityFilter = .all
    private(set) var path: [IMDRoute] = [.workers]
    private var snapshots: [IMDRoute: IMDSnapshot] = [:]
    private var failures: [IMDRoute: String] = [:]
    private(set) var protocolFailure: String?
    private(set) var versionCommit: String?
    private(set) var versionProtocol: UInt64?
    private(set) var capabilities: IMDCapabilityMatrix?
    private(set) var watchlist: [IMDWatchEntry] = []
    private(set) var retryAfter: Date?
    struct ListLimitKey: Hashable, Sendable { let route: IMDRoute; let section: String }
    private(set) var listLimits: [ListLimitKey: Int] = [:]
    private(set) var draftCheck: IMDDraftCheckReply?
    private(set) var draftError: String?
    private(set) var watchError: String?
    private(set) var loading = false
    private(set) var walletStatus: IMDLocalWalletStatus?
    private(set) var onChainStatus: IMDOnChainWalletStatus?
    private(set) var journalPolicy: IMDTokenSpendPolicy?
    private(set) var orders: [IMDOrderStatusSummary] = []
    private(set) var proposals: [IMDRequestProposal] = []
    private(set) var hasUncertainOrders = false
    private(set) var preflight: IMDRemotePreflightResult?
    private(set) var preparedQuote: IMDPreparedQuote?
    var activeProposalID: String?
    private(set) var paidBusy = false
    private(set) var paidError: String?
    private(set) var paidNotice: String?
    private(set) var walletBusy = false
    private(set) var walletError: String?
    private(set) var walletNotice: String?

    private var connection: IMDConnection = .hidden
    private var policy: PolicyContext?
    private var activeTask: Task<Void, Never>?
    private var activeRequestID: String?
    private var draftCheckGen: UInt64 = 0
    private var capabilitiesGen: UInt64 = 0
    private var watchlistGen: UInt64 = 0
    private var journalGen: UInt64 = 0
    private var watchlistTask: Task<Void, Never>?
    private var lastCompletedPath: [IMDRoute] = [.workers]

    private struct InspectReq: Encodable, Sendable {
        let dataDir, securityProfile: String
        let route: IMDRoute?
        let offlineSessionEnforced, viaTor: Bool
        let torSocksProxy, requestId: String?
    }

    var route: IMDRoute { path.last ?? .workers }
    var snapshot: IMDSnapshot? { snapshots[route] }
    var failure: String? { protocolFailure ?? failures[route] }

    var available: Bool { connection.canRead }

    func canRead(at now: Date) -> Bool { available && (retryAfter ?? .distantPast) <= now }
    func canInspect(at now: Date) -> Bool { canRead(at: now) && protocolFailure == nil }
    func limit(for route: IMDRoute, section: String = "") -> Int { listLimits[ListLimitKey(route: route, section: section)] ?? 25 }
    func setLimit(_ value: Int, for route: IMDRoute, section: String = "") { listLimits[ListLimitKey(route: route, section: section)] = max(25, value) }

    func clearDraftCheck() {
        draftCheckGen &+= 1
        draftCheck = nil
        draftError = nil
        preflight = nil
        preparedQuote = nil
        paidError = nil
    }

    var pendingProposals: [IMDRequestProposal] { proposals.filter(\.isPending) }
    var uncertainOrders: [IMDOrderStatusSummary] { orders.filter(\.isUncertain) }

    private func inspectReq(_ p: PolicyContext, route: IMDRoute? = nil, requestId: String? = nil) -> InspectReq {
        InspectReq(
            dataDir: p.dataDir, securityProfile: p.securityProfile, route: route,
            offlineSessionEnforced: p.offline, viaTor: p.viaTor, torSocksProxy: p.torProxy,
            requestId: requestId
        )
    }

    private func makeSnapshot(_ reply: IMDInspectReply, previous: String?, fromCache: Bool) -> IMDSnapshot {
        IMDSnapshot(
            page: reply.page, summary: reply.summary, previous: previous,
            asOf: imdDate(reply.asOf) ?? imdDate(reply.receivedAt) ?? .now, fromCache: fromCache,
            draftFresh: reply.safeChatDraftFresh, draftStale: reply.safeChatDraftStale
        )
    }

    /// Silent cancellation without stamping false `"Refresh cancelled."` error (SM-2).
    private func abortPending(markInterruptedRefresh: Bool) {
        if let reqID = activeRequestID {
            activeRequestID = nil
            Task.detached(priority: .utility) {
                struct CancelReq: Encodable { let requestId: String }
                _ = try? CloakFFI.invokeRawJSONData("imd.cancel", params: CancelReq(requestId: reqID))
            }
        }
        let wasLoading = activeTask != nil
        activeTask?.cancel()
        activeTask = nil
        loading = false
        guard wasLoading else { return }
        if snapshots[route] == nil && path != lastCompletedPath {
            // Interrupted uncached detail lookup restores last completed review (SM-8).
            path = lastCompletedPath
        } else if markInterruptedRefresh && snapshots[route] != nil {
            failures[route] = "Refresh interrupted. Retry to update."
        }
    }

    func connect(_ next: IMDConnection, policy nextPolicy: PolicyContext) {
        let prevPolicy = policy
        let changed = connection != next || prevPolicy != nextPolicy
        let postureChanged = !next.canRead
            || prevPolicy?.securityProfile != nextPolicy.securityProfile
            || prevPolicy?.offline != nextPolicy.offline
            || prevPolicy?.viaTor != nextPolicy.viaTor
        connection = next
        policy = nextPolicy
        if postureChanged {
            preparedQuote = nil
            preflight = nil
        }
        if changed {
            abortPending(markInterruptedRefresh: next == .hidden)
            if next != .hidden { loadPersistedState() }
        }
        guard next != .hidden, snapshot == nil else { return }
        let onRootList = path.count == 1 && (section == .workers || section == .activity)
        if available && protocolFailure == nil && failure == nil && onRootList {
            refresh()
        } else if !available {
            loadCachedSnapshot(for: route)
        }
    }

    func show(_ next: IMDRoute) {
        abortPending(markInterruptedRefresh: false)
        if next == .workers || next == .activity {
            path = [next]
            section = next.section
        } else if let index = path.firstIndex(of: next) {
            path = Array(path.prefix(through: index))
            section = next.section
        } else {
            if path.first?.section != next.section {
                path = [next.section == .workers ? .workers : .activity, next]
            } else {
                path.append(next)
            }
            section = next.section
        }
        listLimits = listLimits.filter { $0.key.route != next }
        snapshots = snapshots.filter {
            $0.key == .workers || $0.key == .activity || path.contains($0.key)
        }
        failures = failures.filter { snapshots[$0.key] != nil }
        if snapshots[next] != nil {
            lastCompletedPath = path
        } else if available && protocolFailure == nil {
            refresh()
        } else if !available {
            loadCachedSnapshot(for: next)
        }
    }

    func back() {
        if let parent = path.dropLast().last { show(parent) }
    }

    func cancel() {
        guard activeTask != nil else { return }
        abortPending(markInterruptedRefresh: false)
        failures[route] = "Refresh cancelled."
    }

    func refresh() {
        guard let policy, !loading, canRead(at: .now) else { return }
        retryAfter = nil
        let target = route
        let prevSummary = snapshots[target]?.summary
        let requestID = UUID().uuidString.lowercased()
        activeRequestID = requestID
        loading = true
        let req = inspectReq(policy, route: target, requestId: requestID)
        activeTask = Task {
            defer {
                if activeRequestID == requestID {
                    activeRequestID = nil
                    activeTask = nil
                    loading = false
                }
            }
            do {
                let reply: IMDInspectReply = try await CloakFFI.invokeDetached("imd.inspect", params: req)
                guard !Task.isCancelled, activeRequestID == requestID else { return }
                // Atomic publication after all sub-reads complete (SM-7).
                protocolFailure = nil
                versionProtocol = reply.versionProtocol
                versionCommit = reply.versionCommit
                capabilitiesGen &+= 1
                capabilities = reply.capabilities
                let previous = reply.previousSummary ?? (prevSummary == reply.summary ? nil : prevSummary)
                snapshots[target] = makeSnapshot(reply, previous: previous, fromCache: reply.fromCache)
                failures[target] = nil
                if route == target { lastCompletedPath = path }
            } catch let err as CloakFFIError {
                guard !Task.isCancelled, activeRequestID == requestID else { return }
                if err.code.hasPrefix("imd_unsupported_protocol:") {
                    versionProtocol = nil
                    versionCommit = nil
                    protocolFailure = err.message
                } else if err.code.hasPrefix("imd_rate_limited:") {
                    let iso = String(err.code.dropFirst("imd_rate_limited:".count))
                    retryAfter = imdDate(iso) ?? .now.addingTimeInterval(60)
                    failures[target] = "IMD paused reads. You can retry now."
                } else if err.code != "imd_cancelled" {
                    failures[target] = err.message
                }
            } catch {
                guard !Task.isCancelled, activeRequestID == requestID else { return }
                failures[target] = "Can’t reach IMD. Check the connection and retry."
            }
        }
    }

    func addWatchTarget(_ input: String, label: String? = nil) {
        guard let policy else { return }
        struct Req: Encodable, Sendable {
            let dataDir, input: String
            let label: String?
        }
        updateWatchlist("imd.watch_add", params: Req(dataDir: policy.dataDir, input: input, label: label))
    }

    func removeWatchTarget(_ entry: IMDWatchEntry) {
        guard let policy else { return }
        struct Req: Encodable, Sendable { let dataDir, kind, value: String }
        updateWatchlist("imd.watch_remove", params: Req(dataDir: policy.dataDir, kind: entry.kind, value: entry.value))
    }

    private func updateWatchlist<P: Encodable & Sendable>(_ op: String, params: P) {
        watchlistGen &+= 1
        let gen = watchlistGen
        watchError = nil
        let prior = watchlistTask
        watchlistTask = Task {
            _ = await prior?.value
            do {
                let updated: [IMDWatchEntry] = try await CloakFFI.invokeDetached(op, params: params)
                guard gen == watchlistGen else { return }
                watchlist = updated
            } catch let err as CloakFFIError {
                guard gen == watchlistGen else { return }
                watchError = err.message
            } catch {
                guard gen == watchlistGen else { return }
                watchError = error.localizedDescription
            }
        }
    }

    /// Runs local Two-Way Disclosure Firewall against secrets, PII, merged private terms,
    /// USER.md, MEMORY.md, active project notes, and approved Library folders.
    func runDraftDisclosureCheck(
        outputKind: String,
        brief: String,
        publicSourceURL: String,
        settings: AppSettings
    ) {
        draftCheckGen &+= 1
        let gen = draftCheckGen
        draftCheck = nil
        draftError = nil
        struct CheckReq: Encodable, Sendable {
            let outputKind, brief: String
            let publicSourceUrl: String?
            let privateTerms: [String]
            let privateCorpus: [[String]]
        }
        let trimmedURL = publicSourceURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let project = settings.activeProjectProfile
        let mergedRaw = ProjectProfileResolver.mergedPrivateTermsRaw(
            active: project, globalTermsRaw: settings.doorPrivateTerms
        )
        let privateTerms = PrivacyShieldPolicy.parsePrivateTerms(mergedRaw)
        let folders = ProjectProfileResolver.effectiveApprovedFolders(
            active: project, globalFolders: settings.localApprovedFolders
        )
        let useMemory = settings.localUseMemory
        let syncHermes = settings.localSyncHermesMemory
        let probeText = "\(brief) \(trimmedURL)"
        let (projectName, projectNotes) = (project?.name, project?.localNotes)
        Task {
            do {
                let corpus: [[String]] = await Task.detached(priority: .userInitiated) {
                    let mem = useMemory ? LocalMemoryStore().load(syncHermes: syncHermes) : .init()
                    return LocalFolderRAGIndex.shared.buildPrivateCorpus(
                        probeText: probeText,
                        userMarkdown: mem.user,
                        memoryMarkdown: mem.memory,
                        projectName: projectName,
                        projectNotes: projectNotes,
                        folders: folders
                    )
                }.value
                guard gen == draftCheckGen else { return }
                let req = CheckReq(
                    outputKind: outputKind,
                    brief: brief,
                    publicSourceUrl: trimmedURL.isEmpty ? nil : trimmedURL,
                    privateTerms: privateTerms,
                    privateCorpus: corpus
                )
                let reply: IMDDraftCheckReply = try await CloakFFI.invokeDetached("imd.check_draft", params: req)
                guard gen == draftCheckGen else { return }
                draftCheck = reply
            } catch let err as CloakFFIError {
                guard gen == draftCheckGen else { return }
                draftCheck = nil
                draftError = err.message
            } catch {
                guard gen == draftCheckGen else { return }
                draftCheck = nil
                draftError = error.localizedDescription
            }
        }
    }

    private func loadPersistedState() {
        guard let policy else { return }
        capabilitiesGen &+= 1
        journalGen &+= 1
        let capGen = capabilitiesGen
        let watchGen = watchlistGen
        let jGen = journalGen
        let req = inspectReq(policy)
        struct DirReq: Encodable, Sendable { let dataDir: String }
        let dirReq = DirReq(dataDir: policy.dataDir)
        Task {
            if let st: IMDWorkspaceState = try? await CloakFFI.invokeDetached("imd.state", params: req) {
                if capGen == capabilitiesGen { capabilities = st.capabilities }
                if watchGen == watchlistGen { watchlist = st.watchlist }
            }
            if let ws: IMDLocalWalletStatus = try? await CloakFFI.invokeDetached(
                "imd.wallet_status", params: dirReq
            ), jGen == journalGen {
                walletStatus = ws
            }
            if let j: IMDJournalSnapshot = try? await CloakFFI.invokeDetached(
                "imd.journal_state", params: dirReq
            ), jGen == journalGen {
                applyJournal(j)
            }
        }
    }

    private func applyJournal(_ snap: IMDJournalSnapshot) {
        journalPolicy = snap.policy
        orders = snap.orders
        proposals = snap.proposals
        hasUncertainOrders = snap.hasUncertain
    }

    func reloadPaidState() {
        guard let policy else { return }
        journalGen &+= 1
        let jGen = journalGen
        struct DirReq: Encodable, Sendable { let dataDir: String }
        let dirReq = DirReq(dataDir: policy.dataDir)
        Task {
            if let ws: IMDLocalWalletStatus = try? await CloakFFI.invokeDetached(
                "imd.wallet_status", params: dirReq
            ), jGen == journalGen {
                walletStatus = ws
            }
            if let j: IMDJournalSnapshot = try? await CloakFFI.invokeDetached(
                "imd.journal_state", params: dirReq
            ), jGen == journalGen {
                applyJournal(j)
            }
        }
    }

    func createDedicatedWallet() {
        guard let policy, !walletBusy else { return }
        walletBusy = true
        walletError = nil
        walletNotice = nil
        struct DirReq: Encodable, Sendable { let dataDir: String }
        let dirReq = DirReq(dataDir: policy.dataDir)
        Task {
            defer { walletBusy = false }
            do {
                let ws: IMDLocalWalletStatus = try await CloakFFI.invokeDetached(
                    "imd.wallet_create", params: dirReq
                )
                journalGen &+= 1
                walletStatus = ws
                walletNotice = "Dedicated IMD Ethereum wallet ready. Back it up via Wallet Recovery (.cloakvault)."
            } catch let err as CloakFFIError {
                walletError = err.message
            } catch {
                walletError = error.localizedDescription
            }
        }
    }

    private func fetchOnChainStatus(
        policy: PolicyContext,
        rpcURL: String?
    ) async throws -> IMDOnChainWalletStatus {
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy, rpcUrl: String?
        }
        let trimmed = rpcURL?.trimmingCharacters(in: .whitespacesAndNewlines)
        let req = Req(
            dataDir: policy.dataDir, securityProfile: policy.securityProfile,
            offlineSessionEnforced: policy.offline, viaTor: policy.viaTor,
            torSocksProxy: policy.torProxy, rpcUrl: trimmed?.isEmpty == false ? trimmed : nil
        )
        return try await CloakFFI.invokeDetached("imd.onchain_status", params: req)
    }

    func refreshOnChainWallet(rpcURL: String? = nil) {
        guard let policy, !walletBusy, available else { return }
        walletBusy = true
        walletError = nil
        walletNotice = nil
        Task {
            defer { walletBusy = false }
            do {
                onChainStatus = try await fetchOnChainStatus(policy: policy, rpcURL: rpcURL)
            } catch let err as CloakFFIError {
                walletError = err.message
            } catch {
                walletError = error.localizedDescription
            }
        }
    }

    func saveSpendPolicy(
        allowedRecipient: String,
        perRequestCapAtomic: String,
        cumulativeCapAtomic: String,
        mainnetOptInRequired: Bool = true
    ) {
        guard let policy, !walletBusy else { return }
        walletBusy = true
        walletError = nil
        walletNotice = nil
        struct Req: Encodable, Sendable {
            let dataDir: String
            let allowedRecipients: [String]
            let perRequestCapAtomic, cumulativeCapAtomic: String
            let mainnetOptInRequired: Bool
        }
        let recips = allowedRecipient
            .split { $0 == "," || $0 == "\n" || $0 == ";" }
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let req = Req(
            dataDir: policy.dataDir, allowedRecipients: recips,
            perRequestCapAtomic: perRequestCapAtomic, cumulativeCapAtomic: cumulativeCapAtomic,
            mainnetOptInRequired: mainnetOptInRequired
        )
        Task {
            defer { walletBusy = false }
            do {
                let updated: IMDTokenSpendPolicy = try await CloakFFI.invokeDetached(
                    "imd.policy_set", params: req
                )
                journalPolicy = updated
                walletNotice = "Saved IMD spend caps and recipient allowlist."
            } catch let err as CloakFFIError {
                walletError = err.message
            } catch {
                walletError = error.localizedDescription
            }
        }
    }

    func approvePermit2(amountAtomic: String, mainnetOptIn: Bool, rpcURL: String? = nil) {
        guard let initialPolicy = policy, !walletBusy, available else { return }
        walletBusy = true
        walletError = nil
        walletNotice = nil
        let isRevoke = amountAtomic == "0"
        let reason = isRevoke
            ? "Authenticate to revoke IMD Permit2 allowance on Ethereum."
            : "Authenticate to approve bounded IMD Permit2 allowance (\(imdFormatAtomicDisplay(amountAtomic)))."
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile, amountAtomic: String
            let offlineSessionEnforced, viaTor, mainnetOptIn: Bool
            let torSocksProxy, rpcUrl: String?
        }
        let trimmed = rpcURL?.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            defer { walletBusy = false }
            do {
                try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
                guard let livePolicy = self.policy, self.available, livePolicy == initialPolicy else {
                    walletError = "Connection settings changed during authentication. Review posture and retry."
                    return
                }
                let req = Req(
                    dataDir: livePolicy.dataDir, securityProfile: livePolicy.securityProfile,
                    amountAtomic: amountAtomic, offlineSessionEnforced: livePolicy.offline,
                    viaTor: livePolicy.viaTor, mainnetOptIn: mainnetOptIn,
                    torSocksProxy: livePolicy.torProxy, rpcUrl: trimmed?.isEmpty == false ? trimmed : nil
                )
                let receipt: IMDPermit2TxReceipt = try await CloakFFI.invokeDetached(
                    "imd.permit2_approve", params: req
                )
                walletNotice = receipt.isRevoke
                    ? "Permit2 revoke broadcast (\(receipt.txHash.prefix(12))…)."
                    : "Bounded Permit2 approve broadcast (\(receipt.txHash.prefix(12))…)."
                if let postPolicy = self.policy, self.available,
                   let refreshed = try? await fetchOnChainStatus(policy: postPolicy, rpcURL: rpcURL) {
                    onChainStatus = refreshed
                }
            } catch OwnerAuth.Failure.cancelled {
                walletError = "Touch ID cancelled — Permit2 transaction was not signed."
            } catch let err as CloakFFIError {
                walletError = err.message
            } catch {
                walletError = error.localizedDescription
            }
        }
    }

    func runRemotePreflight(
        outputKind: String,
        brief: String,
        publicSourceURL: String,
        requestedGoalSteps: UInt32?,
        settings: AppSettings
    ) {
        guard let policy, let check = draftCheck, check.disclosureScan.passed, !paidBusy, available else { return }
        paidBusy = true
        paidError = nil
        paidNotice = nil
        preparedQuote = nil
        let gen = draftCheckGen
        let trimmedURL = publicSourceURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let project = settings.activeProjectProfile
        let mergedRaw = ProjectProfileResolver.mergedPrivateTermsRaw(
            active: project, globalTermsRaw: settings.doorPrivateTerms
        )
        let privateTerms = PrivacyShieldPolicy.parsePrivateTerms(mergedRaw)
        let folders = ProjectProfileResolver.effectiveApprovedFolders(
            active: project, globalFolders: settings.localApprovedFolders
        )
        let (useMemory, syncHermes) = (settings.localUseMemory, settings.localSyncHermesMemory)
        let (projectName, projectNotes) = (project?.name, project?.localNotes)
        let probeText = "\(brief) \(trimmedURL)"
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile, outputKind, brief, draftCheckToken: String
            let offlineSessionEnforced, viaTor, allowPurchasedChildJobs: Bool
            let torSocksProxy, publicSourceUrl: String?
            let requestedGoalSteps: UInt32?
            let privateTerms: [String]
            let privateCorpus: [[String]]
        }
        Task {
            defer { paidBusy = false }
            do {
                let corpus: [[String]] = await Task.detached(priority: .userInitiated) {
                    let mem = useMemory ? LocalMemoryStore().load(syncHermes: syncHermes) : .init()
                    return LocalFolderRAGIndex.shared.buildPrivateCorpus(
                        probeText: probeText, userMarkdown: mem.user, memoryMarkdown: mem.memory,
                        projectName: projectName, projectNotes: projectNotes, folders: folders
                    )
                }.value
                guard gen == draftCheckGen else { return }
                let req = Req(
                    dataDir: policy.dataDir, securityProfile: policy.securityProfile,
                    outputKind: outputKind, brief: brief, draftCheckToken: check.draftCheckToken,
                    offlineSessionEnforced: policy.offline, viaTor: policy.viaTor,
                    allowPurchasedChildJobs: false, torSocksProxy: policy.torProxy,
                    publicSourceUrl: trimmedURL.isEmpty ? nil : trimmedURL,
                    requestedGoalSteps: outputKind == "research_goal" ? requestedGoalSteps : nil,
                    privateTerms: privateTerms, privateCorpus: corpus
                )
                let res: IMDRemotePreflightResult = try await CloakFFI.invokeDetached(
                    "imd.preflight", params: req
                )
                guard gen == draftCheckGen else { return }
                preflight = res
            } catch let err as CloakFFIError {
                guard gen == draftCheckGen else { return }
                handlePaidError(err)
            } catch {
                guard gen == draftCheckGen else { return }
                paidError = error.localizedDescription
            }
        }
    }

    func requestPaidQuote(
        outputKind: String,
        brief: String,
        publicSourceURL: String,
        requestedGoalSteps: UInt32?,
        mainnetOptIn: Bool
    ) {
        guard let policy, let pre = preflight, pre.blockers.isEmpty, !paidBusy, available else { return }
        paidBusy = true
        paidError = nil
        paidNotice = nil
        preparedQuote = nil
        let gen = draftCheckGen
        let trimmedURL = publicSourceURL.trimmingCharacters(in: .whitespacesAndNewlines)
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile, outputKind, brief, normalizedInputHash: String
            let offlineSessionEnforced, viaTor, allowPurchasedChildJobs, mainnetOptIn: Bool
            let torSocksProxy, publicSourceUrl: String?
            let requestedGoalSteps: UInt32?
        }
        let req = Req(
            dataDir: policy.dataDir, securityProfile: policy.securityProfile,
            outputKind: outputKind, brief: brief, normalizedInputHash: pre.normalizedInputHash,
            offlineSessionEnforced: policy.offline, viaTor: policy.viaTor,
            allowPurchasedChildJobs: false, mainnetOptIn: mainnetOptIn,
            torSocksProxy: policy.torProxy, publicSourceUrl: trimmedURL.isEmpty ? nil : trimmedURL,
            requestedGoalSteps: outputKind == "research_goal" ? requestedGoalSteps : nil
        )
        Task {
            defer { paidBusy = false }
            do {
                let q: IMDPreparedQuote = try await CloakFFI.invokeDetached("imd.quote", params: req)
                guard gen == draftCheckGen else { return }
                preparedQuote = q
            } catch let err as CloakFFIError {
                guard gen == draftCheckGen else { return }
                handlePaidError(err)
            } catch {
                guard gen == draftCheckGen else { return }
                paidError = error.localizedDescription
            }
        }
    }

    func setWalletError(_ message: String) {
        walletError = message
        walletNotice = nil
    }

    func approveAndSubmitQuote(mainnetOptIn: Bool, rpcURL: String? = nil) {
        guard let initialPolicy = policy, let quote = preparedQuote, !paidBusy, available else { return }
        if TimeInterval(quote.review.expiresAt) <= Date.now.timeIntervalSince1970 {
            preparedQuote = nil
            paidError = "This quote has expired. Request a fresh quote before paying."
            return
        }
        paidBusy = true
        paidError = nil
        paidNotice = nil
        let gen = draftCheckGen
        let amtLabel = imdFormatAtomicDisplay(quote.review.amountAtomic)
        let reason = "Authenticate to authorize \(amtLabel) on Ethereum for IMD order \(quote.orderId)."
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile, expectedReviewedPayloadHash: String
            let offlineSessionEnforced, viaTor, mainnetOptIn: Bool
            let torSocksProxy: String?
            let prepared: IMDPreparedQuote
            let proposalId, rpcUrl: String?
        }
        let trimmedRPC = rpcURL?.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            defer { paidBusy = false }
            do {
                try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
                guard gen == draftCheckGen else {
                    paidError = "Request changed during authentication. Re-check and request a fresh quote."
                    return
                }
                guard let livePolicy = self.policy, self.available, livePolicy == initialPolicy else {
                    preparedQuote = nil
                    paidError = "Connection settings changed during authentication. Request a fresh quote."
                    return
                }
                guard TimeInterval(quote.review.expiresAt) > Date.now.timeIntervalSince1970 else {
                    preparedQuote = nil
                    paidError = "This quote expired during authentication. Request a fresh quote before paying."
                    return
                }
                let req = Req(
                    dataDir: livePolicy.dataDir, securityProfile: livePolicy.securityProfile,
                    expectedReviewedPayloadHash: quote.reviewedPayloadHash,
                    offlineSessionEnforced: livePolicy.offline, viaTor: livePolicy.viaTor,
                    mainnetOptIn: mainnetOptIn, torSocksProxy: livePolicy.torProxy,
                    prepared: quote, proposalId: activeProposalID,
                    rpcUrl: trimmedRPC?.isEmpty == false ? trimmedRPC : nil
                )
                let summary: IMDOrderStatusSummary = try await CloakFFI.invokeDetached(
                    "imd.submit_approved", params: req
                )
                preparedQuote = nil
                activeProposalID = nil
                let orderRef = summary.orderId ?? summary.operationId
                let pState = summary.paymentTrack.state
                let aState = summary.admissionTrack.state
                paidNotice = "Order \(orderRef) submitted (\(pState))."
                reloadPaidState()
                await UnifiedAgentProposalsStore.shared.refresh(settings: AppSettings.standard)
                Notifier.shared.post(
                    id: "imd-order-\(summary.operationId)",
                    title: "IMD Order Updated",
                    body: "Order \(orderRef): \(pState) / \(aState).",
                    imdTarget: orderRef
                )
            } catch OwnerAuth.Failure.cancelled {
                paidError = "Touch ID cancelled — nothing was signed or sent."
            } catch let err as CloakFFIError {
                handlePaidError(err)
                reloadPaidState()
            } catch {
                paidError = error.localizedDescription
                reloadPaidState()
            }
        }
    }

    func dismissProposal(_ proposalID: String, reason: String = "Dismissed by user") {
        guard let policy, !paidBusy else { return }
        paidBusy = true
        paidError = nil
        paidNotice = nil
        struct Req: Encodable, Sendable { let dataDir, proposalId, reason: String }
        let req = Req(dataDir: policy.dataDir, proposalId: proposalID, reason: reason)
        Task {
            defer { paidBusy = false }
            do {
                let _: IMDRequestProposal = try await CloakFFI.invokeDetached(
                    "imd.proposal_dismiss", params: req
                )
                if activeProposalID == proposalID { activeProposalID = nil }
                reloadPaidState()
                await UnifiedAgentProposalsStore.shared.refresh(settings: AppSettings.standard)
            } catch let err as CloakFFIError {
                paidError = err.message
            } catch {
                paidError = error.localizedDescription
            }
        }
    }

    func reconcileOrder(_ operationID: String) {
        guard let policy, !paidBusy, available else { return }
        paidBusy = true
        paidError = nil
        paidNotice = nil
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile, operationId: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy: String?
        }
        let req = Req(
            dataDir: policy.dataDir, securityProfile: policy.securityProfile,
            operationId: operationID, offlineSessionEnforced: policy.offline,
            viaTor: policy.viaTor, torSocksProxy: policy.torProxy
        )
        Task {
            defer { paidBusy = false }
            do {
                let updated: IMDOrderStatusSummary = try await CloakFFI.invokeDetached(
                    "imd.reconcile_order", params: req
                )
                paidNotice = "Reconciled \(updated.orderId ?? updated.operationId): \(updated.paymentTrack.state)."
                reloadPaidState()
            } catch let err as CloakFFIError {
                handlePaidError(err)
            } catch {
                paidError = error.localizedDescription
            }
        }
    }

    func recoverOrdersByPayer() {
        guard let policy, !paidBusy, available else { return }
        paidBusy = true
        paidError = nil
        paidNotice = nil
        struct Req: Encodable, Sendable {
            let dataDir, securityProfile: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy: String?
        }
        struct Res: Decodable { let merged: Int }
        let req = Req(
            dataDir: policy.dataDir, securityProfile: policy.securityProfile,
            offlineSessionEnforced: policy.offline, viaTor: policy.viaTor,
            torSocksProxy: policy.torProxy
        )
        Task {
            defer { paidBusy = false }
            do {
                let res: Res = try await CloakFFI.invokeDetached("imd.recover_paid_by", params: req)
                paidNotice = res.merged > 0
                    ? "Recovered \(res.merged.formatted()) paid order(s) from IMD index."
                    : "No new orders found on IMD paid-by index."
                reloadPaidState()
            } catch let err as CloakFFIError {
                handlePaidError(err)
            } catch {
                paidError = error.localizedDescription
            }
        }
    }

    private func handlePaidError(_ err: CloakFFIError) {
        if err.code.hasPrefix("imd_rate_limited:") {
            let iso = String(err.code.dropFirst("imd_rate_limited:".count))
            retryAfter = imdDate(iso) ?? .now.addingTimeInterval(60)
        }
        paidError = err.message
    }

    private func loadCachedSnapshot(for target: IMDRoute) {
        guard let policy else { return }
        let req = inspectReq(policy, route: target, requestId: nil)
        Task {
            if let reply: IMDInspectReply = try? await CloakFFI.invokeDetached("imd.inspect", params: req),
               connection != .hidden, reply.fromCache, !available, snapshots[target] == nil,
               target == .workers || target == .activity || path.contains(target) {
                snapshots[target] = makeSnapshot(reply, previous: reply.previousSummary, fromCache: true)
            }
        }
    }
}
