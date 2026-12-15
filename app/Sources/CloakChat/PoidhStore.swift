import CloakControl
import CloakFFI
import Foundation
import Observation

public enum PoidhRead: Hashable, Sendable {
    case recent
    case detail(PoidhID)

    public var url: URL {
        switch self {
        case .recent: URL(string: "https://poidh.xyz/bounties/data?limit=100")!
        case .detail(let id): id.url.appending(path: "data")
        }
    }

    public var label: String {
        switch self { case .recent: "Recent bounties"; case .detail(let id): id.label }
    }

    public enum Response: Sendable {
        case recent(PoidhPage)
        case detail(PoidhBounty)
    }

    @concurrent public func fetch(using session: URLSession) async throws -> Response {
        try Task.checkCancellation()
        var request = URLRequest(url: url, timeoutInterval: 12)
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let isDetail: Bool = if case .detail = self { true } else { false }
        let data: Data
        do {
            let (raw, _) = try await session.cloakBoundedData(for: request, maxBytes: 2_000_000) { http in
                if isDetail && http.statusCode == 404 { throw PoidhError.missing }
                guard http.statusCode == 200 else { throw PoidhError.unavailable }
                guard http.mimeType == "application/json" else { throw PoidhError.invalid }
            }
            data = raw
        } catch let urlErr as URLError where urlErr.code == .dataLengthExceedsMaximum {
            throw PoidhError.oversized
        } catch let urlErr as URLError where urlErr.code == .badServerResponse {
            throw PoidhError.unavailable
        }
        try Task.checkCancellation()
        let decoder = JSONDecoder()
        switch self {
        case .recent:
            return .recent(try decoder.decode(PoidhPage.self, from: data))
        case .detail(let id):
            let row = try decoder.decode(PoidhBounty.Record.self, from: data)
            return .detail(try PoidhBounty(row, expected: id))
        }
    }
}

public struct PoidhPage: Decodable, Sendable {
    public var rows: [PoidhBounty] = []
    public let received: Date
    private var historical = 0, unsupported = 0, invalid = 0
    public var exclusions: String {
        [historical > 0 ? "\(historical.formatted()) Degen or v2" : nil,
         unsupported > 0 ? "\(unsupported.formatted()) on other networks" : nil,
         invalid > 0 ? "\(invalid.formatted()) inconsistent or incomplete" : nil]
            .compactMap { $0 }.joined(separator: " · ")
    }

    public init(received: Date = .now) { self.received = received }

    private enum CodingKeys: CodingKey { case items, url }
    public init(from decoder: Decoder) throws {
        self.received = .now
        var items = try decoder.container(keyedBy: CodingKeys.self).nestedUnkeyedContainer(forKey: .items)
        var seen = Set<PoidhID>()
        // One bad record must not hide its neighbors. Discard both copies of a duplicate.
        while !items.isAtEnd {
            let item = try items.superDecoder()
            do {
                let fields = try item.container(keyedBy: CodingKeys.self)
                let id = try PoidhID(link: fields.decode(String.self, forKey: .url))
                if seen.insert(id).inserted {
                    rows.append(try PoidhBounty(PoidhBounty.Record(from: item)))
                } else {
                    if let i = rows.firstIndex(where: { $0.id == id }) { rows.remove(at: i); invalid += 1 }
                    invalid += 1
                }
            } catch PoidhError.retired, PoidhError.legacy { historical += 1 }
            catch PoidhError.network { unsupported += 1 }
            catch { invalid += 1 }
        }
    }
}

public struct PoidhPendingRead: Hashable, Sendable {
    public let id = UUID()
    public let read: PoidhRead

    public init(read: PoidhRead) { self.read = read }
}

/// Owned by the app's main selection. No card, source file or window is retained here.
@MainActor @Observable
public final class PoidhSaveSession {
    public enum State { case preparing, saving, finished(String) }
    public typealias Notice = (projectID: UUID?, bounty: PoidhID, destination: String, state: State)
    private var active: Notice?
    private var last: Notice?
    private var token: UUID?

    public init() {}
    public var busy: Bool { active != nil }

    public func notice(for projectID: UUID?) -> Notice? {
        guard let notice = active ?? last, notice.projectID == projectID else { return nil }
        return notice
    }

    public func dismiss(for projectID: UUID?) {
        if !busy, last?.projectID == projectID { last = nil }
    }

    fileprivate func prepare(_ id: UUID, projectID: UUID?, bounty: PoidhID, destination: String) {
        token = id
        active = (projectID, bounty, destination, .preparing)
    }

