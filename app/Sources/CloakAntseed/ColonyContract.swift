import Foundation

/// One explicit service mapping for the standalone pool worker. No seller configuration.
public struct ColonyPlan: Codable, Equatable, Sendable {
    public enum Chain: String, Codable, CaseIterable, Sendable {
        case base = "base-mainnet", test = "base-sepolia"
    }

    public var pool = "", service = "", pin = ""
    public var modelID = "" {
        didSet { if modelID != oldValue { pin = "" } }
    }
    public var chain = Chain.base
    public var freePerHour = 0

    public init() {}

    public var trimmedPool: String { pool.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var trimmedService: String { service.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var trimmedPin: String { pin.trimmingCharacters(in: .whitespacesAndNewlines) }

    public static func normalizedPoolURL(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var comps = URLComponents(string: trimmed, encodingInvalidCharacters: false) else { return trimmed }
        comps.scheme = comps.scheme?.lowercased()
        comps.host = comps.host?.lowercased()
        if comps.scheme == "wss" && comps.port == 443 { comps.port = nil }
        if comps.scheme == "ws" && comps.port == 80 { comps.port = nil }
        if comps.path == "/" { comps.path = "" }
        return comps.string ?? trimmed
    }

    public var poolProblem: String? {
        let p = trimmedPool
        if p.isEmpty { return "Ask the pool operator for its public wss:// address and service name." }
        guard !pool.contains(where: \.isNewline),
              let url = URLComponents(string: p, encodingInvalidCharacters: false),
              let host = url.host, !host.isEmpty, url.user == nil, url.password == nil,
              url.query == nil, url.fragment == nil, (1...65535).contains(url.port ?? 443),
              !p.contains("%"), !p.contains("\\"),
              url.scheme?.lowercased() == "wss" || (url.scheme?.lowercased() == "ws" && ["localhost", "127.0.0.1", "[::1]"].contains(host.lowercased())) else {
            return "Use a public wss:// address without credentials, query or fragment. Only local pools can use ws://."
        }
        return nil
    }

    public var serviceProblem: String? {
        let s = trimmedService
        guard !service.contains(where: \.isNewline),
              s.wholeMatch(of: /[A-Za-z0-9][A-Za-z0-9._:\/-]*/) != nil, s != "nothing" else {
            return "Enter one service name from the pool operator."
        }
        return nil
    }

    public var pinProblem: String? {
        let rev = trimmedPin
        guard !pin.contains(where: \.isNewline),
              rev.isEmpty || rev.wholeMatch(of: /[A-Za-z0-9._\/-]+@[A-Fa-f0-9]{40}/) != nil else {
            return "For a pinned model, enter its repository and 40-digit commit, separated by @."
        }
        return nil
    }

    public func problem(model: AntseedLocalModel?) -> String? {
        if let poolProblem { return poolProblem }
        if let serviceProblem { return serviceProblem }
        if let pinProblem { return pinProblem }
        guard let model, model.id == modelID else { return "Choose an available chat model." }
        guard model.baseURL.wholeMatch(of: /http:\/\/(127\.0\.0\.1|localhost|\[::1\]):[0-9]{1,5}/) != nil,
              let port = URL(string: model.baseURL)?.port, (1...65535).contains(port),
              model.model.wholeMatch(of: /[^\s,=\p{Cc}]+/) != nil else {
            return "Choose a model on this Mac without spaces, commas or equals signs in its name."
        }
        return nil
    }

    func trimmed() -> ColonyPlan {
        var copy = self
        copy.pool = trimmedPool; copy.service = trimmedService; copy.pin = trimmedPin
        return copy
    }

    func arguments(_ model: AntseedLocalModel) -> [String] {
        var args = ["--pool", trimmedPool, "--services", "\(trimmedService)=\(model.model)", "--base-url", model.baseURL,
                    "--chain-id", chain.rawValue, "--concurrency", "1"]
        if !trimmedPin.isEmpty { args += ["--models", "\(trimmedService)=\(trimmedPin)"] }
        args += freePerHour > 0 ? ["--free-per-hour", String(freePerHour)] : ["--no-serve-free"]
        return args
    }
}

extension Antseed {
    public static let colonyPackage = URL(string: "https://www.npmjs.com/package/@antseed/provider-colony-pool/v/0.1.1")!
    public static let colonyInstall = "npm install -g @antseed/provider-colony-pool@0.1.1"

    // Unlike the marketplace CLI, this binary has no --version. --help exits before key creation.
    @concurrent static func colonyTool(in directories: [URL]) async throws(AntseedFailure) -> Tool {
        let candidates = directories.lazy.map { $0.appending(path: "antseed-pool-worker") }
        guard let binary = candidates.first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) else {
            throw AntseedFailure("Not installed", detail: "Install the pool worker in Terminal with Node.js, then check again.")
        }
        let path = (directories.map(\.path) + ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]).joined(separator: ":")
        let tool = Tool(binary: binary, version: "", path: path)
        let out = try await run(tool, ["--help"], timeout: .seconds(12))
        let options = ["Usage: antseed-pool-worker", "--pool ", "--services ", "--base-url ", "--chain-id ",
                       "--models ", "--concurrency ", "--stats ", "--no-serve-free ", "--free-per-hour "]
        guard out.status == 0, options.allSatisfy(out.stdout.contains) else {
            let missingNode = out.stderr.contains("env: node")
            throw AntseedFailure("Check installation", detail: missingNode
                ? "Install Node.js, then check again."
                : "Reinstall the supported pool worker with its Node.js dependencies, then check again.")
        }
        return tool
    }
}

/// The worker's --stats output is a pool report, not a balance or transaction.
public struct ColonyEstimate: Equatable, Sendable {
    public let today, week, total: String
    public let requests: Int
    public let readAt: Date

    init?(_ output: Antseed.Output, address: String) {
        let lines = output.stdout.split(whereSeparator: \.isNewline)
        guard output.status == 0, lines.count == 3,
              lines[0].lowercased() == "worker address: " + address.lowercased(),
              let amounts = lines[1].wholeMatch(of: /earned today ([0-9]+\.[0-9]{6}) · 7 days ([0-9]+\.[0-9]{6}) · total ([0-9]+\.[0-9]{6}) USDC/),
              let usage = lines[2].wholeMatch(of: /([0-9]+) requests · earnings are the pool's estimates; claimable USDC is on the pool contract/),
              let count = Int(usage.1) else { return nil }
        today = String(amounts.1); week = String(amounts.2); total = String(amounts.3)
        requests = count; readAt = .now
    }
}
