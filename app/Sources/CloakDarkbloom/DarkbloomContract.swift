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

public struct DarkbloomSchedule: Codable, Equatable, Sendable {
    public struct Window: Codable, Equatable, Sendable, Identifiable {
        public var days: [String]
        public var start: String
        public var end: String
        public var id: String { "\(days.joined(separator: ","))|\(start)-\(end)" }

        public init(days: [String], start: String, end: String) {
            self.days = days
            self.start = start
            self.end = end
        }
    }

    public var enabled: Bool
    public var windows: [Window]

    public init(enabled: Bool = false, windows: [Window] = []) {
        self.enabled = enabled
        self.windows = windows
    }
}

public enum DarkbloomAction: Equatable, Sendable {
    case download(model: String), remove(model: String), cancel(operation: String)
    case switchModels([String]), stop, update, link, accountSignIn
    case autopilot(models: [String], pinned: [String], downloads: [String]? = nil, endpoint: Bool = true)
    case autopilotPin([String]), autopilotUnpin([String]), autopilotPause, autopilotResume, autopilotDisable, autopilotModels
    case settings(revision: String, name: String, idleMinutes: Int, autoUpdate: Bool, schedule: DarkbloomSchedule? = nil, startupPreload: Bool? = nil)
    case cooling(enabled: Bool, speed: Int? = nil, temperature: Int? = nil)

    private struct Payload: Encodable {
        let id, action: String
        var model, operation, revision, name: String?
        var models, pinned, downloads: [String]?
        var endpoint, autoUpdate, startupPreload, enabled: Bool?
        var idleMinutes, speed, temperature: Int?
        var schedule: DarkbloomSchedule?
        private enum CodingKeys: String, CodingKey {
            case id, action, model, operation, revision, name, models, pinned, downloads, endpoint, enabled, speed, temperature, schedule
            case autoUpdate = "auto_update", startupPreload = "startup_preload", idleMinutes = "idle_minutes"
        }
    }

    public var body: Data {
        let id = UUID().uuidString.lowercased()
        let p: Payload = switch self {
        case .download(let m): Payload(id: id, action: "download", model: m)
        case .remove(let m): Payload(id: id, action: "remove", model: m)
        case .cancel(let op): Payload(id: id, action: "cancel", operation: op)
        case .switchModels(let ms): Payload(id: id, action: "switch", models: ms)
        case .stop: Payload(id: id, action: "stop"); case .update: Payload(id: id, action: "update")
        case .link: Payload(id: id, action: "link"); case .accountSignIn: Payload(id: id, action: "account-signin")
        case .autopilot(let ms, let pinned, let dl, let ep): Payload(id: id, action: "autopilot", models: ms, pinned: pinned, downloads: dl, endpoint: ep)
        case .autopilotPin(let ms): Payload(id: id, action: "autopilot_pin", models: ms)
        case .autopilotUnpin(let ms): Payload(id: id, action: "autopilot_unpin", models: ms)
        case .autopilotPause: Payload(id: id, action: "autopilot_pause"); case .autopilotResume: Payload(id: id, action: "autopilot_resume")
        case .autopilotDisable:
            Payload(id: id, action: "autopilot_disable")
        case .autopilotModels:
            Payload(id: id, action: "autopilot_models")
        case .settings(let rev, let name, let idle, let autoUp, let sched, let preload):
            Payload(id: id, action: "settings", revision: rev, name: name, autoUpdate: autoUp, startupPreload: preload, idleMinutes: idle, schedule: sched)
        case .cooling(let en, let spd, let temp): Payload(id: id, action: "cooling", enabled: en, speed: spd, temperature: temp)
        }
        return try! JSONEncoder().encode(p)
    }
}

