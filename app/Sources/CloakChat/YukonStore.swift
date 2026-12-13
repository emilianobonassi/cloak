import CloakControl
import CloakFFI
import Foundation
import Observation

public struct YukonTrackState: Codable, Sendable {
    public var candidates: [YukonCandidate]
    public var history: YukonHistory?
    public var resultsDate: Date?
    public var savedReceipt: YukonPinnedReceipt?

    public init(
        candidates: [YukonCandidate] = [],
        history: YukonHistory? = nil,
        resultsDate: Date? = nil,
        savedReceipt: YukonPinnedReceipt? = nil
    ) {
        self.candidates = candidates
        self.history = history
        self.resultsDate = resultsDate
        self.savedReceipt = savedReceipt
    }
}

public struct YukonCacheFile: Codable, Sendable {
    public var tracks: [YukonTrack]
    public var catalogDate: Date?
    public var selected: YukonTrack?
    public var byTrack: [UUID: YukonTrackState]

    public init(
        tracks: [YukonTrack] = [],
        catalogDate: Date? = nil,
        selected: YukonTrack? = nil,
        byTrack: [UUID: YukonTrackState] = [:]
    ) {
        self.tracks = tracks
        self.catalogDate = catalogDate
        self.selected = selected
        self.byTrack = byTrack
    }
}

public struct YukonFFIReply: Decodable, Sendable {
    public let kind: String
    public let tracks: [YukonTrack]?
    public let submissions: [YukonReceipt]?
    public let leaderboard: YukonLeaderboard?
    public let content, fetchedAt: String?
    public let retryAfterSecs: UInt64?

    public init(
        kind: String,
        tracks: [YukonTrack]? = nil,
        submissions: [YukonReceipt]? = nil,
        leaderboard: YukonLeaderboard? = nil,
        content: String? = nil,
        fetchedAt: String? = nil,
        retryAfterSecs: UInt64? = nil
    ) {
        self.kind = kind
        self.tracks = tracks
        self.submissions = submissions
        self.leaderboard = leaderboard
        self.content = content
        self.fetchedAt = fetchedAt
        self.retryAfterSecs = retryAfterSecs
    }
}

@MainActor @Observable
public final class YukonStore {
    public enum Page: String, CaseIterable, Sendable {
        case challenges = "Challenges", runs = "Runs", submissions = "Submissions", settings = "Settings"
    }

    public enum ActiveOp: Equatable, Sendable {
        case idle, catalog(String), results(String), inspect(Bool), guidance(String)

        public var requestID: String? {
            switch self {
            case .catalog(let id), .results(let id), .guidance(let id): id
            default: nil
            }
        }

        public var label: String? {
            switch self {
            case .idle: nil
            case .catalog: "Reading challenges…"
            case .results: "Reading results…"
            case .inspect(let rev): rev ? "Rechecking files for review…" : "Inspecting local files…"
            case .guidance: "Downloading and verifying Regents guidance (6,946 bytes)…"
            }
        }
    }

    public struct TransportPolicy: Equatable, Sendable {
        public let visible: Bool
        public let securityProfile: String
        public let offline, viaTor: Bool
        public let torProxy: String?

        public init(visible: Bool, securityProfile: String, offline: Bool, viaTor: Bool, torProxy: String?) {
            self.visible = visible
            self.securityProfile = securityProfile
            self.offline = offline
            self.viaTor = viaTor
            self.torProxy = torProxy
        }

        public var isOnline: Bool { visible && !offline && securityProfile == "privateCloud" && (!viaTor || torProxy != nil) }
        public var needsTor: Bool { visible && blockedMessage == nil && viaTor && torProxy == nil }
        public var blockedMessage: String? {
            guard visible else { return nil }
            if offline { return "Offline Session is on. Yukon reads are paused." }
            return securityProfile == "privateCloud" ? nil : "Public Yukon reads require All modes in Settings → General → Connections."
        }
    }

    public typealias ReadHandler = @Sendable (_ request: [String: String], _ policy: TransportPolicy) async throws -> YukonFFIReply
    public typealias CancelHandler = @Sendable (_ requestID: String) -> Void
    public typealias WriteStateHandler = @Sendable (_ data: Data, _ file: URL) throws -> Void
    public typealias WriteSkillHandler = @Sendable (_ content: String) throws -> [URL]

