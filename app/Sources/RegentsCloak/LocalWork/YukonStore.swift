import CloakChat
import CloakControl
import CloakFFI
import Foundation
import Observation

struct YukonTrackState: Codable, Sendable {
    var candidates: [YukonCandidate] = []
    var history: YukonHistory?
    var resultsDate: Date?
    var savedReceipt: YukonPinnedReceipt?
}

struct YukonCacheFile: Codable, Sendable {
    var tracks: [YukonTrack] = []
    var catalogDate: Date?
    var selected: YukonTrack?
    var byTrack: [UUID: YukonTrackState] = [:]
}

private struct YukonFFIReply: Decodable, Sendable {
    let kind: String
    let tracks: [YukonTrack]?
    let submissions: [YukonReceipt]?
    let leaderboard: YukonLeaderboard?
    let content, fetchedAt: String?
    let retryAfterSecs: UInt64?
}

@MainActor @Observable
final class YukonStore {
    enum Page: String, CaseIterable {
        case challenges = "Challenges", runs = "Runs", submissions = "Submissions", settings = "Settings"
    }

    enum ActiveOp: Equatable {
        case idle, catalog(String), results(String), inspect(Bool), guidance(String)

        var requestID: String? {
            switch self {
            case .catalog(let id), .results(let id), .guidance(let id): id
            default: nil
            }
        }

        var label: String? {
            switch self {
            case .idle: nil
            case .catalog: "Reading challenges…"
            case .results: "Reading results…"
            case .inspect(let rev): rev ? "Rechecking files for review…" : "Inspecting local files…"
            case .guidance: "Downloading and verifying Regents guidance (6,946 bytes)…"
            }
        }
    }

    struct TransportPolicy: Equatable, Sendable {
        let visible: Bool
        let securityProfile: String
        let offline, viaTor: Bool
        let torProxy: String?

        var isOnline: Bool { visible && !offline && securityProfile == "privateCloud" && (!viaTor || torProxy != nil) }
        var needsTor: Bool { visible && blockedMessage == nil && viaTor && torProxy == nil }
        var blockedMessage: String? {
            guard visible else { return nil }
            if offline { return "Offline Session is on. Yukon reads are paused." }
            return securityProfile == "privateCloud" ? nil : "Public Yukon reads require All modes in Settings → General → Connections."
        }
    }