    fileprivate func cancelPreparation(_ id: UUID) {
        if case .preparing = active?.state { finish(id, "Save cancelled before writing.") }
    }

    fileprivate func writing(_ id: UUID) {
        if token == id { active?.state = .saving }
    }

    fileprivate func finish(_ id: UUID, _ message: String, path: String? = nil) {
        guard token == id, var notice = active else { return }
        if let path { notice.destination = path }
        notice.state = .finished(message)
        last = notice
        active = nil
        token = nil
    }
}

@MainActor @Observable
public final class PoidhStore {
    public private(set) var page: PoidhPage?
    public var failure: (read: PoidhRead, reason: PoidhError)?
    public private(set) var pending: PoidhPendingRead?
    public var request: PoidhRead? { pending?.read }
    public var query = "" {
        didSet {
            if query.count > 512 { query = String(query.prefix(512)) }
            if query != oldValue { failure = nil }
        }
    }
    public var network: PoidhID.Network? { didSet { if network != oldValue { failure = nil } } }
    // A cached feed omits issuer corrections and can lag behind a cancellation.
    // Only an explicit detail read replaces an individual snapshot.
    private var details: [PoidhID: Result<PoidhBounty, PoidhError>] = [:]
    private var connection: WorkReadConnection = .hidden
    private var activeSession: URLSession?
    public private(set) var removedPin: PoidhID?
    public var pin: PoidhID? { didSet { removedPin = nil } }
    public var focus: PoidhID? { didSet { if focus != nil { removedPin = nil } } }
    public private(set) var verifications: [PoidhID: PoidhChainVerificationDTO] = [:]
    public private(set) var verifyingIDs: Set<PoidhID> = []
    public var verificationErrors: [PoidhID: String] = [:]
    public private(set) var withdrawalCheck: PoidhPendingWithdrawalDTO?
    public private(set) var checkingWithdrawal = false
    public var withdrawalError: String?
    public private(set) var proofReview: (report: PoidhProofFileReportDTO, sourcePath: String)?
    public private(set) var proofBountyID: PoidhID?
    public let saves: PoidhSaveSession
    public var proofProjectID: UUID? {
        didSet { if proofProjectID != oldValue { clearProof() } }
    }
    public var savingProof: Bool { saves.busy }
    public var checkingProof: Bool { proofToken != nil || savingProof }
    public var proofError: String?
    private var verifyTokens: [PoidhID: UUID] = [:]
    private var withdrawalToken: UUID?
    private var proofToken: UUID?
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @ObservationIgnored private var isBreakUIFixture = false
    public func applyBreakUIFixture(
        page: PoidhPage?, pin: PoidhID?, focus: PoidhID?,
        withdrawalError: String?, proofError: String?
    ) {
        isBreakUIFixture = true
        self.page = page; self.pin = pin; self.focus = focus
        self.withdrawalError = withdrawalError; self.proofError = proofError
    }
    #endif

    public init(saves: PoidhSaveSession = .init()) { self.saves = saves }

    public func start(_ read: PoidhRead) {
        removedPin = nil
        pending = PoidhPendingRead(read: read)
    }

    public func cancel() { pending = nil }

    public func connect(_ next: WorkReadConnection) {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        guard connection != next else { return }
        connection = next
        pending = nil
        if next == .hidden { clearProof() }
        if !next.canRead {
            verifyTokens.removeAll()
            verifyingIDs.removeAll()
            withdrawalToken = nil
            checkingWithdrawal = false
        }
        activeSession?.invalidateAndCancel()
        activeSession = next.session(.ephemeral)
    }

    public var search: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var isLink: Bool { search.contains("://") || search.lowercased().hasPrefix("poidh.xyz/") }
    public var lookup: Result<PoidhID, PoidhError> {
        do { return .success(try PoidhID(link: search)) }
        catch { return .failure(error) }
    }
    public var results: [PoidhBounty] {
        let text = search
        return page?.rows.filter { (network == nil || $0.id.network == network) && $0.matches(text) } ?? []
    }
    public var pinned: PoidhBounty? { page?.rows.first { $0.id == pin } }
    public var pinHiddenByFilter: Bool {
        guard let pin, pinned != nil else { return false }
        return !results.contains { $0.id == pin }
    }
    public var review: [PoidhBounty] {
        guard let current = page?.rows.first(where: { $0.id == focus }) else { return [] }
        if let pinned, pinned.id != current.id { return [pinned, current] }
        return [current]
    }

    private func invalidateChecks(for id: PoidhID) {
        verifyTokens[id] = nil
        verifyingIDs.remove(id)
        verifications[id] = nil
        verificationErrors[id] = nil
        if proofBountyID == id { clearProof() }
    }