    public var page = Page.challenges {
        didSet {
            guard page != oldValue else { return }
            confirmingClear = false
            if case .catalog = activeOp, oldValue == .challenges {
                cancel(notice: "Challenge read stopped when switching sections.")
            } else if case .results = activeOp, oldValue == .submissions {
                cancel(notice: "Results read stopped when switching sections.")
            }
        }
    }
    public var query = "" { didSet { catalogLimit = 50 } }
    public var crypto = false { didSet { catalogLimit = 50 } }
    public var status = "All" { didSet { catalogLimit = 50 } }
    public var host: YukonTrack.Host? { didSet { catalogLimit = 50 } }
    public var catalogLimit = 50
    public var resultQuery = "" { didSet { limit = 30 } }
    public var limit = 30
    public var confirmingClear = false
    public var pickingFolder = false
    public var notice: String?

    public private(set) var cache = YukonCacheFile()
    public private(set) var cacheNeedsSave = false
    public private(set) var retryAfter: Date?
    public private(set) var activeOp: ActiveOp = .idle
    private var pendingReceipts: [UUID: YukonPinnedReceipt] = [:]
    private var task: Task<Void, Never>?
    private var opToken: UInt64 = 0
    private var restored = false
    private var transport = TransportPolicy(visible: false, securityProfile: "localOnly", offline: true, viaTor: true, torProxy: nil)
    private let directory: URL
    private let now: @Sendable () -> Date
    private let invokeRead: ReadHandler
    private let invokeCancel: CancelHandler
    private let writeState: WriteStateHandler
    private let writeSkill: WriteSkillHandler
    private var stateFile: URL { directory.appending(path: "state.json") }

    public var hasUnsavedChanges: Bool { cacheNeedsSave || !pendingReceipts.isEmpty }
    public var selectedInCatalog: Bool { cache.selected.map { sel in cache.tracks.contains { $0.id == sel.id } } ?? false }
    public var trackState: YukonTrackState { cache.selected.flatMap { cache.byTrack[$0.id] } ?? YukonTrackState() }
    public var unsavedReceipt: YukonReceipt? { cache.selected.flatMap { pendingReceipts[$0.id]?.receipt } }
    public var isBusy: Bool { activeOp != .idle }
    public var canInspect: Bool { cache.selected?.canInspect == true && selectedInCatalog }

    public var savedReceiptChanged: Bool {
        guard let saved = trackState.savedReceipt?.receipt,
              let row = trackState.history?.submissions.first(where: { $0.id == saved.id }) else { return false }
        return row != saved
    }