public enum DarkbloomInstallProgress: Equatable, Sendable {
    case checking, downloading(Double?), verifying, staging, installed(String)
    public var label: String {
        switch self {
        case .checking: "Checking latest signed release…"
        case .downloading(let p): p.flatMap { $0.isFinite ? "Downloading Darkbloom (\(min(max($0, 0), 1).formatted(.percent.precision(.fractionLength(0)))))…" : nil } ?? "Downloading Darkbloom…"
        case .verifying: "Verifying SHA-256 & Apple Developer ID signature…"
        case .staging: "Installing Darkbloom.app…"
        case .installed(let v): "Installed Darkbloom \(v)"
        }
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

    public struct Machine: Decodable, Equatable, Sendable, Identifiable {
        public var id: String
        public var name: String?
        public var chip: String?
        public var status: String?
        public var version: String?
        public var memoryGb: Double?
        public var models: [String]?
        public var lifetimeMicroUsd: UInt64?
        public var dayMicroUsd: UInt64?
        public var requests24h: Int?
        public var hourlyTokens: [Int?]?

        public init(
            id: String = "this-mac",
            name: String? = nil,
            chip: String? = nil,
            memoryGb: Double? = nil,
            status: String? = nil,
            version: String? = nil,
            models: [String]? = nil,
            lifetimeMicroUsd: UInt64? = nil,
            dayMicroUsd: UInt64? = nil,
            requests24h: Int? = nil,
            hourlyTokens: [Int?]? = nil
        ) {
            self.id = id
            self.name = name
            self.chip = chip
            self.memoryGb = memoryGb
            self.status = status
            self.version = version
            self.models = models
            self.lifetimeMicroUsd = lifetimeMicroUsd
            self.dayMicroUsd = dayMicroUsd
            self.requests24h = requests24h
            self.hourlyTokens = hourlyTokens
        }

        private enum CodingKeys: String, CodingKey {
            case id, name, chip, memoryGb, status, version, models, lifetimeMicroUsd, dayMicroUsd, requests24h, hourlyTokens
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = (try? c.decode(String.self, forKey: .id)) ?? "this-mac"
            name = try? c.decode(String.self, forKey: .name)
            chip = try? c.decode(String.self, forKey: .chip)
            memoryGb = try? c.decode(Double.self, forKey: .memoryGb)
            status = try? c.decode(String.self, forKey: .status)
            version = try? c.decode(String.self, forKey: .version)
            models = try? c.decode([String].self, forKey: .models)
            lifetimeMicroUsd = c.flexUInt64(.lifetimeMicroUsd)
            dayMicroUsd = c.flexUInt64(.dayMicroUsd)
            requests24h = c.flexInt(.requests24h)
            hourlyTokens = try? c.decode([Int?].self, forKey: .hourlyTokens)
        }
    }

    public struct Settings: Decodable, Equatable, Sendable {
        public var revision: String?
        public var name: String?
        public var autoUpdate: Bool?
        public var startupPreload: Bool?
        public var idleMinutes: Int?
        public var schedule: DarkbloomSchedule?

        public init(
            revision: String? = nil,
            name: String? = nil,
            autoUpdate: Bool? = nil,
            idleMinutes: Int? = nil,
            schedule: DarkbloomSchedule? = nil,
            startupPreload: Bool? = nil
        ) {
            self.revision = revision
            self.name = name
            self.autoUpdate = autoUpdate
            self.idleMinutes = idleMinutes
            self.schedule = schedule
            self.startupPreload = startupPreload
        }
    }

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
        public var id: String
        public var displayName: String
        public var sizeGb: Double?
        public var memoryGb: Double?
        public var quantization: String?
        public var description: String?
        public var registration: String?
        public var reason: String?
        public var contextLength: Int?
        public var downloaded: Bool
        public var serving: Bool
        public var loaded: Bool
        public var eligible: Bool
        public var network: Bool

        public init(
            id: String,
            displayName: String,
            sizeGb: Double? = nil,
            memoryGb: Double? = nil,
            quantization: String? = nil,
            description: String? = nil,
            contextLength: Int? = nil,
            downloaded: Bool = false,
            serving: Bool = false,
            loaded: Bool = false,
            eligible: Bool = true,
            network: Bool = true,
            registration: String? = nil,
            reason: String? = nil
        ) {
            self.id = id
            self.displayName = displayName
            self.sizeGb = sizeGb
            self.memoryGb = memoryGb
            self.quantization = quantization
            self.description = description
            self.contextLength = contextLength
            self.downloaded = downloaded
            self.serving = serving
            self.loaded = loaded
            self.eligible = eligible
            self.network = network
            self.registration = registration
            self.reason = reason
        }

        public var resolvedDisplayName: String {
            let trimmed = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? id : trimmed
        }
    }

