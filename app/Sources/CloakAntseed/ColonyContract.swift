import Foundation

/// One explicit service mapping for the built-in Antseed Colony worker.
public struct ColonyPlan: Codable, Equatable, Sendable {
    public enum Chain: String, Codable, CaseIterable, Sendable {
        case base = "base-mainnet", test = "base-sepolia"

        public var defaultChainId: UInt64 {
            switch self {
            case .base: 8453
            case .test: 84532
            }
        }
    }

    public var pool = "", service = "", pin = ""
    public var modelID = ""
    public var chain = Chain.base
    public var freePerHour = 0
    /// Optional operator-provided JSON-RPC URL (from a `.command` join file or custom devnet).
    public var customRPC = ""
    /// Optional operator-provided AntseedChannels contract override (`--channels 0x...`).
    public var channelsOverride = ""

    public init() {}

    enum CodingKeys: String, CodingKey {
        case pool, service, pin, modelID, chain, freePerHour, customRPC, channelsOverride
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        pool = try c.decodeIfPresent(String.self, forKey: .pool) ?? ""
        service = try c.decodeIfPresent(String.self, forKey: .service) ?? ""
        pin = try c.decodeIfPresent(String.self, forKey: .pin) ?? ""
        modelID = try c.decodeIfPresent(String.self, forKey: .modelID) ?? ""
        chain = try c.decodeIfPresent(Chain.self, forKey: .chain) ?? .base
        freePerHour = try c.decodeIfPresent(Int.self, forKey: .freePerHour) ?? 0
        customRPC = try c.decodeIfPresent(String.self, forKey: .customRPC) ?? ""
        channelsOverride = try c.decodeIfPresent(String.self, forKey: .channelsOverride) ?? ""
    }