    public var leaderboardStatus: (leaders: [YukonReceipt], reason: String?) {
        guard let track = cache.selected, let history = trackState.history else { return ([], nil) }
        let board = history.leaderboard
        if board.evalKey != track.evalKey { return ([], "Track evaluation changed. Refresh results to update rankings.") }
        if let reason = board.unrankedReason { return ([], reason) }
        let byID = Dictionary(history.submissions.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return (board.leaderIds.compactMap { byID[$0] }, nil)
    }

    public init(
        directory: URL = Places.support.appending(path: "Yukon/v1"),
        now: @escaping @Sendable () -> Date = { .now },
        invokeRead: ReadHandler? = nil,
        invokeCancel: CancelHandler? = nil,
        writeState: WriteStateHandler? = nil,
        writeSkill: WriteSkillHandler? = nil
    ) {
        self.directory = directory
        self.now = now
        self.invokeRead = invokeRead ?? Self.defaultRead
        self.invokeCancel = invokeCancel ?? Self.defaultCancel
        self.writeState = writeState ?? { try Places.writeOwnerOnlyAtomically($0, to: $1) }
        self.writeSkill = writeSkill ?? { try YukonRunner.writeSkill($0) }
    }

    public func isRateLimited(at date: Date? = nil) -> Bool {
        retryAfter.map { $0 > (date ?? now()) } ?? false
    }

    public func scheduleDates(at date: Date? = nil) -> [Date] {
        let base = date ?? now()
        var future = Set<Date>()
        for candidate in [
            retryAfter,
            cache.catalogDate?.addingTimeInterval(300),
            trackState.resultsDate?.addingTimeInterval(300),
            cache.selected?.deadline,
        ].compactMap({ $0 }) where candidate > base {
            future.insert(candidate)
        }
        for track in cache.tracks {
            if let deadline = track.deadline, deadline > base {
                future.insert(deadline)
            }
        }
        return [base] + future.sorted().prefix(256)
    }

    public func matchingTracks(at date: Date) -> [YukonTrack] {
        cache.tracks.filter {
            (!crypto || $0.crypto) && (status == "All" || status == $0.state(at: date))
                && (host == nil || host == $0.host) && $0.matches(query)
        }
    }

    public func connect(_ policy: TransportPolicy) {
        if transport != policy {
            transport = policy
            confirmingClear = false
            cancelNetwork(notice: policy.visible ? "Read paused because connection settings changed." : "Read stopped because Work closed.")
        }
        guard !restored else { return }
        restored = true
        var readIssue = false
        do {
            cache = try JSONDecoder().decode(YukonCacheFile.self, from: Data(contentsOf: stateFile))
        } catch CocoaError.fileReadNoSuchFile {
            cache = YukonCacheFile()
        } catch {
            readIssue = true
            notice = "Saved Yukon data couldn’t be read. Refresh to recover it from Yukon."
        }
        if let sel = cache.selected, let updated = cache.tracks.first(where: { $0.id == sel.id }) {
            cache.selected = updated
        }
        if !readIssue, cache.catalogDate == nil, policy.isOnline, !isRateLimited() {
            refresh()
        }
    }

    public func disconnect() {
        connect(.init(visible: false, securityProfile: transport.securityProfile, offline: transport.offline, viaTor: transport.viaTor, torProxy: transport.torProxy))
    }

    public func clearExpiredRetry(at date: Date) {
        if let until = retryAfter, until <= date { retryAfter = nil }
    }

    public func resetCatalogFilters() {
        query = ""
        crypto = false
        status = "All"
        host = nil
    }

    public func cancel(notice message: String = "Cancelled. Previous results are unchanged.") {
        guard activeOp != .idle else { return }
        if let reqID = activeOp.requestID {
            invokeCancel(reqID)
        }
        opToken &+= 1
        task?.cancel()
        task = nil
        activeOp = .idle
        notice = message
    }

    public func waitForIdle() async {
        while let current = task {
            await current.value
        }
    }

    private func cancelNetwork(notice message: String) {
        if activeOp.requestID != nil { cancel(notice: message) }
    }

    public func select(_ track: YukonTrack) {
        let changingTrack = track.id != cache.selected?.id
        let stoppedOp = changingTrack ? (activeOp != .idle) : (activeOp.requestID != nil)
        if stoppedOp { cancel(notice: "Previous operation stopped when changing tracks.") }
        confirmingClear = false
        if !stoppedOp { notice = nil }
        if changingTrack {
            resultQuery = ""
            if let existing = cache.byTrack[track.id], !existing.candidates.allSatisfy({ $0.matches(arm: track.isArmPilot) }) {
                cache.byTrack[track.id]?.candidates = []
                notice = "Saved inspection doesn’t match this track. Inspect the checkout again."
            }
        }
        cache.selected = track
        persistCache()
    }

    public func pin(_ receipt: YukonReceipt) {
        guard let id = cache.selected?.id, receipt.benchmarkId == id, trackState.history?.submissions.contains(receipt) == true else {
            notice = "This result changed. Choose it again in the current history."
            return
        }
        let timestamp = now()
        let pinned = YukonPinnedReceipt(receipt: receipt, savedAt: timestamp, lastSeenAt: trackState.resultsDate ?? timestamp)
        let previous = cache.byTrack[id]?.savedReceipt
        cache.byTrack[id, default: .init()].savedReceipt = pinned
        if persistCache() {
            pendingReceipts[id] = nil
        } else {
            // Keep previous persisted receipt intact until storage write succeeds.
            cache.byTrack[id]?.savedReceipt = previous
            pendingReceipts[id] = pinned
        }
    }

    public func retrySave() {
        let snapshot = pendingReceipts
        var previous: [UUID: YukonPinnedReceipt?] = [:]
        var staleCount = 0
        for (id, pending) in snapshot {
            if cache.byTrack[id]?.history?.submissions.contains(pending.receipt) == true {
                previous[id] = cache.byTrack[id]?.savedReceipt
                cache.byTrack[id, default: .init()].savedReceipt = pending
            } else {
                pendingReceipts[id] = nil
                staleCount += 1
            }
        }
        if staleCount > 0 {
            notice = "An unsaved receipt changed or disappeared. Review the latest history."
        }
        if persistCache() {
            for id in previous.keys {
                pendingReceipts[id] = nil
            }
        } else {
            for (id, prev) in previous {
                cache.byTrack[id]?.savedReceipt = prev
            }
        }
    }

    public func inspect(_ root: URL, for track: YukonTrack, reviewing: YukonCandidate? = nil) {
        guard activeOp == .idle, track.id == cache.selected?.id, canInspect else { return }
        if let reviewing, reviewing != trackState.candidates.first { return }
        startOp(.inspect(reviewing != nil)) { token in
            do {
                var cand = try await YukonCandidate.inspect(root, arm: track.isArmPilot)
                guard self.isCurrent(token), self.cache.selected?.id == track.id else { return }
                var list = self.cache.byTrack[track.id]?.candidates ?? []
                if let prev = list.first, prev.files == cand.files {
                    cand.reviewedAt = reviewing == nil ? prev.reviewedAt : cand.date
                    list[0] = cand
                } else {
                    if reviewing != nil || list.first?.reviewedAt != nil {
                        self.notice = "Files changed. Review the new inventory before marking it reviewed."
                    }
                    list = [cand] + list.prefix(1)
                }
                self.cache.byTrack[track.id, default: .init()].candidates = list
                self.persistCache()
            } catch {
                guard self.isCurrent(token) else { return }
                self.notice = "Inspection failed. Choose the supported benchmark.json and solution folder. Links, environment files, nested Git metadata and folders over 16 MiB or 4,096 entries aren’t supported. Previous inspections remain historical."
            }
        }
    }

    public func withdrawReview() {
        guard activeOp == .idle, let id = cache.selected?.id, cache.byTrack[id]?.candidates.first?.reviewedAt != nil else { return }
        cache.byTrack[id]?.candidates[0].reviewedAt = nil
        persistCache()
    }

    public func installGuidance() {
        fetchFFI(request: ["op": "guidance"], makeOp: ActiveOp.guidance) { reply in
            guard reply.kind == "guidance", let content = reply.content else { return }
            do {
                _ = try self.writeSkill(content)
                self.notice = "Regents guidance verified and installed."
            } catch {
                self.notice = "Couldn’t write guidance. Check folder permissions and retry."
            }
        }
    }

    public func refresh(results: Bool = false) {
        let track = results ? cache.selected : nil
        if results && !selectedInCatalog { return }
        var req: [String: String] = ["op": track == nil ? "catalog" : "history"]
        if let track {
            req["trackId"] = track.id.uuidString.lowercased()
            req["evalKey"] = track.evalKey
        }
        fetchFFI(request: req, makeOp: track == nil ? ActiveOp.catalog : ActiveOp.results) { reply in
            let fetched = reply.fetchedAt.flatMap(yukonDate) ?? self.now()
            if let track, reply.kind == "history", let rows = reply.submissions, let board = reply.leaderboard, self.cache.selected?.id == track.id {
                let next = YukonHistory(submissions: rows, leaderboard: board)
                self.cache.byTrack[track.id, default: .init()].history = next
                self.cache.byTrack[track.id, default: .init()].resultsDate = fetched
                self.reconcilePinnedReceipt(afterRefresh: next, fetchedAt: fetched, trackID: track.id)
                self.persistCache()
            } else if track == nil, reply.kind == "catalog", let nextTracks = reply.tracks {
                self.cache.tracks = nextTracks
                self.cache.catalogDate = fetched
                if let current = nextTracks.first(where: { $0.id == self.cache.selected?.id }) {
                    self.cache.selected = current
                }
                self.persistCache()
            }
        }
    }

    private func fetchFFI(
        request: [String: String],
        makeOp: (String) -> ActiveOp,
        onReply: @escaping @MainActor (YukonFFIReply) -> Void
    ) {
        let current = now()
        guard transport.isOnline, activeOp == .idle, !isRateLimited(at: current) else { return }
        retryAfter = nil
        let reqID = "yukon-\(UUID().uuidString.lowercased())"
        var payload = request
        payload["requestId"] = reqID
        let activeTransport = transport
        let reader = invokeRead
        startOp(makeOp(reqID)) { token in
            do {
                let reply = try await reader(payload, activeTransport)
                guard self.isCurrent(token) else { return }
                if reply.kind == "cancelled" { return }
                if reply.kind == "rateLimited" {
                    let until = self.now().addingTimeInterval(Double(min(max(reply.retryAfterSecs ?? 60, 1), 3600)))
                    self.retryAfter = until
                    self.notice = "Yukon paused requests. Retry after \(until.formatted(date: .omitted, time: .standard))."
                    return
                }
                onReply(reply)
            } catch let err as CloakFFIError where err.code.hasPrefix("yukon_") {
                guard self.isCurrent(token) else { return }
                self.notice = err.message
            } catch {
                guard self.isCurrent(token) else { return }
                self.notice = "Couldn’t reach Yukon. Check your connection and retry."
            }
        }
    }

    private func isCurrent(_ token: UInt64) -> Bool {
        opToken == token && !Task.isCancelled
    }

    private func startOp(_ op: ActiveOp, work: @escaping @MainActor (UInt64) async -> Void) {
        confirmingClear = false
        notice = nil
        opToken &+= 1
        let myToken = opToken
        activeOp = op
        task = Task {
            defer {
                if self.opToken == myToken {
                    self.activeOp = .idle
                    self.task = nil
                }
            }
            await work(myToken)
        }
    }

    private func reconcilePinnedReceipt(afterRefresh nextHistory: YukonHistory, fetchedAt: Date, trackID: UUID) {
        if let pending = pendingReceipts[trackID], !nextHistory.submissions.contains(pending.receipt) {
            pendingReceipts[trackID] = nil
            notice = "The unsaved receipt changed or disappeared. Review the latest history."
        }
        guard var pinned = cache.byTrack[trackID]?.savedReceipt else { return }
        if let match = nextHistory.submissions.first(where: { $0.id == pinned.receipt.id }) {
            pinned.missingSince = nil
            // Preserve the user's saved copy until they explicitly replace it;
            // only advance lastSeenAt when the returned version matches verbatim.
            if match == pinned.receipt {
                pinned.lastSeenAt = fetchedAt
            }
            cache.byTrack[trackID]?.savedReceipt = pinned
        } else if pinned.missingSince == nil {
            pinned.missingSince = fetchedAt
            cache.byTrack[trackID]?.savedReceipt = pinned
        }
    }

    public func clearSavedData() {
        guard activeOp == .idle else { return }
        confirmingClear = false
        if FileManager.default.fileExists(atPath: directory.path) {
            do { try FileManager.default.removeItem(at: directory) }
            catch {
                notice = "Couldn’t clear saved Yukon data. Check folder permissions and retry."
                return
            }
        }
        cache = YukonCacheFile()
        pendingReceipts = [:]
        cacheNeedsSave = false
        retryAfter = nil
        resetCatalogFilters()
        resultQuery = ""
        notice = "Saved Yukon data cleared from this Mac."
    }

    @discardableResult
    private func persistCache() -> Bool {
        do {
            try writeState(JSONEncoder().encode(cache), stateFile)
            cacheNeedsSave = false
            return true
        } catch {
            cacheNeedsSave = true
            return false
        }
    }

    nonisolated private static func defaultRead(_ request: [String: String], _ policy: TransportPolicy) async throws -> YukonFFIReply {
        struct Call: Encodable, Sendable {
            let securityProfile: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy: String?
            let request: [String: String]
        }
        let call = Call(
            securityProfile: policy.securityProfile,
            offlineSessionEnforced: policy.offline,
            viaTor: policy.viaTor,
            torSocksProxy: policy.torProxy,
            request: request
        )
        return try await CloakFFI.invokeDetached("yukon.read", params: call)
    }

    nonisolated private static func defaultCancel(_ reqID: String) {
        struct Cancel: Encodable, Sendable { let requestId: String }
        let params = Cancel(requestId: reqID)
        Task.detached(priority: .userInitiated) {
            _ = try? CloakFFI.invoke("yukon.cancel", params: params) as YukonFFIReply
        }
    }
}
