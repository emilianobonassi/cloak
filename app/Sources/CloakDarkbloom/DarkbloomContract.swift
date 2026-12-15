import Foundation

public struct DarkbloomFailure: Error, Equatable, Sendable {
    public var words: String; public var detail: String?
    public init(_ words: String, detail: String? = nil) { self.words = words; self.detail = detail }
}

public enum DarkbloomError: Error, Equatable, Sendable {
    case unreachable, unreadable, refused(String)
    public var reason: String {
        switch self {
        case .unreachable: "Darkbloom's control service isn't answering."
        case .unreadable: "Darkbloom answered in a way Cloak doesn't know."
        case .refused(let words): words
        }
    }
}

public enum DarkbloomAction: Equatable, Sendable {
    case download(model: String), remove(model: String), cancel(operation: String)
    case switchModels([String]), stop, update, link, accountSignIn, autopilotPause, autopilotResume

    private struct Payload: Encodable { let id, action: String; var model, operation: String?; var models: [String]? }

    public var body: Data {
        let id = UUID().uuidString.lowercased()
        let p: Payload = switch self {
        case .download(let m): Payload(id: id, action: "download", model: m)
        case .remove(let m): Payload(id: id, action: "remove", model: m)
        case .cancel(let op): Payload(id: id, action: "cancel", operation: op)
        case .switchModels(let ms): Payload(id: id, action: "switch", models: ms)
        case .stop: Payload(id: id, action: "stop"); case .update: Payload(id: id, action: "update")
        case .link: Payload(id: id, action: "link"); case .accountSignIn: Payload(id: id, action: "account-signin")
        case .autopilotPause: Payload(id: id, action: "autopilot_pause"); case .autopilotResume: Payload(id: id, action: "autopilot_resume")
        }
        return try! JSONEncoder().encode(p)
    }
}

public struct DarkbloomRelease: Decodable, Equatable, Sendable {
    public var version, publishedAt, notes: String?
    public init(version: String? = nil, publishedAt: String? = nil, notes: String? = nil) { self.version = version; self.publishedAt = publishedAt; self.notes = notes }
}

public struct DarkbloomReasons: Equatable, Sendable {
    private var failure: String?; private var last: String?
    public init() {}
    public var reason: String? { failure ?? last }

    public mutating func hear(_ line: String) {
        let text = line.trimmingCharacters(in: .whitespaces); guard !text.isEmpty else { return }
        if text.hasPrefix("✗") || text.hasPrefix("Error:") { failure = Self.clean(text) } else { last = Self.clean(text) }
    }