    public var trimmedPool: String { pool.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var trimmedService: String { service.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var trimmedPin: String { pin.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var trimmedCustomRPC: String { customRPC.trimmingCharacters(in: .whitespacesAndNewlines) }
    public var trimmedChannelsOverride: String { channelsOverride.trimmingCharacters(in: .whitespacesAndNewlines) }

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

    public static func isLoopbackHost(_ host: String) -> Bool {
        ["localhost", "127.0.0.1", "[::1]", "::1"].contains(host.lowercased())
    }

    public static func isValidEthereumAddress(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.wholeMatch(of: /0x[A-Fa-f0-9]{40}/) != nil
            && trimmed.lowercased() != "0x" + String(repeating: "0", count: 40)
    }

    public var poolProblem: String? {
        let p = trimmedPool
        if p.isEmpty { return "Ask the pool operator for its public wss:// address and service name, or import a Join file." }
        guard !pool.contains(where: \.isNewline),
              let url = URLComponents(string: p, encodingInvalidCharacters: false),
              let host = url.host, !host.isEmpty, url.user == nil, url.password == nil,
              url.query == nil, url.fragment == nil, (1...65535).contains(url.port ?? 443),
              !p.contains("%"), !p.contains("\\"),
              url.scheme?.lowercased() == "wss" || (url.scheme?.lowercased() == "ws" && Self.isLoopbackHost(host)) else {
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

    public var rpcProblem: String? {
        let rpc = trimmedCustomRPC
        guard !rpc.isEmpty else { return nil }
        guard !customRPC.contains(where: \.isNewline),
              let url = URLComponents(string: rpc, encodingInvalidCharacters: false),
              let host = url.host, !host.isEmpty, url.user == nil, url.password == nil,
              url.fragment == nil,
              url.scheme?.lowercased() == "https" || (url.scheme?.lowercased() == "http" && Self.isLoopbackHost(host)) else {
            return "Custom RPC must be an https:// URL (or http:// on localhost)."
        }
        return nil
    }

    public var channelsProblem: String? {
        let ch = trimmedChannelsOverride
        guard !ch.isEmpty else { return nil }
        guard ch.wholeMatch(of: /0x[A-Fa-f0-9]{40}/) != nil else {
            return "Channels contract override must be a 40-character 0x address."
        }
        return nil
    }

    public func problem(model: AntseedLocalModel?) -> String? {
        if let poolProblem { return poolProblem }
        if let serviceProblem { return serviceProblem }
        if let pinProblem { return pinProblem }
        if let rpcProblem { return rpcProblem }
        if let channelsProblem { return channelsProblem }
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
        copy.pool = trimmedPool
        copy.service = trimmedService
        copy.pin = trimmedPin
        copy.customRPC = trimmedCustomRPC
        copy.channelsOverride = trimmedChannelsOverride
        return copy
    }

    /// Resolved JSON-RPC URLs for on-chain channel/pool verification.
    public var resolvedRPCURLs: [URL] {
        if !trimmedCustomRPC.isEmpty, let custom = URL(string: trimmedCustomRPC) {
            return [custom]
        }
        return ColonyContractConfig.defaultRPCURLs(for: chain)
    }

    /// Pure-data parser for Antseed `.command` join files or pasted CLI flags.
    /// Never executes shell code and rejects command substitution syntax in flag values.
    public static func parseJoinCommand(_ rawText: String) -> Result<ColonyJoinImport, ColonyJoinImportError> {
        let joined = rawText.replacingOccurrences(of: "\\\r\n", with: " ")
            .replacingOccurrences(of: "\\\n", with: " ")
        var tokens: [String] = []
        for rawLine in joined.components(separatedBy: .newlines) {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.isEmpty || line.hasPrefix("#") { continue }
            tokens.append(contentsOf: tokenizeShellLine(line))
        }
        guard !tokens.isEmpty else { return .failure(.empty) }

        var result = ColonyJoinImport()
        var idx = 0
        while idx < tokens.count {
            let tok = tokens[idx]
            func nextVal() -> String? {
                if let eq = tok.firstIndex(of: "=") { return String(tok[tok.index(after: eq)...]) }
                guard idx + 1 < tokens.count else { return nil }
                idx += 1
                return tokens[idx]
            }
            let flag = tok.split(separator: "=", maxSplits: 1).first.map(String.init) ?? tok
            switch flag {
            case "--pool":
                if let v = nextVal() { result.pool = v }
            case "--rpc":
                if let v = nextVal() { result.rpcURL = v }
            case "--channels":
                if let v = nextVal() { result.channelsOverride = v }
            case "--service":
                if let v = nextVal() { result.service = v }
            case "--services":
                if let v = nextVal(), let first = v.split(separator: ",").first {
                    let svc = first.split(separator: "=", maxSplits: 1).first.map(String.init) ?? String(first)
                    result.service = svc
                }
            case "--model":
                if let v = nextVal() { result.pin = v }
            case "--models":
                if let v = nextVal(), let first = v.split(separator: ",").first {
                    let parts = first.split(separator: "=", maxSplits: 1).map(String.init)
                    if parts.count == 2 {
                        if result.service == nil { result.service = parts[0] }
                        result.pin = parts[1]
                    }
                }
            case "--chain-id":
                if let v = nextVal() {
                    if v.lowercased().contains("sepolia") || v == "84532" { result.chain = .test }
                    else if v.lowercased().contains("base") || v == "8453" { result.chain = .base }
                }
            case "--free-per-hour":
                if let v = nextVal(), let n = Int(v), (0...10_000).contains(n) { result.freePerHour = n }
            case "--no-serve-free":
                result.freePerHour = 0
            default:
                if result.pool == nil,
                   (tok.hasPrefix("wss://") || tok.hasPrefix("ws://127.0.0.1") || tok.hasPrefix("ws://localhost")) {
                    result.pool = tok
                }
            }
            idx += 1
        }

        // Reject shell substitution markers in extracted values
        let extracted = [result.pool, result.rpcURL, result.channelsOverride, result.service, result.pin].compactMap { $0 }
        for val in extracted where val.contains("$(") || val.contains("`") || val.contains(";") || val.contains("|") {
            return .failure(.unsafeSyntax)
        }
        guard let poolRaw = result.pool?.trimmingCharacters(in: .whitespacesAndNewlines), !poolRaw.isEmpty else {
            return .failure(.missingPool)
        }
        var probe = ColonyPlan()
        probe.pool = poolRaw
        if let err = probe.poolProblem { return .failure(.invalidField(err)) }
        result.pool = poolRaw

        if let rpc = result.rpcURL?.trimmingCharacters(in: .whitespacesAndNewlines), !rpc.isEmpty {
            probe.customRPC = rpc
            if let err = probe.rpcProblem { return .failure(.invalidField(err)) }
            result.rpcURL = rpc
            if result.chain == nil, rpc.lowercased().contains("sepolia") { result.chain = .test }
        }
        if let ch = result.channelsOverride?.trimmingCharacters(in: .whitespacesAndNewlines), !ch.isEmpty {
            probe.channelsOverride = ch
            if let err = probe.channelsProblem { return .failure(.invalidField(err)) }
            result.channelsOverride = ch
            if result.chain == nil, ch.lowercased() == ColonyContractConfig.baseSepoliaChannels.lowercased() {
                result.chain = .test
            }
        }
        if let svc = result.service?.trimmingCharacters(in: .whitespacesAndNewlines), !svc.isEmpty {
            probe.service = svc
            if let err = probe.serviceProblem { return .failure(.invalidField(err)) }
            result.service = svc
        }
        if let pin = result.pin?.trimmingCharacters(in: .whitespacesAndNewlines), !pin.isEmpty {
            let cleanPin = pin.split(separator: "#", maxSplits: 1).first.map(String.init) ?? pin
            probe.pin = cleanPin
            if let err = probe.pinProblem { return .failure(.invalidField(err)) }
            result.pin = cleanPin
        }
        return .success(result)
    }

    private static func tokenizeShellLine(_ line: String) -> [String] {
        var out: [String] = []
        var cur = ""
        var quote: Character?
        var escaped = false
        for ch in line {
            if escaped {
                cur.append(ch)
                escaped = false
                continue
            }
            if ch == "\\" && quote != "'" {
                escaped = true
                continue
            }
            if let q = quote {
                if ch == q { quote = nil } else { cur.append(ch) }
                continue
            }
            if ch == "'" || ch == "\"" {
                quote = ch
            } else if ch.isWhitespace {
                if !cur.isEmpty {
                    out.append(cur)
                    cur = ""
                }
            } else {
                cur.append(ch)
            }
        }
        if !cur.isEmpty { out.append(cur) }
        return out
    }
}

public struct ColonyJoinImport: Equatable, Sendable {
    public var pool: String?
    public var rpcURL: String?
    public var channelsOverride: String?
    public var service: String?
    public var pin: String?
    public var chain: ColonyPlan.Chain?
    public var freePerHour: Int?
}

public enum ColonyJoinImportError: Error, LocalizedError, Equatable, Sendable {
    case empty
    case missingPool
    case unsafeSyntax
    case invalidField(String)

    public var errorDescription: String? {
        switch self {
        case .empty: "The file contains no join configuration."
        case .missingPool: "No wss:// pool address found in that Join file."
        case .unsafeSyntax: "Rejected unsupported shell expansion syntax inside the Join file."
        case .invalidField(let msg): msg
        }
    }
}

/// A service + pinned model checkpoint advertised in the pool's `welcome.models` map.
public struct ColonyOffer: Identifiable, Codable, Equatable, Hashable, Sendable {
    public static let maxOffers = 32
    public let service: String
    /// `repo@<40-hex-commit>`
    public let model: String
    public var id: String { "\(service)=\(model)" }

    public init(service: String, model: String) {
        self.service = service
        self.model = model
    }

    public var repository: String { model.split(separator: "@", maxSplits: 1).first.map(String.init) ?? model }
    public var displayName: String { repository.split(separator: "/").last.map(String.init) ?? repository }

    /// Conservative Apple Silicon RAM floor inferred from model family name when HF byte size is unavailable.
    public var estimatedMinMemoryGiB: Int? {
        let lower = "\(service) \(repository)".lowercased()
        if lower.contains("glm-5.3") || lower.contains("glm-4") || lower.contains("110g") { return 192 }
        if lower.contains("27b") || lower.contains("32b") || lower.contains("30b") { return 32 }
        if lower.contains("9b") || lower.contains("14b") || lower.contains("8b") { return 16 }
        if lower.contains("2b") || lower.contains("3b") || lower.contains("4b") { return 8 }
        return nil
    }

    public func fitsHostMemory(_ memoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory) -> Bool {
        guard let minGiB = estimatedMinMemoryGiB else { return true }
        let hostGiB = Int(memoryBytes / (1 << 30))
        return hostGiB >= minGiB
    }

    public static func offers(from pins: [String: String]) -> [ColonyOffer] {
        Array(pins.compactMap { service, pin -> ColonyOffer? in
            let clean = pin.split(separator: "#", maxSplits: 1).first.map(String.init) ?? pin
            guard clean.wholeMatch(of: /[A-Za-z0-9._\/-]+@[A-Fa-f0-9]{40}/) != nil else { return nil }
            return ColonyOffer(service: service, model: clean)
        }
        .sorted { $0.service < $1.service }
        .prefix(maxOffers))
    }

    /// Antseed's exact Apple Silicon RAM rule: weights <= max(memory/2, memory - 24 GiB).
    public static func fitsWeightBytes(_ bytes: UInt64, memory: UInt64 = ProcessInfo.processInfo.physicalMemory) -> Bool {
        let reserve: UInt64 = 24 << 30
        return bytes <= max(memory / 2, memory - min(memory, reserve))
    }
}

/// Pool-reported worker earnings and usage estimates (from `stats` frame, not on-chain balances).
public struct ColonyEstimate: Equatable, Sendable {
    public let today, week, total: String
    public let requests: Int
    public let outputTokens: Int
    public let connectedSecondsLast7Days: Int
    public let readAt: Date

    public init(
        today: String,
        week: String,
        total: String,
        requests: Int,
        outputTokens: Int = 0,
        connectedSecondsLast7Days: Int = 0,
        readAt: Date = .now
    ) {
        self.today = today
        self.week = week
        self.total = total
        self.requests = requests
        self.outputTokens = outputTokens
        self.connectedSecondsLast7Days = connectedSecondsLast7Days
        self.readAt = readAt
    }

    public init?(poolStats raw: [String: Any], readAt: Date = .now) {
        func units(_ key: String) -> UInt64? {
            if let s = raw[key] as? String { return UInt64(s) }
            if let n = raw[key] as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID() { return n.uint64Value }
            return nil
        }
        guard let d = units("earnedToday"), let w = units("earnedLast7Days"), let t = units("earnedTotal") else { return nil }
        self.today = Self.formatUSDC(d)
        self.week = Self.formatUSDC(w)
        self.total = Self.formatUSDC(t)
        self.requests = raw["requestsTotal"] as? Int ?? 0
        self.outputTokens = raw["outputTokensTotal"] as? Int ?? 0
        self.connectedSecondsLast7Days = raw["connectedSecondsLast7Days"] as? Int ?? 0
        self.readAt = readAt
    }

    public static func formatUSDC(_ baseUnits: UInt64) -> String {
        let whole = baseUnits / 1_000_000
        let frac = baseUnits % 1_000_000
        return String(format: "%llu.%06llu", whole, frac)
    }
}

/// Signed payout wallet link (`antseed-link:<base64url JSON>`) submitted by the owner on Base.
public struct ColonyPayoutLink: Codable, Equatable, Sendable {
    public let chainId: UInt64
    public let pool: String
    public let worker: String
    public let payout: String
    public let deadline: UInt64
    public let signature: String
    public let code: String

    public init(chainId: UInt64, pool: String, worker: String, payout: String, deadline: UInt64, signature: String, code: String) {
        self.chainId = chainId
        self.pool = pool
        self.worker = worker
        self.payout = payout
        self.deadline = deadline
        self.signature = signature
        self.code = code
    }
}

/// On-chain verification verdict for the joined pool's contract address.
public enum ColonyPoolCodeVerdict: Equatable, Sendable {
    case checking
    case verified
    case noContract
    case unverified(String)
    case unreadable

    public var isUnverifiedWarning: Bool {
        switch self {
        case .unverified, .noContract, .unreadable: true
        case .checking, .verified: false
        }
    }

    public var notice: String? {
        switch self {
        case .unverified: "Pool contract bytecode does not match a known AntseedColonyPool. Paid attribution will not clear unpaid answers."
        case .noContract:
            "This pool has no pool contract (typical for Free pools or direct sellers). Payout links and on-chain claims are unavailable."
        case .unreadable: "Could not read the pool contract over RPC yet. Paid requests are paused until verified."
        case .checking, .verified: nil
        }
    }
}

/// Honest macOS attestation posture reported in Colony `hello` / `attestation`.
public struct ColonyProtectionStatus: Equatable, Sendable {
    public let teamId: String?
    public let signingId: String?
    public let cdhash: String?
    public let sip: Bool
    public let hardenedRuntime: Bool
    public let debuggerDenied: Bool
    public let keyAppBound: Bool
    /// True only when serving through a confidential, team-signed engine with a valid execution witness.
    /// External/loopback OpenAI servers (`mlx-serve`, Ollama, LM Studio, `llama-server`) are `false`.
    public let engineConfidential: Bool

    public init(
        teamId: String?,
        signingId: String?,
        cdhash: String?,
        sip: Bool,
        hardenedRuntime: Bool,
        debuggerDenied: Bool,
        keyAppBound: Bool,
        engineConfidential: Bool
    ) {
        self.teamId = teamId
        self.signingId = signingId
        self.cdhash = cdhash
        self.sip = sip
        self.hardenedRuntime = hardenedRuntime
        self.debuggerDenied = debuggerDenied
        self.keyAppBound = keyAppBound
        self.engineConfidential = engineConfidential
    }

    public var hardened: Bool {
        engineConfidential && teamId != nil && hardenedRuntime && sip && debuggerDenied && keyAppBound
    }

    public var summary: String {
        if hardened { return "Hardened Mac attestation active (Secure Enclave key, SIP on, confidential engine)." }
        if teamId == nil { return "Development build: standard E2EE active; not attested as a hardened build." }
        if !sip { return "System Integrity Protection is off." }
        if !engineConfidential {
            let keyKind = keyAppBound ? "Secure Enclave" : "software"
            return "Built-in E2EE active (\(keyKind) key). Local model server runs without TensorFold execution witness, "
                + "so pools requiring hardened engine attestation may not route confidential-only jobs here."
        }
        return "Standard E2EE active (Secure Enclave key: \(keyAppBound ? "yes" : "no"))."
    }
}