    public func load(_ item: PoidhPendingRead, using session: URLSession? = nil) async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { pending = nil; return }
        #endif
        let read = item.read
        guard !Task.isCancelled, pending == item else { return }
        guard let resolved = session ?? activeSession else { pending = nil; return }
        do {
            let response = try await read.fetch(using: resolved)
            guard !Task.isCancelled, pending == item else { return }
            failure = nil
            removedPin = nil
            switch response {
            case .recent(var recent):
                for index in recent.rows.indices {
                    let id = recent.rows[index].id
                    switch details[id] {
                    case .success(let snapshot): recent.rows[index] = snapshot
                    case .failure: recent.rows[index].detailUnavailable = true
                    case nil: break
                    }
                }
                for row in page?.rows ?? [] { invalidateChecks(for: row.id) }
                page = recent
                if let current = focus, !recent.rows.contains(where: { $0.id == current }) { focus = nil }
            case .detail(let bounty):
                details[bounty.id] = .success(bounty)
                invalidateChecks(for: bounty.id)
                if page == nil { page = PoidhPage() }
                if let index = page?.rows.firstIndex(where: { $0.id == bounty.id }) {
                    page?.rows[index] = bounty
                } else {
                    page?.rows.insert(bounty, at: 0)
                }
                if focus == nil {
                    focus = bounty.id
                    if isLink { query = ""; network = nil }
                }
            }
            if let previous = pin, pinned == nil {
                pin = nil
                removedPin = previous
            }
        } catch {
            guard !(error is CancellationError), !Task.isCancelled, pending == item else { return }
            let reason = (error as? PoidhError) ?? (error is DecodingError ? .invalid : .unavailable)
            failure = (read, reason)
            if case .detail(let id) = read {
                invalidateChecks(for: id)
                if reason == .unavailable, let index = page?.rows.firstIndex(where: { $0.id == id }) {
                    page?.rows[index].detailUnavailable = true
                    if case .success(var cached) = details[id] {
                        cached.detailUnavailable = true
                        details[id] = .success(cached)
                    } else {
                        details[id] = .failure(.unavailable)
                    }
                } else {
                    details[id] = .failure(reason)
                    page?.rows.removeAll { $0.id == id }
                    if pin == id { pin = nil }
                    if focus == id { focus = nil }
                }
            }
        }
        if pending == item { pending = nil }
    }

    private static func ffiErrorMessage(_ error: Error) -> String {
        (error as? CloakFFIError)?.message ?? error.localizedDescription
    }

    private func isCurrent(_ bounty: PoidhBounty) -> Bool {
        review.contains { $0.id == bounty.id && $0.received == bounty.received && $0.detailUnavailable == bounty.detailUnavailable }
    }

    public func verifyOnChain(_ bounty: PoidhBounty, policy: PoidhPolicyContext) async {
        guard connection.canRead, isCurrent(bounty) else { return }
        let token = UUID()
        verifyTokens[bounty.id] = token
        verifyingIDs.insert(bounty.id)
        verifications[bounty.id] = nil
        verificationErrors[bounty.id] = nil
        struct VerifyParams: Encodable, Sendable {
            let url, securityProfile, expectedIssuer, expectedAmountWei, expectedStage: String
            let offlineSessionEnforced, preferTor: Bool
            let torSocksProxy: String?
        }
        let params = VerifyParams(
            url: bounty.id.url.absoluteString, securityProfile: policy.securityProfile.rawValue,
            expectedIssuer: bounty.issuer, expectedAmountWei: bounty.amountWei, expectedStage: bounty.stage.rawValue,
            offlineSessionEnforced: policy.offlineSessionEnforced, preferTor: policy.preferTor, torSocksProxy: policy.torSocksProxy
        )
        do {
            let result: PoidhChainVerificationDTO = try await CloakFFI.invokeDetached("poidh.verify_bounty", params: params)
            guard verifyTokens[bounty.id] == token else { return }
            verifications[bounty.id] = result
        } catch {
            guard verifyTokens[bounty.id] == token else { return }
            verifications[bounty.id] = nil
            verificationErrors[bounty.id] = Self.ffiErrorMessage(error)
        }
        if verifyTokens[bounty.id] == token { verifyingIDs.remove(bounty.id) }
    }

    public func checkPendingWithdrawals(network: PoidhID.Network, address: String, policy: PoidhPolicyContext) async {
        guard connection.canRead else { return }
        let token = UUID()
        withdrawalToken = token
        checkingWithdrawal = true
        withdrawalError = nil
        struct Params: Encodable, Sendable {
            let network, address, securityProfile: String
            let offlineSessionEnforced, preferTor: Bool
            let torSocksProxy: String?
        }
        let params = Params(
            network: network.slug, address: address.trimmingCharacters(in: .whitespacesAndNewlines),
            securityProfile: policy.securityProfile.rawValue, offlineSessionEnforced: policy.offlineSessionEnforced,
            preferTor: policy.preferTor, torSocksProxy: policy.torSocksProxy
        )
        do {
            let result: PoidhPendingWithdrawalDTO = try await CloakFFI.invokeDetached("poidh.pending_withdrawals", params: params)
            guard withdrawalToken == token else { return }
            withdrawalCheck = result
        } catch {
            guard withdrawalToken == token else { return }
            withdrawalCheck = nil
            withdrawalError = Self.ffiErrorMessage(error)
        }
        if withdrawalToken == token { checkingWithdrawal = false }
    }

    public func clearProof() {
        if let proofToken { saves.cancelPreparation(proofToken) }
        proofToken = nil
        proofReview = nil
        proofBountyID = nil
        proofError = nil
    }

    public func preflightProofFile(
        for bounty: PoidhBounty,
        projectID: UUID?,
        sourcePath: String,
        exportPath: String? = nil,
        policy: PoidhPolicyContext = .init()
    ) async {
        guard projectID == proofProjectID, !savingProof, !Task.isCancelled,
              connection != .hidden, isCurrent(bounty), !bounty.detailUnavailable else { return }
        let reviewedSha256 = proofReview?.report.originalSha256
        if exportPath != nil {
            guard proofBountyID == bounty.id, proofReview?.sourcePath == sourcePath, proofReview?.report.ready == true else { return }
        }
        clearProof()
        let token = UUID()
        if let exportPath { saves.prepare(token, projectID: projectID, bounty: bounty.id, destination: exportPath) }
        proofToken = token
        proofBountyID = bounty.id
        defer { if proofToken == token { proofToken = nil } }
        struct ProbeReq: Encodable, Sendable { let dataDir: String?; let sourcePath: String }
        struct ProbeRes: Decodable, Sendable { let text: String }
        struct Params: Encodable, Sendable {
            let dataDir, exportPath, reviewedSha256: String?
            let filePath: String
            let privateTerms: [String]
            let privateCorpus: [[String]]
        }
        let corpus: [[String]] = await Task.detached(priority: .userInitiated) {
            let probed = (try? CloakFFI.invoke("taskmarket.safe_staging_probe", params: ProbeReq(dataDir: policy.dataDir, sourcePath: sourcePath)) as ProbeRes)?.text ?? ""
            let mem = policy.useMemory ? LocalMemoryStore().load(syncHermes: policy.syncHermesMemory) : .init()
            return LocalFolderRAGIndex.shared.buildPrivateCorpus(
                probeText: String(probed.prefix(8_000)), userMarkdown: mem.user, memoryMarkdown: mem.memory,
                projectName: policy.projectName, projectNotes: policy.projectNotes, folders: policy.approvedFolders
            )
        }.value
        guard proofToken == token else { return }
        if Task.isCancelled { clearProof(); return }
        let params = Params(
            dataDir: policy.dataDir, exportPath: exportPath, reviewedSha256: exportPath == nil ? nil : reviewedSha256,
            filePath: sourcePath,
            privateTerms: policy.privateTerms, privateCorpus: corpus
        )
        let uncertain = "Save unconfirmed. Check the destination before trying again."
        if exportPath != nil { saves.writing(token) }
        do {
            let resp: PoidhProofPreflightResponseDTO = try await CloakFFI.invokeDetached("poidh.preflight_proof", params: params)
            if exportPath != nil {
                if let path = resp.fileReport?.exportedPath {
                    saves.finish(token, "Copy saved.", path: path)
                } else {
                    saves.finish(token, uncertain)
                    return
                }
            }
            guard proofToken == token, !Task.isCancelled else { return }
            guard let report = resp.fileReport else {
                proofError = "No file report returned. Check the file again."
                return
            }
            proofReview = (report, sourcePath)
        } catch {
            if exportPath != nil {
                if let error = error as? CloakFFIError, ["poidh_blocked", "unsafe_path", "poidh_oversized_file"].contains(error.code) {
                    saves.finish(token, "Copy not saved. \(error.message)")
                } else {
                    saves.finish(token, uncertain)
                }
            } else if proofToken == token, !Task.isCancelled {
                proofError = Self.ffiErrorMessage(error)
            }
        }
    }
}