    public struct Operation: Decodable, Equatable, Sendable {
        public var id, action, state, message: String; public var cancellable: Bool; public var model: String?; public var progress: Double?
        public init(id: String, action: String, state: String, message: String = "", cancellable: Bool = false, model: String? = nil, progress: Double? = nil) {
            self.id = id; self.action = action; self.state = state; self.message = message; self.cancellable = cancellable; self.model = model; self.progress = progress
        }
    }

    public struct Memory: Decodable, Equatable, Sendable {
        public var totalGb: Double
        public var pinBudgetGb: Double?
        public var activeGb: Double?
        public var maxModelSlots: Double?

        public init(
            totalGb: Double,
            pinBudgetGb: Double? = nil,
            activeGb: Double? = nil,
            maxModelSlots: Double? = nil
        ) {
            self.totalGb = totalGb
            self.pinBudgetGb = pinBudgetGb
            self.activeGb = activeGb
            self.maxModelSlots = maxModelSlots
        }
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
    public var machines: [DarkbloomSnapshot.Machine]?
    private enum CodingKeys: String, CodingKey { case linked, balanceMicroUsd, lifetimeMicroUsd, weekMicroUsd, localDayMicroUsd, localLifetimeMicroUsd, localEarningsMicroUsd, settledRecords, earningsComplete, error, machines }

