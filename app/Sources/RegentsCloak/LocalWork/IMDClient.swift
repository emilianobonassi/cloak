import Foundation

enum IMDReadError: Error {
    case changed, unreachable, missing, unsupported(Int), http(Int), limited(Date)
}

enum IMDPage: Sendable {
    case workers(IMDSwarm.Health, [IMDSwarm.Seat], Date)
    case wallet([IMDWallet.Seat])
    case worker(IMDSeat, IMDStanding?)
    case activity([IMDJob])
    case job(IMDJob, IMDResult?, IMDRecords?)
    case goal(IMDGoal)

    var observed: Date? {
        switch self {
        case .workers(_, _, let date): date
        case .worker(_, let status): status.flatMap { imdDate($0.at) }
        default: nil
        }
    }
}

struct IMDClient: Sendable {
    let session: URLSession

    private func get<T: Decodable & Sendable>(_ path: String) async throws -> T {
        try Task.checkCancellation()
        guard let url = URL(string: "https://api.imd.fun\(path)") else { throw IMDReadError.changed }
        let (bytes, response) = try await session.bytes(from: url)
        try Task.checkCancellation()
        guard let http = response as? HTTPURLResponse else { throw IMDReadError.unreachable }
        switch http.statusCode {
        case 200: break
        case 404: throw IMDReadError.missing
        case 429, 503:
            if http.statusCode == 503, http.value(forHTTPHeaderField: "Retry-After") == nil { throw IMDReadError.http(503) }
            let value = http.value(forHTTPHeaderField: "Retry-After") ?? "60"
            if let delay = UInt(value) { throw IMDReadError.limited(.now.addingTimeInterval(Double(min(max(delay, 1), 900)))) }
            let formatter = DateFormatter()
            formatter.locale = Locale(identifier: "en_US_POSIX")
            formatter.timeZone = .gmt
            formatter.dateFormat = "EEE, dd MMM yyyy HH:mm:ss zzz"
            let parsed = formatter.date(from: value) ?? .now.addingTimeInterval(60)
            let clamped = min(max(parsed.timeIntervalSinceNow, 1), 900)
            throw IMDReadError.limited(.now.addingTimeInterval(clamped))
        default: throw IMDReadError.http(http.statusCode)
        }
        if response.expectedContentLength > 4 << 20 { throw IMDReadError.changed }
        var data = Data()
        for try await byte in bytes {
            guard data.count < 4 << 20 else { throw IMDReadError.changed }
            data.append(byte)
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    func version() async throws -> IMDVersion {
        let version: IMDVersion = try await get("/version")
        guard version.protocolVersion == 1 else { throw IMDReadError.unsupported(version.protocolVersion) }
        return version
    }

    // Partial reads may be absent even for a known job. A service-wide pause still applies.
    private func optional<T: Decodable & Sendable>(_ path: String) async throws -> T? {
        do { return try await get(path) }
        catch is CancellationError { throw CancellationError() }
        catch IMDReadError.limited(let until) { throw IMDReadError.limited(until) }
        catch { return nil }
    }

    func capabilities() async throws -> IMDCapabilities? { try await optional("/requests/capabilities") }

    func page(_ route: IMDRoute) async throws -> IMDPage {
        switch route {
        case .workers:
            let swarm: IMDSwarm = try await get("/swarm")
            guard swarm.health.reachable else { throw IMDReadError.unreachable }
            guard swarm.at > 0, swarm.seats.allSatisfy({ $0.key == String($0.value.tokenId) }) else { throw IMDReadError.changed }
            let rows = swarm.seats.values.sorted {
                if $0.working != $1.working { return $0.working }
                if $0.last != $1.last { return ($0.last ?? "") > ($1.last ?? "") }
                return $0.tokenId < $1.tokenId
            }
            return .workers(swarm.health, rows, Date(timeIntervalSince1970: Double(swarm.at) / 1000))
        case .wallet(let address):
            let wallet: IMDWallet = try await get("/pair/wallet/\(address)")
            guard wallet.tokens.allSatisfy({ UInt64($0.tokenId) != nil }) else { throw IMDReadError.changed }
            return .wallet(wallet.tokens)
        case .worker(let id):
            async let read: IMDStanding? = optional("/seats/\(id)/standing")
            let seat: IMDSeat = try await get("/seats/\(id)?work=8&reviews=0&collaborators=0")
            guard seat.tokenId == String(id) else { throw IMDReadError.changed }
            let status = try await read
            if let status, status.tokenId != seat.tokenId || (status.enrollment?.tokenId ?? seat.tokenId) != seat.tokenId {
                throw IMDReadError.changed
            }
            return .worker(seat, status)
        case .activity:
            let activity: IMDJobs = try await get("/jobs?limit=20")
            return .activity(activity.jobs)
        case .job(let id):
            let path = "/jobs/\(id.uuidString.lowercased())"
            async let output: IMDResult? = optional("\(path)/result")
            async let records: IMDRecords? = optional("\(path)/records")
            let job: IMDJob = try await get(path)
            guard job.id == id, job.nodes != nil else { throw IMDReadError.changed }
            let result = try await output
            if let result, result.jobId != id { throw IMDReadError.changed }
            // The job can advance between the two reads. Do not report a result from a different phase.
            return try await .job(job, result?.state == job.state ? result : nil, records)
        case .goal(let id):
            let goal: IMDGoal = try await get("/goals/\(id.uuidString.lowercased())")
            guard goal.jobId == id else { throw IMDReadError.changed }
            return .goal(goal)
        }
    }
}