    public static func clean(_ line: String) -> String {
        String(line
            .replacing(/^(✗|Error:)\s*/, with: "")
            .replacing(/(https?:\/\/[^\s?#]+)[?#]\S*/) { $0.output.1 }
            .replacing(/(?i)\b(token|key|secret|password|authorization)\s*[:=]\s*(bearer\s+)?\S+/) { "\($0.output.1) …" }
            .replacing(/(?i)\bbearer\s+\S+/, with: "Bearer …")
            .replacing(/[A-Za-z0-9+\/=_-]{32,}/, with: "…").prefix(200))
    }
}

private extension KeyedDecodingContainer {
    func flexInt(_ k: Key) -> Int? { (try? decode(Int.self, forKey: k)) ?? (try? decode(String.self, forKey: k)).flatMap(Int.init) }
    func flexUInt64(_ k: Key) -> UInt64? { (try? decode(UInt64.self, forKey: k)) ?? (try? decode(String.self, forKey: k)).flatMap(UInt64.init) }
}

public struct DarkbloomSnapshot: Decodable, Equatable, Sendable {
    public var `protocol`: Int; public var version, state: String; public var linked: Bool
    public var accountRevision, resourceRevision, providerStatus, readiness, catalogError: String?
    public var pair: Pair?; public var autopilot: Autopilot?
    public var models: [Model]; public var operations: [Operation]; public var memory: Memory
    public var endpoint: Endpoint?; public var link: Link?; public var account: Account?
    public var machine: Machine?; public var settings: Settings?; public var activity: Activity?
    public var metrics, stats: Metrics?

    public init(
        protocol: Int = 1, version: String = "0.10.26", linked: Bool = false, accountRevision: String? = nil, resourceRevision: String? = nil,
        state: String = "stopped", providerStatus: String? = nil, models: [Model] = [], operations: [Operation] = [],
        memory: Memory = Memory(totalGb: 48, pinBudgetGb: 32), endpoint: Endpoint? = nil, link: Link? = nil, account: Account? = nil,
        machine: Machine? = nil, settings: Settings? = nil, catalogError: String? = nil, activity: Activity? = nil, metrics: Metrics? = nil, stats: Metrics? = nil,
        readiness: String? = nil, pair: Pair? = nil, autopilot: Autopilot? = nil
    ) {
        self.protocol = `protocol`; self.version = version; self.linked = linked; self.accountRevision = accountRevision; self.resourceRevision = resourceRevision
        self.state = state; self.providerStatus = providerStatus; self.readiness = readiness; self.pair = pair; self.autopilot = autopilot
        self.models = models; self.operations = operations; self.memory = memory; self.endpoint = endpoint; self.link = link; self.account = account
        self.machine = machine; self.settings = settings; self.catalogError = catalogError; self.activity = activity; self.metrics = metrics; self.stats = stats
    }

    public var liveMetrics: Metrics? { metrics ?? stats }
    public var providerName: String? { [machine?.name, settings?.name].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.first { !$0.isEmpty } }

    public struct Pair: Decodable, Equatable, Sendable {
        public var model, state: String?; public var leads: Bool?
        public init(model: String? = nil, state: String? = nil, leads: Bool? = nil) { self.model = model; self.state = state; self.leads = leads }
    }

    public struct Autopilot: Decodable, Equatable, Sendable {
        public var enabled, paused: Bool; public var selected, pinned: [String]; public var phase: String?
        public init(enabled: Bool = false, paused: Bool = false, selected: [String] = [], pinned: [String] = [], phase: String? = nil) {
            self.enabled = enabled; self.paused = paused; self.selected = selected; self.pinned = pinned; self.phase = phase
        }
    }

    public struct Activity: Decodable, Equatable, Sendable {
        public struct ModelLoad: Decodable, Equatable, Sendable {
            public var model, state: String; public var running, waiting: Int
            public init(model: String, state: String, running: Int = 0, waiting: Int = 0) { self.model = model; self.state = state; self.running = running; self.waiting = waiting }
        }

        public var startedAt: Double?
        public var requests, countedRequests, tokens, processedTokens, processedInputTokens, processedOutputTokens, cachedInputTokens: Int?
        public var earningsMicroUsd: UInt64?; public var models: [ModelLoad]?
        public var resolvedRequests: Int? { requests ?? countedRequests }
        public var resolvedTokens: Int? { processedOutputTokens ?? processedTokens ?? tokens }
        public var activeRequests: Int? { models.map { $0.reduce(0) { $0 + max(0, $1.running) } } }
        public var waitingRequests: Int? { models.map { $0.reduce(0) { $0 + max(0, $1.waiting) } } }

        public init(startedAt: Double? = nil, requests: Int? = nil, countedRequests: Int? = nil, tokens: Int? = nil, processedTokens: Int? = nil, processedInputTokens: Int? = nil, processedOutputTokens: Int? = nil, earningsMicroUsd: UInt64? = nil, cachedInputTokens: Int? = nil, models: [ModelLoad]? = nil) {
            self.startedAt = startedAt; self.requests = requests; self.countedRequests = countedRequests; self.tokens = tokens
            self.processedTokens = processedTokens; self.processedInputTokens = processedInputTokens; self.processedOutputTokens = processedOutputTokens
            self.cachedInputTokens = cachedInputTokens; self.earningsMicroUsd = earningsMicroUsd; self.models = models
        }

        private enum CodingKeys: String, CodingKey { case startedAt, requests, countedRequests, tokens, processedTokens, processedInputTokens, processedOutputTokens, cachedInputTokens, earningsMicroUsd, models }
        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            startedAt = try? c.decode(Double.self, forKey: .startedAt)
            requests = c.flexInt(.requests); countedRequests = c.flexInt(.countedRequests); tokens = c.flexInt(.tokens)
            processedTokens = c.flexInt(.processedTokens); processedInputTokens = c.flexInt(.processedInputTokens); processedOutputTokens = c.flexInt(.processedOutputTokens)
            cachedInputTokens = c.flexInt(.cachedInputTokens); earningsMicroUsd = c.flexUInt64(.earningsMicroUsd); models = try? c.decode([ModelLoad].self, forKey: .models)
        }
    }

    public struct Account: Decodable, Equatable, Sendable {
        public var signedIn, legacyData: Bool?; public var email, username, displayName, name, handle: String?
        public init(signedIn: Bool? = nil, email: String? = nil, username: String? = nil, displayName: String? = nil, name: String? = nil, handle: String? = nil, legacyData: Bool? = nil) {
            self.signedIn = signedIn; self.email = email; self.username = username; self.displayName = displayName; self.name = name; self.handle = handle; self.legacyData = legacyData
        }
        public var identity: String? { [email, username, handle, displayName, name].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.first { !$0.isEmpty } }
    }

    public struct Machine: Decodable, Equatable, Sendable { public var name: String?; public init(name: String? = nil) { self.name = name } }
    public struct Settings: Decodable, Equatable, Sendable { public var name: String?; public init(name: String? = nil) { self.name = name } }

    public struct Metrics: Decodable, Equatable, Sendable {
        public var tokensPerSecond, tps, uptimeSeconds: Double?
        public var requestsServed, totalRequests, activeRequests, inFlight: Int?
        public init(tokensPerSecond: Double? = nil, tps: Double? = nil, requestsServed: Int? = nil, totalRequests: Int? = nil, activeRequests: Int? = nil, inFlight: Int? = nil, uptimeSeconds: Double? = nil) {
            self.tokensPerSecond = tokensPerSecond; self.tps = tps; self.requestsServed = requestsServed; self.totalRequests = totalRequests
            self.activeRequests = activeRequests; self.inFlight = inFlight; self.uptimeSeconds = uptimeSeconds
        }
        public var resolvedTPS: Double? { tokensPerSecond ?? tps }
        public var resolvedRequests: Int? { requestsServed ?? totalRequests }
        public var resolvedActive: Int? { activeRequests ?? inFlight }
    }

    public struct Model: Decodable, Equatable, Sendable, Identifiable {
        public var id, displayName: String; public var sizeGb, memoryGb: Double?; public var quantization, description, registration: String?
        public var contextLength: Int?; public var downloaded, serving, loaded, eligible, network: Bool
        public init(id: String, displayName: String, sizeGb: Double? = nil, memoryGb: Double? = nil, quantization: String? = nil, description: String? = nil, contextLength: Int? = nil, downloaded: Bool = false, serving: Bool = false, loaded: Bool = false, eligible: Bool = true, network: Bool = true, registration: String? = nil) {
            self.id = id; self.displayName = displayName; self.sizeGb = sizeGb; self.memoryGb = memoryGb; self.quantization = quantization
            self.description = description; self.contextLength = contextLength; self.downloaded = downloaded; self.serving = serving
            self.loaded = loaded; self.eligible = eligible; self.network = network; self.registration = registration
        }
        public var resolvedDisplayName: String { let s = displayName.trimmingCharacters(in: .whitespacesAndNewlines); return s.isEmpty ? id : s }
    }

    public struct Operation: Decodable, Equatable, Sendable {
        public var id, action, state, message: String; public var cancellable: Bool; public var model: String?; public var progress: Double?
        public init(id: String, action: String, state: String, message: String = "", cancellable: Bool = false, model: String? = nil, progress: Double? = nil) {
            self.id = id; self.action = action; self.state = state; self.message = message; self.cancellable = cancellable; self.model = model; self.progress = progress
        }
    }

    public struct Memory: Decodable, Equatable, Sendable {
        public var totalGb: Double; public var pinBudgetGb, activeGb: Double?
        public init(totalGb: Double, pinBudgetGb: Double? = nil, activeGb: Double? = nil) { self.totalGb = totalGb; self.pinBudgetGb = pinBudgetGb; self.activeGb = activeGb }
    }
    public struct Endpoint: Decodable, Equatable, Sendable {
        public var baseUrl: String; public var authenticated: Bool
        public init(baseUrl: String, authenticated: Bool) { self.baseUrl = baseUrl; self.authenticated = authenticated }
    }
    public struct Link: Decodable, Equatable, Sendable {
        public var url, code: String
        public init(url: String, code: String) { self.url = url; self.code = code }
    }
}

public struct DarkbloomCloudEarnings: Decodable, Equatable, Sendable {
    public var linked: Bool
    public var balanceMicroUsd, lifetimeMicroUsd, weekMicroUsd, localDayMicroUsd, localLifetimeMicroUsd, localEarningsMicroUsd: UInt64?
    public var settledRecords: Int?; public var earningsComplete: Bool?; public var error: String?
    private enum CodingKeys: String, CodingKey { case linked, balanceMicroUsd, lifetimeMicroUsd, weekMicroUsd, localDayMicroUsd, localLifetimeMicroUsd, localEarningsMicroUsd, settledRecords, earningsComplete, error }

    public init(linked: Bool, balanceMicroUsd: UInt64? = nil, lifetimeMicroUsd: UInt64? = nil, weekMicroUsd: UInt64? = nil, localDayMicroUsd: UInt64? = nil, localLifetimeMicroUsd: UInt64? = nil, localEarningsMicroUsd: UInt64? = nil, settledRecords: Int? = nil, earningsComplete: Bool? = nil, error: String? = nil) {
        self.linked = linked; self.balanceMicroUsd = balanceMicroUsd; self.lifetimeMicroUsd = lifetimeMicroUsd; self.weekMicroUsd = weekMicroUsd
        self.localDayMicroUsd = localDayMicroUsd; self.localLifetimeMicroUsd = localLifetimeMicroUsd; self.localEarningsMicroUsd = localEarningsMicroUsd
        self.settledRecords = settledRecords; self.earningsComplete = earningsComplete; self.error = error
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        linked = (try? c.decode(Bool.self, forKey: .linked)) ?? false
        balanceMicroUsd = c.flexUInt64(.balanceMicroUsd); lifetimeMicroUsd = c.flexUInt64(.lifetimeMicroUsd); weekMicroUsd = c.flexUInt64(.weekMicroUsd)
        localDayMicroUsd = c.flexUInt64(.localDayMicroUsd); localLifetimeMicroUsd = c.flexUInt64(.localLifetimeMicroUsd); localEarningsMicroUsd = c.flexUInt64(.localEarningsMicroUsd)
        settledRecords = c.flexInt(.settledRecords); earningsComplete = try? c.decode(Bool.self, forKey: .earningsComplete); error = try? c.decode(String.self, forKey: .error)
    }

    public static func formatMicroUSD(_ micro: UInt64) -> String {
        let style = Decimal.FormatStyle.Currency(code: "USD")
        if micro == 0 { return Decimal.zero.formatted(style.precision(.fractionLength(2))) }
        if micro < 50 { return "<$0.0001" }
        if micro >= 100_000 {
            let cents = (micro / 10_000) + ((micro % 10_000) >= 5_000 ? 1 : 0)
            return (Decimal(cents) / 100).formatted(style.precision(.fractionLength(2)))
        }
        return (Decimal((micro + 50) / 100) / 10_000).formatted(style.precision(.fractionLength(2...4)))
    }
}

public struct DarkbloomSetup: Equatable, Sendable {
    public enum Mode: Equatable, Sendable { case onlyMe, both, network }
    public struct Job: Equatable, Sendable {
        public var mode: Mode; public var bind: String?; public var models: [String]; public var loaded, running, runsAtLoad: Bool
        public var allowWhileInUse: Bool?; public var meFirstIdleMinutes: Int?; public var computePercent: Int?
        public init(mode: Mode, bind: String? = nil, models: [String] = [], loaded: Bool = false, running: Bool = false, runsAtLoad: Bool = false, allowWhileInUse: Bool? = nil, meFirstIdleMinutes: Int? = nil, computePercent: Int? = nil) {
            self.mode = mode; self.bind = bind; self.models = models; self.loaded = loaded; self.running = running; self.runsAtLoad = runsAtLoad
            self.allowWhileInUse = allowWhileInUse; self.meFirstIdleMinutes = meFirstIdleMinutes; self.computePercent = computePercent
        }
    }

    public var job: Job?; public var listens, route: String?
    public init(job: Job? = nil, listens: String? = nil, route: String? = nil) { self.job = job; self.listens = listens; self.route = route }

    public struct LocalConfig: Equatable, Sendable {
        public var route: String?; public var meFirst: Bool?; public var meFirstIdleMinutes: Int?
        public init(route: String? = nil, meFirst: Bool? = nil, meFirstIdleMinutes: Int? = nil) { self.route = route; self.meFirst = meFirst; self.meFirstIdleMinutes = meFirstIdleMinutes }
    }

    public static func localConfig(in toml: String) -> LocalConfig {
        var local = false, cfg = LocalConfig()
        for line in toml.split(whereSeparator: \.isNewline) {
            let text = line.trimmingCharacters(in: .whitespaces)
            if text.hasPrefix("[") { local = text == "[local]"; continue }
            let parts = text.split(separator: "=", maxSplits: 1)
            guard local, parts.count == 2 else { continue }
            let key = parts[0].trimmingCharacters(in: .whitespaces)
            let value = parts[1].split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false)[0].trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
            if key == "route" { cfg.route = value }
            else if key == "me_first", value == "true" || value == "false" { cfg.meFirst = (value == "true") }
            else if key == "me_first_idle_minutes" { cfg.meFirstIdleMinutes = Int(value) }
        }
        return cfg
    }

    public static func route(in toml: String) -> String? { localConfig(in: toml).route }

    public static func loopback(_ address: String) -> Bool { address == "127.0.0.1" || address == "::1" }
}

public struct DarkbloomPricing: Decodable, Equatable, Sendable {
    public static let endpoint = URL(string: "https://api.darkbloom.dev/v1/pricing")!

