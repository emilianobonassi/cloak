import CloakChat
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
    private(set) var loading = false

    private var connection: IMDConnection = .hidden
    private var policy: PolicyContext?
    private var activeTask: Task<Void, Never>?
    private var activeRequestID: String?
    private var lastCompletedPath: [IMDRoute] = [.workers]

    var route: IMDRoute { path.last ?? .workers }
    var snapshot: IMDSnapshot? { snapshots[route] }
    var failure: String? { protocolFailure ?? failures[route] }

    var available: Bool { connection.canRead }

    func canRead(at now: Date) -> Bool { available && (retryAfter ?? .distantPast) <= now }
    func canInspect(at now: Date) -> Bool { canRead(at: now) && protocolFailure == nil }
    func limit(for route: IMDRoute, section: String = "") -> Int { listLimits[ListLimitKey(route: route, section: section)] ?? 25 }
    func setLimit(_ value: Int, for route: IMDRoute, section: String = "") { listLimits[ListLimitKey(route: route, section: section)] = max(25, value) }
    func showMore(for route: IMDRoute, section: String = "") { setLimit(limit(for: route, section: section) + 25, for: route, section: section) }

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
        let changed = connection != next || policy != nextPolicy
        connection = next
        policy = nextPolicy
        if changed {
            abortPending(markInterruptedRefresh: next == .hidden)
            loadPersistedState()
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
        struct InspectReq: Encodable, Sendable {
            let dataDir, securityProfile: String
            let route: IMDRoute
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy, requestId: String?
        }
        let req = InspectReq(
            dataDir: policy.dataDir,
            securityProfile: policy.securityProfile,
            route: target,
            offlineSessionEnforced: policy.offline,
            viaTor: policy.viaTor,
            torSocksProxy: policy.torProxy,
            requestId: requestID
        )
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
                let asOf = imdDate(reply.asOf) ?? imdDate(reply.receivedAt) ?? .now
                // Atomic publication after all sub-reads complete (SM-7).
                protocolFailure = nil
                versionProtocol = reply.versionProtocol
                versionCommit = reply.versionCommit
                capabilities = reply.capabilities
                snapshots[target] = IMDSnapshot(
                    page: reply.page,
                    summary: reply.summary,
                    previous: reply.previousSummary ?? (prevSummary == reply.summary ? nil : prevSummary),
                    asOf: asOf,
                    fromCache: reply.fromCache,
                    draftFresh: reply.safeChatDraftFresh,
                    draftStale: reply.safeChatDraftStale
                )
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
        Task {
            if let list: [IMDWatchEntry] = try? await CloakFFI.invokeDetached(op, params: params) {
                watchlist = list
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
                let req = CheckReq(
                    outputKind: outputKind,
                    brief: brief,
                    publicSourceUrl: trimmedURL.isEmpty ? nil : trimmedURL,
                    privateTerms: privateTerms,
                    privateCorpus: corpus
                )
                draftCheck = try await CloakFFI.invokeDetached("imd.check_draft", params: req)
            } catch let err as CloakFFIError {
                draftCheck = nil
                draftError = err.message
            } catch {
                draftCheck = nil
                draftError = error.localizedDescription
            }
        }
    }

    private func loadPersistedState() {
        guard let policy else { return }
        struct StateReq: Encodable, Sendable {
            let dataDir, securityProfile: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy: String?
        }
        let req = StateReq(
            dataDir: policy.dataDir,
            securityProfile: policy.securityProfile,
            offlineSessionEnforced: policy.offline,
            viaTor: policy.viaTor,
            torSocksProxy: policy.torProxy
        )
        Task {
            if let st: IMDWorkspaceState = try? await CloakFFI.invokeDetached("imd.state", params: req) {
                capabilities = st.capabilities
                watchlist = st.watchlist
            }
        }
    }

    private func loadCachedSnapshot(for target: IMDRoute) {
        guard let policy else { return }
        struct CacheReq: Encodable, Sendable {
            let dataDir, securityProfile: String
            let route: IMDRoute
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy, requestId: String?
        }
        let req = CacheReq(
            dataDir: policy.dataDir,
            securityProfile: policy.securityProfile,
            route: target,
            offlineSessionEnforced: policy.offline,
            viaTor: policy.viaTor,
            torSocksProxy: policy.torProxy,
            requestId: nil
        )
        Task {
            if let reply: IMDInspectReply = try? await CloakFFI.invokeDetached("imd.inspect", params: req),
               reply.fromCache {
                let asOf = imdDate(reply.asOf) ?? imdDate(reply.receivedAt) ?? .now
                snapshots[target] = IMDSnapshot(
                    page: reply.page,
                    summary: reply.summary,
                    previous: reply.previousSummary,
                    asOf: asOf,
                    fromCache: true,
                    draftFresh: reply.safeChatDraftFresh,
                    draftStale: reply.safeChatDraftStale
                )
            }
        }
    }
}