    var page = Page.challenges {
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
    var query = "" { didSet { catalogLimit = 50 } }
    var crypto = false { didSet { catalogLimit = 50 } }
    var status = "All" { didSet { catalogLimit = 50 } }
    var host: YukonTrack.Host? { didSet { catalogLimit = 50 } }
    var catalogLimit = 50
    var resultQuery = "" { didSet { limit = 30 } }
    var limit = 30
    var confirmingClear = false
    var pickingFolder = false
    var notice: String?

    private(set) var cache = YukonCacheFile()
    private(set) var cacheNeedsSave = false
    private(set) var retryAfter: Date?
    private(set) var activeOp: ActiveOp = .idle
    private var pendingReceipts: [UUID: YukonPinnedReceipt] = [:]
    private var task: Task<Void, Never>?
    private var opToken: UInt64 = 0
    private var restored = false
    private var transport = TransportPolicy(visible: false, securityProfile: "localOnly", offline: true, viaTor: true, torProxy: nil)
    private let directory: URL
    private var stateFile: URL { directory.appending(path: "state.json") }

    var selectedInCatalog: Bool { cache.selected.map { sel in cache.tracks.contains { $0.id == sel.id } } ?? false }
    var trackState: YukonTrackState { cache.selected.flatMap { cache.byTrack[$0.id] } ?? YukonTrackState() }
    var unsavedReceipt: YukonReceipt? { cache.selected.flatMap { pendingReceipts[$0.id]?.receipt } }
    var isBusy: Bool { activeOp != .idle }
    var canInspect: Bool { cache.selected?.canInspect == true && selectedInCatalog }

    var leaderboardStatus: (leaders: [YukonReceipt], reason: String?) {
        guard let track = cache.selected, let history = trackState.history else { return ([], nil) }
        let board = history.leaderboard
        if board.evalKey != track.evalKey { return ([], "Track evaluation changed. Refresh results to update rankings.") }
        if let reason = board.unrankedReason { return ([], reason) }
        let byID = Dictionary(history.submissions.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return (board.leaderIds.compactMap { byID[$0] }, nil)
    }

    init(directory: URL = Places.support.appending(path: "Yukon/v1")) {
        self.directory = directory
    }

    func connect(_ policy: TransportPolicy) {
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
        if !readIssue, cache.catalogDate == nil, policy.isOnline, retryAfter.map({ $0 <= .now }) ?? true {
            refresh()
        }
    }

    func disconnect() {
        connect(.init(visible: false, securityProfile: transport.securityProfile, offline: transport.offline, viaTor: transport.viaTor, torProxy: transport.torProxy))
    }

    func clearExpiredRetry(at now: Date) {
        if let until = retryAfter, until <= now { retryAfter = nil }
    }

    func resetCatalogFilters() {
        query = ""
        crypto = false
        status = "All"
        host = nil
    }

    func cancel(notice message: String = "Cancelled. Previous results are unchanged.") {
        guard activeOp != .idle else { return }
        if let reqID = activeOp.requestID {
            struct Cancel: Encodable, Sendable { let requestId: String }
            let params = Cancel(requestId: reqID)
            Task.detached(priority: .userInitiated) {
                _ = try? CloakFFI.invoke("yukon.cancel", params: params) as YukonFFIReply
            }
        }
        opToken &+= 1
        task?.cancel()
        task = nil
        activeOp = .idle
        notice = message
    }

    private func cancelNetwork(notice message: String) {
        if activeOp.requestID != nil { cancel(notice: message) }
    }

    func select(_ track: YukonTrack) {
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

    func pin(_ receipt: YukonReceipt) {
        guard let id = cache.selected?.id, receipt.benchmarkId == id, trackState.history?.submissions.contains(receipt) == true else {
            notice = "This result changed. Choose it again in the current history."
            return
        }
        let pinned = YukonPinnedReceipt(receipt: receipt, savedAt: .now, lastSeenAt: trackState.resultsDate ?? .now)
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

    func retrySave() {
        if let id = cache.selected?.id, let pending = pendingReceipts[id] {
            pin(pending.receipt)
        } else {
            persistCache()
        }
    }

    func inspect(_ root: URL, for track: YukonTrack, reviewing: YukonCandidate? = nil) {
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

    func withdrawReview() {
        guard activeOp == .idle, let id = cache.selected?.id, cache.byTrack[id]?.candidates.first?.reviewedAt != nil else { return }
        cache.byTrack[id]?.candidates[0].reviewedAt = nil
        persistCache()
    }

    func installGuidance() {
        fetchFFI(request: ["op": "guidance"], makeOp: ActiveOp.guidance) { reply in
            guard reply.kind == "guidance", let content = reply.content else { return }
            do {
                _ = try YukonRunner.writeSkill(content)
                self.notice = "Regents guidance verified and installed."
            } catch {
                self.notice = "Couldn’t write guidance. Check folder permissions and retry."
            }
        }
    }

    func refresh(results: Bool = false) {
        guard transport.isOnline, activeOp == .idle, retryAfter.map({ $0 <= .now }) ?? true else { return }
        let track = results ? cache.selected : nil
        if results && !selectedInCatalog { return }
        var req: [String: String] = ["op": track == nil ? "catalog" : "history"]
        if let track {
            req["trackId"] = track.id.uuidString.lowercased()
            req["evalKey"] = track.evalKey
        }
        retryAfter = nil
        fetchFFI(request: req, makeOp: track == nil ? ActiveOp.catalog : ActiveOp.results) { reply in
            let fetched = reply.fetchedAt.flatMap(yukonDate) ?? .now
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
        guard transport.isOnline, activeOp == .idle else { return }
        struct Call: Encodable, Sendable {
            let securityProfile: String
            let offlineSessionEnforced, viaTor: Bool
            let torSocksProxy: String?
            let request: [String: String]
        }
        let reqID = "yukon-\(UUID().uuidString.lowercased())"
        var payload = request
        payload["requestId"] = reqID
        let call = Call(
            securityProfile: transport.securityProfile,
            offlineSessionEnforced: transport.offline,
            viaTor: transport.viaTor,
            torSocksProxy: transport.torProxy,
            request: payload
        )
        startOp(makeOp(reqID)) { token in
            do {
                let reply: YukonFFIReply = try await CloakFFI.invokeDetached("yukon.read", params: call)
                guard self.isCurrent(token) else { return }
                if reply.kind == "cancelled" { return }
                if reply.kind == "rateLimited" {
                    let until = Date.now.addingTimeInterval(Double(min(max(reply.retryAfterSecs ?? 60, 1), 3600)))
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
        guard pendingReceipts[trackID] == nil, var pinned = cache.byTrack[trackID]?.savedReceipt else { return }
        if let match = nextHistory.submissions.first(where: { $0.id == pinned.receipt.id }) {
            cache.byTrack[trackID]?.savedReceipt = YukonPinnedReceipt(receipt: match, savedAt: pinned.savedAt, lastSeenAt: fetchedAt)
        } else if pinned.missingSince == nil {
            pinned.missingSince = fetchedAt
            cache.byTrack[trackID]?.savedReceipt = pinned
        }
    }

    func clearSavedData() {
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
            try Places.writeOwnerOnlyAtomically(JSONEncoder().encode(cache), to: stateFile)
            cacheNeedsSave = false
            return true
        } catch {
            cacheNeedsSave = true
            return false
        }
    }
}