    public struct Price: Decodable, Equatable, Sendable {
        public var model: String; public var inputPrice, outputPrice: Int; public var cacheReadPrice: Int?; public var inputUsd, outputUsd, cacheReadUsd: String?
        public init(model: String, inputPrice: Int, outputPrice: Int, cacheReadPrice: Int? = nil, inputUsd: String? = nil, outputUsd: String? = nil, cacheReadUsd: String? = nil) {
            self.model = model; self.inputPrice = inputPrice; self.outputPrice = outputPrice; self.cacheReadPrice = cacheReadPrice
            self.inputUsd = inputUsd; self.outputUsd = outputUsd; self.cacheReadUsd = cacheReadUsd
        }
        public var inputPerMillion: Double { Double(inputPrice) / 1_000_000.0 }
        public var outputPerMillion: Double { Double(outputPrice) / 1_000_000.0 }
        public var earningScore: Double { inputPerMillion * 0.25 + outputPerMillion * 0.75 }
        public var compactRate: String { "\(Self.format(inputPerMillion)) | \(Self.format(outputPerMillion)) / 1M" }
        private static func format(_ d: Double) -> String { d.formatted(.currency(code: "USD").precision(.fractionLength(2...(d < 0.10 ? 3 : 2)))) }
    }

    public var prices: [Price]; public var fallbackInputPrice, fallbackOutputPrice: Int?
    public init(prices: [Price], fallbackInputPrice: Int? = nil, fallbackOutputPrice: Int? = nil) {
        self.prices = prices; self.fallbackInputPrice = fallbackInputPrice; self.fallbackOutputPrice = fallbackOutputPrice
    }
    public func price(for modelID: String) -> Price? { prices.first { $0.model == modelID } ?? prices.first { $0.model.caseInsensitiveCompare(modelID) == .orderedSame } }
    public var fallbackEarningScore: Double { Double(fallbackInputPrice ?? 50_000) / 1_000_000.0 * 0.25 + Double(fallbackOutputPrice ?? 200_000) / 1_000_000.0 * 0.75 }
}

public extension JSONDecoder {
    static var darkbloom: JSONDecoder { let d = JSONDecoder(); d.keyDecodingStrategy = .convertFromSnakeCase; return d }
}