    public init(linked: Bool, balanceMicroUsd: UInt64? = nil, lifetimeMicroUsd: UInt64? = nil, weekMicroUsd: UInt64? = nil, localDayMicroUsd: UInt64? = nil, localLifetimeMicroUsd: UInt64? = nil, localEarningsMicroUsd: UInt64? = nil, settledRecords: Int? = nil, earningsComplete: Bool? = nil, error: String? = nil, machines: [DarkbloomSnapshot.Machine]? = nil) {
        self.linked = linked; self.balanceMicroUsd = balanceMicroUsd; self.lifetimeMicroUsd = lifetimeMicroUsd; self.weekMicroUsd = weekMicroUsd
        self.localDayMicroUsd = localDayMicroUsd; self.localLifetimeMicroUsd = localLifetimeMicroUsd; self.localEarningsMicroUsd = localEarningsMicroUsd
        self.settledRecords = settledRecords
        self.earningsComplete = earningsComplete
        self.error = error
        self.machines = machines
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        linked = (try? c.decode(Bool.self, forKey: .linked)) ?? false
        balanceMicroUsd = c.flexUInt64(.balanceMicroUsd); lifetimeMicroUsd = c.flexUInt64(.lifetimeMicroUsd); weekMicroUsd = c.flexUInt64(.weekMicroUsd)
        localDayMicroUsd = c.flexUInt64(.localDayMicroUsd); localLifetimeMicroUsd = c.flexUInt64(.localLifetimeMicroUsd); localEarningsMicroUsd = c.flexUInt64(.localEarningsMicroUsd)
        settledRecords = c.flexInt(.settledRecords); earningsComplete = try? c.decode(Bool.self, forKey: .earningsComplete); error = try? c.decode(String.self, forKey: .error)
        machines = try? c.decode([DarkbloomSnapshot.Machine].self, forKey: .machines)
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

public struct DarkbloomHardware: Decodable, Equatable, Sendable {
    public struct Topology: Decodable, Equatable, Sendable {
        public struct CPUTier: Decodable, Equatable, Sendable {
            public var level: Int
            public var cores: Int
            public var name: String
            public var kind: String

            public init(level: Int, name: String, kind: String, cores: Int) {
                self.level = level
                self.name = name
                self.kind = kind
                self.cores = cores
            }
        }

        public struct CPUCluster: Decodable, Equatable, Sendable, Identifiable {
            public var id: Int
            public var kind: String
            public var cpus: [Int]

            public init(id: Int, kind: String, cpus: [Int]) {
                self.id = id
                self.kind = kind
                self.cpus = cpus
            }
        }

        public struct CPU: Decodable, Equatable, Sendable {
            public var tiers: [CPUTier]
            public var clusters: [CPUCluster]

            public init(tiers: [CPUTier] = [], clusters: [CPUCluster] = []) {
                self.tiers = tiers
                self.clusters = clusters
            }
        }

        public struct GPU: Decodable, Equatable, Sendable {
            public var cores: Int?
            public var maxMhz: Int?
            public var groups: [Int]

            public init(cores: Int? = nil, groups: [Int] = [], maxMhz: Int? = nil) {
                self.cores = cores
                self.groups = groups
                self.maxMhz = maxMhz
            }
        }

        public struct ANE: Decodable, Equatable, Sendable {
            public var present: Bool

            public init(present: Bool = true) {
                self.present = present
            }
        }

        public struct Memory: Decodable, Equatable, Sendable {
            public var totalGb: Double
            public var peakBandwidthGbps: Double?

            public init(totalGb: Double, peakBandwidthGbps: Double? = nil) {
                self.totalGb = totalGb
                self.peakBandwidthGbps = peakBandwidthGbps
            }
        }

        public var chip: String
        public var model: String
        public var cpu: CPU
        public var gpu: GPU
        public var ane: ANE
        public var memory: Memory

        public init(
            chip: String,
            model: String = "",
            cpu: CPU = CPU(),
            gpu: GPU = GPU(),
            ane: ANE = ANE(),
            memory: Memory = Memory(totalGb: 48)
        ) {
            self.chip = chip
            self.model = model
            self.cpu = cpu
            self.gpu = gpu
            self.ane = ane
            self.memory = memory
        }
    }

    public struct Sample: Decodable, Equatable, Sendable {
        public struct CPU: Decodable, Equatable, Sendable {
            public var load: [Double]

            public init(load: [Double] = []) {
                self.load = load
            }
        }

        public struct GPU: Decodable, Equatable, Sendable {
            public var utilization: Double?
            public var frequencyMhz: Double?
            public var powerW: Double?
            public var providerShare: Double?
            public var memoryInUseGb: Double?

            public init(
                utilization: Double? = nil,
                frequencyMhz: Double? = nil,
                powerW: Double? = nil,
                providerShare: Double? = nil,
                memoryInUseGb: Double? = nil
            ) {
                self.utilization = utilization
                self.frequencyMhz = frequencyMhz
                self.powerW = powerW
                self.providerShare = providerShare
                self.memoryInUseGb = memoryInUseGb
            }
        }

        public struct ANE: Decodable, Equatable, Sendable {
            public var active: Double?
            public var bandwidthGbps: Double?
            public var powerW: Double?

            public init(active: Double? = nil, bandwidthGbps: Double? = nil, powerW: Double? = nil) {
                self.active = active
                self.bandwidthGbps = bandwidthGbps
                self.powerW = powerW
            }
        }

        public struct Memory: Decodable, Equatable, Sendable {
            public var usedGb: Double?
            public var wiredGb: Double?
            public var bandwidthGbps: Double?
            public var pressure: String?

            public init(
                usedGb: Double? = nil,
                wiredGb: Double? = nil,
                pressure: String? = nil,
                bandwidthGbps: Double? = nil
            ) {
                self.usedGb = usedGb
                self.wiredGb = wiredGb
                self.pressure = pressure
                self.bandwidthGbps = bandwidthGbps
            }
        }

        public struct Thermal: Decodable, Equatable, Sendable {
            public var state: String

            public init(state: String = "nominal") {
                self.state = state
            }
        }

        public struct Provider: Decodable, Equatable, Sendable {
            public var running: Bool

            public init(running: Bool = false) {
                self.running = running
            }
        }

        public var sampledAt: Double
        public var intervalMs: Int
        public var cpu: CPU
        public var gpu: GPU
        public var ane: ANE
        public var memory: Memory
        public var thermal: Thermal
        public var provider: Provider

        public init(
            sampledAt: Double = 0,
            intervalMs: Int = 1000,
            cpu: CPU = CPU(),
            gpu: GPU = GPU(),
            ane: ANE = ANE(),
            memory: Memory = Memory(),
            thermal: Thermal = Thermal(),
            provider: Provider = Provider()
        ) {
            self.sampledAt = sampledAt
            self.intervalMs = intervalMs
            self.cpu = cpu
            self.gpu = gpu
            self.ane = ane
            self.memory = memory
            self.thermal = thermal
            self.provider = provider
        }
    }

    public var `protocol`: Int
    public var topology: Topology
    public var sample: Sample?

    public init(protocol: Int = 1, topology: Topology, sample: Sample? = nil) {
        self.protocol = `protocol`
        self.topology = topology
        self.sample = sample
    }
}

public struct DarkbloomNetwork: Decodable, Equatable, Sendable {
    public struct ChipEarning: Decodable, Equatable, Sendable {
        public var chip: String
        public var machines: Int
        public var medianMicroUsdPerMachineDay: UInt64?
        public var meanMicroUsdPerMachineDay: UInt64?

        public init(
            chip: String,
            machines: Int,
            medianMicroUsdPerMachineDay: UInt64? = nil,
            meanMicroUsdPerMachineDay: UInt64? = nil
        ) {
            self.chip = chip
            self.machines = machines
            self.medianMicroUsdPerMachineDay = medianMicroUsdPerMachineDay
            self.meanMicroUsdPerMachineDay = meanMicroUsdPerMachineDay
        }

        private enum CodingKeys: String, CodingKey {
            case chip, machines, medianMicroUsdPerMachineDay, meanMicroUsdPerMachineDay
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            chip = try c.decode(String.self, forKey: .chip)
            machines = c.flexInt(.machines) ?? 0
            medianMicroUsdPerMachineDay = c.flexUInt64(.medianMicroUsdPerMachineDay)
            meanMicroUsdPerMachineDay = c.flexUInt64(.meanMicroUsdPerMachineDay)
        }
    }

    public struct ModelEarning: Decodable, Equatable, Sendable, Identifiable {
        public var id: String
        public var earningsMicroUsd: UInt64?
        public var byChip: [ChipEarning]?

        public init(id: String, earningsMicroUsd: UInt64? = nil, byChip: [ChipEarning]? = nil) {
            self.id = id
            self.earningsMicroUsd = earningsMicroUsd
            self.byChip = byChip
        }

        private enum CodingKeys: String, CodingKey {
            case id, earningsMicroUsd, byChip
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            earningsMicroUsd = c.flexUInt64(.earningsMicroUsd)
            byChip = try? c.decode([ChipEarning].self, forKey: .byChip)
        }
    }

    public struct ModelEarnings: Decodable, Equatable, Sendable {
        public var window: String?
        public var asOf: String?
        public var byChipWindow: String?
        public var models: [ModelEarning]

        public init(
            window: String? = "7d",
            asOf: String? = nil,
            byChipWindow: String? = "24h",
            models: [ModelEarning] = []
        ) {
            self.window = window
            self.asOf = asOf
            self.byChipWindow = byChipWindow
            self.models = models
        }
    }

    public var totalTokens: UInt64?
    public var totalRequests: UInt64?
    public var totalMacs: Int?
    public var modelEarnings: ModelEarnings?

    public init(
        totalTokens: UInt64? = nil,
        totalRequests: UInt64? = nil,
        totalMacs: Int? = nil,
        modelEarnings: ModelEarnings? = nil
    ) {
        self.totalTokens = totalTokens
        self.totalRequests = totalRequests
        self.totalMacs = totalMacs
        self.modelEarnings = modelEarnings
    }

    private enum CodingKeys: String, CodingKey {
        case totalTokens, totalRequests, totalMacs, modelEarnings
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        totalTokens = c.flexUInt64(.totalTokens)
        totalRequests = c.flexUInt64(.totalRequests)
        totalMacs = c.flexInt(.totalMacs)
        modelEarnings = try? c.decode(ModelEarnings.self, forKey: .modelEarnings)
    }

    public func chipEarning(for modelID: String, chip: String?) -> ChipEarning? {
        guard let chip = chip?.trimmingCharacters(in: .whitespacesAndNewlines),
              !chip.isEmpty,
              let model = modelEarnings?.models.first(where: {
                  $0.id == modelID || $0.id.caseInsensitiveCompare(modelID) == .orderedSame
              }),
              let chips = model.byChip else {
            return nil
        }
        return chips.first { $0.chip.caseInsensitiveCompare(chip) == .orderedSame }
    }
}

public struct DarkbloomInsights: Decodable, Equatable, Sendable {
    public struct Day: Decodable, Equatable, Sendable, Identifiable {
        public var id: String
        public var workMicroUsd: UInt64
        public var baseRewardMicroUsd: UInt64
        public var jobs: UInt64
        public var promptTokens: UInt64
        public var completionTokens: UInt64
        public var complete: Bool
        public var available: Bool

        public var totalMicroUsd: UInt64 {
            let (sum, ov) = workMicroUsd.addingReportingOverflow(baseRewardMicroUsd)
            return ov ? .max : sum
        }

        public init(
            id: String,
            workMicroUsd: UInt64 = 0,
            baseRewardMicroUsd: UInt64 = 0,
            jobs: UInt64 = 0,
            promptTokens: UInt64 = 0,
            completionTokens: UInt64 = 0,
            complete: Bool = true,
            available: Bool = true
        ) {
            self.id = id
            self.workMicroUsd = workMicroUsd
            self.baseRewardMicroUsd = baseRewardMicroUsd
            self.jobs = jobs
            self.promptTokens = promptTokens
            self.completionTokens = completionTokens
            self.complete = complete
            self.available = available
        }

        private enum CodingKeys: String, CodingKey {
            case id, workMicroUsd, baseRewardMicroUsd, jobs, promptTokens, completionTokens, complete, available
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            workMicroUsd = c.flexUInt64(.workMicroUsd) ?? 0
            baseRewardMicroUsd = c.flexUInt64(.baseRewardMicroUsd) ?? 0
            jobs = c.flexUInt64(.jobs) ?? 0
            promptTokens = c.flexUInt64(.promptTokens) ?? 0
            completionTokens = c.flexUInt64(.completionTokens) ?? 0
            complete = (try? c.decode(Bool.self, forKey: .complete)) ?? true
            available = (try? c.decode(Bool.self, forKey: .available)) ?? true
        }
    }

    public struct Totals: Decodable, Equatable, Sendable {
        public var workMicroUsd: UInt64
        public var baseRewardMicroUsd: UInt64
        public var jobs: UInt64
        public var promptTokens: UInt64
        public var completionTokens: UInt64

        public var totalMicroUsd: UInt64 {
            let (sum, ov) = workMicroUsd.addingReportingOverflow(baseRewardMicroUsd)
            return ov ? .max : sum
        }

        public init(
            workMicroUsd: UInt64 = 0,
            baseRewardMicroUsd: UInt64 = 0,
            jobs: UInt64 = 0,
            promptTokens: UInt64 = 0,
            completionTokens: UInt64 = 0
        ) {
            self.workMicroUsd = workMicroUsd
            self.baseRewardMicroUsd = baseRewardMicroUsd
            self.jobs = jobs
            self.promptTokens = promptTokens
            self.completionTokens = completionTokens
        }

        private enum CodingKeys: String, CodingKey {
            case workMicroUsd, baseRewardMicroUsd, jobs, promptTokens, completionTokens
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            workMicroUsd = c.flexUInt64(.workMicroUsd) ?? 0
            baseRewardMicroUsd = c.flexUInt64(.baseRewardMicroUsd) ?? 0
            jobs = c.flexUInt64(.jobs) ?? 0
            promptTokens = c.flexUInt64(.promptTokens) ?? 0
            completionTokens = c.flexUInt64(.completionTokens) ?? 0
        }
    }

    public var window: String?
    public var asOf: String?
    public var historyComplete: Bool?
    public var days: [Day]
    public var totals: Totals?

    public init(
        window: String? = "7d",
        asOf: String? = nil,
        historyComplete: Bool? = true,
        days: [Day] = [],
        totals: Totals? = nil
    ) {
        self.window = window
        self.asOf = asOf
        self.historyComplete = historyComplete
        self.days = days
        self.totals = totals
    }
}

public struct DarkbloomRequestHistory: Decodable, Equatable, Sendable {
    public struct Record: Decodable, Equatable, Sendable, Identifiable {
        public var id: String
        public var model: String
        public var outcome: String
        public var startedAt: Double?
        public var completedAt: Double?
        public var settledAt: Double?
        public var inputTokens: Int
        public var outputTokens: Int
        public var durationMs: Int?
        public var earningsMicroUsd: UInt64?

        public init(
            id: String,
            model: String,
            outcome: String,
            startedAt: Double? = nil,
            completedAt: Double? = nil,
            settledAt: Double? = nil,
            inputTokens: Int = 0,
            outputTokens: Int = 0,
            durationMs: Int? = nil,
            earningsMicroUsd: UInt64? = nil
        ) {
            self.id = id
            self.model = model
            self.outcome = outcome
            self.startedAt = startedAt
            self.completedAt = completedAt
            self.settledAt = settledAt
            self.inputTokens = inputTokens
            self.outputTokens = outputTokens
            self.durationMs = durationMs
            self.earningsMicroUsd = earningsMicroUsd
        }

        private enum CodingKeys: String, CodingKey {
            case id, model, outcome, startedAt, completedAt, settledAt, inputTokens, outputTokens, durationMs, earningsMicroUsd
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            model = try c.decode(String.self, forKey: .model)
            outcome = try c.decode(String.self, forKey: .outcome)
            startedAt = try? c.decode(Double.self, forKey: .startedAt)
            completedAt = try? c.decode(Double.self, forKey: .completedAt)
            settledAt = try? c.decode(Double.self, forKey: .settledAt)
            inputTokens = c.flexInt(.inputTokens) ?? 0
            outputTokens = c.flexInt(.outputTokens) ?? 0
            durationMs = c.flexInt(.durationMs)
            earningsMicroUsd = c.flexUInt64(.earningsMicroUsd)
        }
    }

    public var observedAt: Double?
    public var records: [Record]

    public init(observedAt: Double? = nil, records: [Record] = []) {
        self.observedAt = observedAt
        self.records = records
    }
}

public struct DarkbloomCooling: Decodable, Equatable, Sendable {
    public struct Fan: Decodable, Equatable, Sendable, Identifiable {
        public var name: String
        public var rpm: Double
        public var maxRpm: Double

        public var id: String {
            let safeMax = maxRpm.isFinite && maxRpm >= 0 && maxRpm < 1_000_000 ? Int(maxRpm) : 0
            return "\(name)-\(safeMax)"
        }

        public init(name: String, rpm: Double, maxRpm: Double) {
            self.name = name
            self.rpm = rpm
            self.maxRpm = maxRpm
        }
    }

    public var supported: Bool
    public var enabled: Bool?
    public var controlAvailable: Bool?
    public var mode: String
    public var temperature: Double?
    public var speed: Int?
    public var threshold: Int?
    public var fans: [Fan]
    public var error: String?

    public init(
        supported: Bool = false,
        enabled: Bool? = nil,
        controlAvailable: Bool? = nil,
        mode: String = "automatic",
        temperature: Double? = nil,
        speed: Int? = nil,
        threshold: Int? = nil,
        fans: [Fan] = [],
        error: String? = nil
    ) {
        self.supported = supported
        self.enabled = enabled
        self.controlAvailable = controlAvailable
        self.mode = mode
        self.temperature = temperature
        self.speed = speed
        self.threshold = threshold
        self.fans = fans
        self.error = error
    }
}
