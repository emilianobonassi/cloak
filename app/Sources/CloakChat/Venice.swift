import Foundation
import Security

public enum CloakRandom {
    public static func bytes(_ count: Int) -> [UInt8] {
        var b = [UInt8](repeating: 0, count: count)
        let status = SecRandomCopyBytes(kSecRandomDefault, count, &b)
        precondition(status == errSecSuccess, "SecRandomCopyBytes failed: \(status)")
        return b
    }
}

public struct VeniceRequest: Sendable, Equatable {
    public let method: String, url: URL, headers: [String: String], body: Data?
    public init(method: String, url: URL, headers: [String: String], body: Data?) { self.method = method; self.url = url; self.headers = headers; self.body = body }
}

extension VeniceRequest: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "\(method) \(url.path)" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: ["request": description]) }
}

public struct VeniceResponse: Sendable {
    public let status: Int, headers: [String: String], body: AsyncThrowingStream<Data, any Error>
    public init(status: Int, headers: [String: String], body: AsyncThrowingStream<Data, any Error>) { self.status = status; self.headers = headers; self.body = body }
}

public struct VeniceUnreachable: Error, Sendable {
    public let sent: Bool
    public init(sent: Bool) { self.sent = sent }
}

public typealias VeniceTransport = @Sendable (VeniceRequest) async throws(VeniceUnreachable) -> VeniceResponse
public enum VeniceAuth: Sendable { case key(String), wallet(VeniceSigner) }

extension VeniceAuth: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { switch self { case .key: "key"; case .wallet: "wallet" } }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: ["auth": description]) }
}

public enum VeniceTier: String, Codable, Sendable, CaseIterable {
    case anonymous, `private`, tee
    public var name: String { switch self { case .anonymous: "Anonymous"; case .private: "Private"; case .tee: "TEE" } }
    public var about: String {
        switch self {
        case .anonymous: "Venice's word for this model. Venice sends your messages to the model's own company without your Venice account. That company can read them and may keep them."
        case .private: "Venice's word for this model. Venice says the model keeps nothing once it answers, by contract. Venice and the model's host can still read your messages, and Cloak cannot check what they keep."
        case .tee: "Venice's word for this model. Venice says the model runs in sealed hardware that can prove what it runs, and keeps nothing once it answers. Cloak does not check that proof, and Venice can still read your messages on their way in."
        }
    }
    public var isVenicePrivate: Bool { self != .anonymous }
}

public struct VeniceModel: Sendable, Equatable, Identifiable {
    public struct Capabilities: Sendable, Equatable {
        public let functionCalling, reasoning, vision, code: Bool

        public init(functionCalling: Bool = false, reasoning: Bool = false, vision: Bool = false, code: Bool = false) {
            self.functionCalling = functionCalling
            self.reasoning = reasoning
            self.vision = vision
            self.code = code
        }
    }

    public let id, name: String
    public let tier: VeniceTier
    public let offline, remapped: Bool
    public let context: Int
    public let input, output: Decimal
    public let createdAt: Date?
    public let capabilities: Capabilities

    public init(
        id: String, name: String, tier: VeniceTier, offline: Bool, remapped: Bool,
        context: Int, input: Decimal, output: Decimal, createdAt: Date? = nil, capabilities: Capabilities = Capabilities()
    ) {
        self.id = id
        self.name = name
        self.tier = tier
        self.offline = offline
        self.remapped = remapped
        self.context = context
        self.input = input
        self.output = output
        self.createdAt = createdAt
        self.capabilities = capabilities
    }
}

public struct VeniceChat: Codable, Sendable, Equatable {
    public enum Pays: String, Codable, Sendable, CaseIterable { case wallet, key }
    public let model: String, tier: VeniceTier, pays: Pays

    public init(model: String, tier: VeniceTier, pays: Pays = .wallet) { self.model = model; self.tier = tier; self.pays = pays }
    enum CodingKeys: String, CodingKey { case model, tier, pays }
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        model = try c.decode(String.self, forKey: .model); tier = try c.decode(VeniceTier.self, forKey: .tier); pays = try c.decodeIfPresent(Pays.self, forKey: .pays) ?? .wallet
    }

    func check(in models: [VeniceModel]) throws(VeniceStop) {
        guard let m = models.first(where: { $0.id == self.model }), !m.remapped else { throw VeniceStop(.gone, sent: false, "the model is not listed, or Venice may answer for it from another") }
        guard m.tier == tier else { throw VeniceStop(.tierChanged, sent: false, "listed as \(m.tier.rawValue)") }
        guard !m.offline else { throw VeniceStop(.busy, sent: false, "listed as offline") }
    }
}

public struct VeniceAccount: Sendable, Equatable {
    public struct ModelRateLimit: Sendable, Equatable {
        public let model: String, requestsPerMinute: Int?, requestsPerDay: Int?, tokensPerMinute: Int?, tokensPerDay: Int?
        public init(model: String, requestsPerMinute: Int? = nil, requestsPerDay: Int? = nil, tokensPerMinute: Int? = nil, tokensPerDay: Int? = nil) {
            self.model = model; self.requestsPerMinute = requestsPerMinute; self.requestsPerDay = requestsPerDay; self.tokensPerMinute = tokensPerMinute; self.tokensPerDay = tokensPerDay
        }
    }

    public let usd: Decimal?, diem: Decimal?, bundledCredits: Decimal?, canSpend: Bool
    public let nextEpochBegins: Date?, keyExpiration: Date?, rateLimits: [ModelRateLimit], checkedAt: Date?

    public init(
        usd: Decimal?, diem: Decimal?, canSpend: Bool, bundledCredits: Decimal? = nil,
        nextEpochBegins: Date? = nil, keyExpiration: Date? = nil, rateLimits: [ModelRateLimit] = [], checkedAt: Date? = nil
    ) {
        self.usd = usd; self.diem = diem; self.bundledCredits = bundledCredits; self.canSpend = canSpend
        self.nextEpochBegins = nextEpochBegins; self.keyExpiration = keyExpiration; self.rateLimits = rateLimits; self.checkedAt = checkedAt
    }

    public func isExpired(at now: Date = .now) -> Bool { keyExpiration.map { $0 <= now } ?? false }
    public var hasPositiveCredit: Bool { (diem ?? 0) > 0 || (usd ?? 0) > 0 || (bundledCredits ?? 0) > 0 }
    public var allReportedBalancesZero: Bool { let r = [diem, usd, bundledCredits].compactMap { $0 }; return !r.isEmpty && r.allSatisfy { $0 <= 0 } }
    public func isUsable(at now: Date = .now) -> Bool { canSpend && !isExpired(at: now) }

    public func nextRefreshText(now: Date = .now) -> String? {
        guard let nextEpochBegins else { return nil }
        let seconds = nextEpochBegins.timeIntervalSince(now); if seconds <= 60 { return "Refreshing now" }
        let mins = Int((seconds / 60).rounded(.up)), hours = mins / 60, remMins = mins % 60
        if hours >= 24 {
            let days = hours / 24, remH = hours % 24, d = "\(days) \(days == 1 ? "day" : "days")"
            return remH > 0 ? "In \(d) \(remH) \(remH == 1 ? "hour" : "hours")" : "In \(d)"
        }
        if hours >= 1 { let h = "\(hours) \(hours == 1 ? "hour" : "hours")"; return remMins >= 10 ? "In \(h) \(remMins) min" : "In \(h)" }
        return "In \(mins) \(mins == 1 ? "minute" : "minutes")"
    }
}

public struct VeniceCost: Codable, Sendable, Equatable {
    public let usd: Decimal?, diem: Decimal?
    public init(usd: Decimal?, diem: Decimal?) { self.usd = usd; self.diem = diem }
    public var hasReportedComponent: Bool { usd != nil || diem != nil }
    public var computeValueUSD: Decimal? { hasReportedComponent ? max(Decimal(0), usd ?? 0) + max(Decimal(0), diem ?? 0) : nil }
    public var diemMicroUnits: UInt64? { diem.flatMap { $0 > 0 ? Self.microUnits(from: $0) : nil } }
    public var usdMicroUnits: UInt64? { usd.flatMap { $0 > 0 ? Self.microUnits(from: $0) : nil } }
    public var totalComputeMicroUSD: UInt64? { computeValueUSD.map(Self.microUnits(from:)) }

    public var formattedSummary: String {
        let d = diem ?? 0, u = usd ?? 0
        if d > 0 && u > 0 { return "\(Self.formatDIEM(d)) DIEM + \(Self.formatUSD(u)) USD/bundled credits" }
        if d > 0 { return "\(Self.formatDIEM(d)) DIEM (\(Self.formatUSD(d)) compute value)" }
        if u > 0 { return "\(Self.formatUSD(u)) USD/bundled credits" }
        return hasReportedComponent ? "$0.00 reported" : "Usage cost not reported"
    }

    public static func parse(fromCompletionJSON data: Data) -> VeniceCost? {
        struct Env: Decodable { struct Raw: Decodable { let usd: Decimal?; let diem: Decimal? }; let cost: Raw? }
        guard let raw = try? JSONDecoder().decode(Env.self, from: data).cost else { return nil }
        let parsed = VeniceCost(usd: raw.usd, diem: raw.diem); return parsed.hasReportedComponent ? parsed : nil
    }

    private static func microUnits(from decimal: Decimal) -> UInt64 { UnifiedBalanceSummary.microUSD(fromDecimal: decimal) }

    public static func formatDIEM(_ value: Decimal) -> String { value.formatted(.number.precision(.fractionLength(2...4))) }
    public static func formatUSD(_ value: Decimal) -> String {
        (value > 0 && value < Decimal(string: "0.01")!) ? "$\(value.formatted(.number.precision(.fractionLength(2...6))))" : value.formatted(.currency(code: "USD"))
    }
}

public struct VeniceAnswer: Sendable, Equatable {
    public let text: String, finish: String, promptTokens: Int?, answerTokens: Int?, cost: Decimal?, usageCost: VeniceCost?, balance: Decimal?
    public init(text: String, finish: String, promptTokens: Int?, answerTokens: Int?, cost: Decimal?, usageCost: VeniceCost? = nil, balance: Decimal?) {
        self.text = text; self.finish = finish; self.promptTokens = promptTokens; self.answerTokens = answerTokens
        self.usageCost = usageCost ?? cost.map { VeniceCost(usd: $0, diem: nil) }; self.cost = cost ?? usageCost?.usd; self.balance = balance
    }
}

public struct VeniceStop: Error, Sendable, Equatable {
    public enum Kind: String, Sendable, CaseIterable {
        case key, keychain, signIn, signing, noBalance, spendLimit, notUSDC, belowLeast, paymentRefused
        case rateLimit, gone, tierChanged, otherModel, refused, torExitBlocked, tooLong, busy, unreachable, failed, cancelled
        public var title: String { copy.0 }
        public var words: String { copy.1 }

        private var copy: (String, String) {
            switch self {
            case .key: ("Key refused", "Venice turned down your key. Check it in Funds.")
            case .keychain: ("Keychain unavailable", "Cloak couldn't read your Venice credentials from this Mac's keychain.")
            case .signIn: ("Sign-in refused", "Venice turned down the wallet's sign-in. Send again.")
            case .signing: ("Not signed", "Cloak could not sign for the wallet. Send again.")
            case .noBalance: ("No funds", "Your Venice balance is too low. Add funds, then send again.")
            case .spendLimit: ("Spend limit", "Your key reached the spending limit set on it at Venice.")
            case .notUSDC: ("Wrong asset", "Venice no longer accepts USDC on Base for top-ups. Don't send funds.")
            case .belowLeast: ("Amount too small", "Enter at least Venice's minimum top-up amount.")
            case .paymentRefused: ("Not paid", "Venice did not take the payment. Check the wallet's USDC on Base, then try again.")
            case .rateLimit: ("Try later", "Venice is limiting requests. Wait a minute, then send again.")
            case .gone: ("Model gone", "Venice no longer offers this chat's model. Start a new chat.")
            case .tierChanged: ("Tier changed", "Venice changed this model's tier since the chat began. Start a new chat.")
            case .otherModel: ("Other model", "Venice answered from a different model, so the answer is not shown.")
            case .refused: ("Refused", "Venice refused this request. Check your key or model access in Funds.")
            case .torExitBlocked: ("Tor exit blocked", "Venice's firewall blocked this Tor exit node. Send again to switch to a fresh Tor circuit.")
            case .tooLong: ("Too long", "This chat is too long for its model. Start a new chat.")
            case .busy: ("Busy", "This model is busy or offline at Venice. Send again in a minute.")
            case .unreachable: ("Tor connection failed", "Tor couldn't reach Venice (slow or dropped Tor circuit). Send again for a fresh circuit.")
            case .failed: ("No answer over Tor", "No complete answer came back over Tor. Send again for a fresh Tor circuit.")
            case .cancelled: ("Stopped", "You stopped this message.")
            }
        }
    }

    public let kind: Kind, sent: Bool, text: String
    public init(_ kind: Kind, sent: Bool, _ text: String) { self.kind = kind; self.sent = sent; self.text = text }

    public var isDefinitePreCharge: Bool {
        if !sent { return true }
        switch kind {
        case .key, .signIn, .keychain, .signing, .noBalance, .spendLimit, .notUSDC, .belowLeast,
             .paymentRefused, .refused, .torExitBlocked, .gone, .tierChanged, .rateLimit:
            return true
        case .otherModel, .tooLong, .busy, .unreachable, .failed, .cancelled:
            return false
        }
    }

    static func answered(_ status: Int, _ body: Data, auth: VeniceAuth?) -> VeniceStop {
        let failure = VeniceFailure(body)
        let refusedAuth: Kind = switch auth { case .key?: .key; case .wallet?: .signIn; case nil: .failed }
        let waf = (520...526).contains(status) || (status == 403 && failure.code == nil && !failure.challenge && {
            let p = String(decoding: body.prefix(512), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return p.hasPrefix("<!doctype") || p.hasPrefix("<html") || p.contains("cloudflare") || p.contains("just a moment")
        }())
        let kind: Kind = if waf { .torExitBlocked } else {
            switch (status, failure.code) {
            case (401, .proOnly?): .refused; case (401, _): refusedAuth
            case (402, _) where failure.challenge: refusedAuth; case (402, .usdLimit?), (402, .diemLimit?): .spendLimit
            case (402, _): .noBalance; case (403, _): .refused; case (404, _), (400, .invalidModel?): .gone
            case (413, _), (400, .tooManyTokens?), (400, .contextLength?): .tooLong; case (429, .overloaded?), (503, _): .busy
            case (429, _): .rateLimit; default: .failed
            }
        }
        return VeniceStop(kind, sent: true, "status \(status)" + (failure.code.map { " \($0.rawValue)" } ?? "") + (failure.challenge ? " asking for credentials" : ""))
    }

    static func midway(_ code: VeniceCode?) -> VeniceStop {
        let kind: Kind = switch code { case .overloaded?, .atCapacity?, .offline?: .busy; case .tooManyTokens?, .contextLength?: .tooLong; default: .failed }
        return VeniceStop(kind, sent: true, "error in the stream" + (code.map { " \($0.rawValue)" } ?? ""))
    }
}

struct VeniceFailure: Decodable {
    let code: VeniceCode?, challenge: Bool
    enum Keys: String, CodingKey { case code, error, authOptions }
    init(_ body: Data) { self = (try? JSONDecoder().decode(Self.self, from: body)) ?? VeniceFailure(code: nil, challenge: false) }
    private init(code: VeniceCode?, challenge: Bool) { self.code = code; self.challenge = challenge }
    init(from decoder: any Decoder) throws {
        let top = try decoder.container(keyedBy: Keys.self), inner = try? top.nestedContainer(keyedBy: Keys.self, forKey: .error)
        let text = (try? top.decode(String.self, forKey: .code)) ?? (try? inner?.decode(String.self, forKey: .code))
        code = text.flatMap(VeniceCode.init(rawValue:)); challenge = top.contains(.authOptions)
    }
}

enum VeniceCode: String, Sendable {
    case proOnly = "PRO_ONLY_MODEL", usdLimit = "API_KEY_USD_SPEND_LIMIT_EXCEEDED", diemLimit = "API_KEY_DIEM_SPEND_LIMIT_EXCEEDED"
    case invalidModel = "INVALID_MODEL", tooManyTokens = "TOO_MANY_TOKENS", contextLength = "context_length_exceeded"
    case overloaded = "MODEL_OVERLOADED", atCapacity = "MODEL_AT_CAPACITY", offline = "MODEL_OFFLINE"
}

public struct Venice: Sendable {
    public let auth: VeniceAuth
    let transport: VeniceTransport, now: @Sendable () -> Date, random: @Sendable (_ count: Int) -> [UInt8]
    static let base = "https://api.venice.ai/api/v1/"

    public init(auth: VeniceAuth, transport: @escaping VeniceTransport) {
        self.init(auth: auth, transport: transport, now: Date.init, random: CloakRandom.bytes)
    }
    init(auth: VeniceAuth, transport: @escaping VeniceTransport, now: @escaping @Sendable () -> Date, random: @escaping @Sendable (_ count: Int) -> [UInt8]) {
        self.auth = auth; self.transport = transport; self.now = now; self.random = random
    }

    public static func models(transport: VeniceTransport) async throws(VeniceStop) -> [VeniceModel] {
        let res = try await carry(VeniceRequest(method: "GET", url: URL(string: base + "models?type=text")!, headers: [:], body: nil), transport)
        let body = try await whole(res); guard res.status == 200 else { throw VeniceStop.answered(res.status, body, auth: nil) }
        do { return try JSONDecoder().decode(Listed.self, from: body).models } catch { throw VeniceStop(.failed, sent: true, "the model list did not read") }
    }

    public func account() async throws(VeniceStop) -> VeniceAccount {
        let checkedAt = now()
        switch auth {
        case .key:
            let res = try await Self.carry(try await request("GET", "api_keys/rate_limits"), transport), body = try await Self.whole(res)
            guard res.status == 200 else { throw VeniceStop.answered(res.status, body, auth: auth) }
            struct Limits: Decodable {
                struct Balances: Decodable { let USD: Decimal?, DIEM: Decimal?, BUNDLED_CREDITS: Decimal? }
                struct LossyRateLimit: Decodable {
                    struct LimitVal: Decodable { let type: String, amount: Int? }
                    struct Raw: Decodable { let apiModelId: String, rateLimits: [LimitVal]? }
                    let entry: VeniceAccount.ModelRateLimit?
                    init(from decoder: any Decoder) throws {
                        guard let raw = try? Raw(from: decoder) else { entry = nil; return }
                        var rpm: Int?, rpd: Int?, tpm: Int?, tpd: Int?
                        for item in raw.rateLimits ?? [] {
                            switch item.type.uppercased() { case "RPM": rpm = item.amount; case "RPD": rpd = item.amount; case "TPM": tpm = item.amount; case "TPD": tpd = item.amount; default: break }
                        }
                        entry = VeniceAccount.ModelRateLimit(model: raw.apiModelId, requestsPerMinute: rpm, requestsPerDay: rpd, tokensPerMinute: tpm, tokensPerDay: tpd)
                    }
                }
                struct Account: Decodable { let accessPermitted: Bool, balances: Balances?, nextEpochBegins: String?, keyExpiration: String?, rateLimits: [LossyRateLimit]? }
                let data: Account
            }
            guard let acc = try? JSONDecoder().decode(Limits.self, from: body).data else { throw VeniceStop(.failed, sent: true, "the key's account did not read") }
            return VeniceAccount(usd: acc.balances?.USD, diem: acc.balances?.DIEM, canSpend: acc.accessPermitted, bundledCredits: acc.balances?.BUNDLED_CREDITS,
                                 nextEpochBegins: acc.nextEpochBegins.flatMap(Self.parseISO8601), keyExpiration: acc.keyExpiration.flatMap(Self.parseISO8601),
                                 rateLimits: (acc.rateLimits ?? []).compactMap(\.entry), checkedAt: checkedAt)
        case .wallet(let signer):
            let res = try await Self.carry(try await request("GET", "x402/balance/\(signer.address)"), transport), body = try await Self.whole(res)
            guard res.status == 200 else { throw VeniceStop.answered(res.status, body, auth: auth) }
            struct Balance: Decodable { struct W: Decodable { let balanceUsd: Decimal, canConsume: Bool }; let data: W }
            guard let w = try? JSONDecoder().decode(Balance.self, from: body).data else { throw VeniceStop(.failed, sent: true, "the wallet's balance did not read") }
            return VeniceAccount(usd: w.balanceUsd, diem: nil, canSpend: w.canConsume, checkedAt: checkedAt)
        }
    }

    static func parseISO8601(_ raw: String) -> Date? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines); guard !trimmed.isEmpty else { return nil }
        for opts: ISO8601DateFormatter.Options in [[.withInternetDateTime, .withFractionalSeconds], [.withInternetDateTime]] {
            let f = ISO8601DateFormatter(); f.formatOptions = opts; if let d = f.date(from: trimmed) { return d }
        }
        return nil
    }

    public func ask(_ chat: VeniceChat, turn: UUID, in conversation: Conversation, cachedModels: [VeniceModel]? = nil, partial: @Sendable (String) -> Void) async throws(VeniceStop) -> VeniceAnswer {
        let models = if let cachedModels { cachedModels } else { try await Self.models(transport: transport) }
        try chat.check(in: models)
        guard let messages = Remote.messages(for: turn, in: conversation) else { throw VeniceStop(.failed, sent: false, "the turn is not in the conversation") }
        let res = try await Self.carry(try await request("POST", "chat/completions", body: Self.body(model: chat.model, messages: messages)), transport)
        guard res.status == 200 else { throw VeniceStop.answered(res.status, try await Self.whole(res), auth: auth) }
        return try await Self.read(res, model: chat.model, partial: partial)
    }

    public static func prepareDoorBody(_ body: Data, stream: Bool) throws(VeniceStop) -> Data {
        guard var root = try? JSONSerialization.jsonObject(with: body) as? [String: Any] else {
            throw VeniceStop(.failed, sent: false, "request body did not read as JSON")
        }
        root["stream"] = stream
        if stream, root["stream_options"] == nil { root["stream_options"] = ["include_usage": true] }
        var vp = (root["venice_parameters"] as? [String: Any]) ?? [:]
        if vp["include_venice_system_prompt"] == nil { vp["include_venice_system_prompt"] = false }
        vp["enable_web_search"] = "off"
        root["venice_parameters"] = vp
        guard let outbound = try? JSONSerialization.data(withJSONObject: root, options: [.withoutEscapingSlashes]) else {
            throw VeniceStop(.failed, sent: false, "request body could not be encoded")
        }
        return outbound
    }

    public func complete(body: Data) async throws(VeniceStop) -> Data {
        let req = try await request("POST", "chat/completions", body: try Self.prepareDoorBody(body, stream: false))
        let res = try await Self.carry(req, transport)
        let resBody = try await Self.whole(res)
        guard res.status == 200 else { throw VeniceStop.answered(res.status, resBody, auth: auth) }
        return resBody
    }

    public func stream(
        body: Data,
        onHeaders: @Sendable ([String: String], Bool) async -> Void,
        onChunk: @Sendable (Data) async throws -> Void
    ) async throws -> [String: String] {
        let req = try await request(
            "POST", "chat/completions",
            body: try Self.prepareDoorBody(body, stream: true),
            extraHeaders: ["accept": "text/event-stream, application/json"]
        )
        let res = try await Self.carry(req, transport)
        guard res.status == 200 else { throw VeniceStop.answered(res.status, try await Self.whole(res), auth: auth) }
        let ct = res.headers.first { $0.key.lowercased() == "content-type" }?.value.lowercased() ?? ""
        await onHeaders(res.headers, ct.hasPrefix("application/json"))
        do {
            for try await piece in res.body {
                guard !Task.isCancelled else { throw VeniceStop(.cancelled, sent: true, "cancelled while reading") }
                try await onChunk(piece)
            }
        } catch let stop as VeniceStop { throw stop }
        catch {
            if Task.isCancelled { throw VeniceStop(.cancelled, sent: true, "cancelled while reading") }
            throw error
        }
        return res.headers
    }

    static func body(model: String, messages: [[String: String]]) -> Data {
        struct Body: Encodable {
            struct Params: Encodable {
                let include_venice_system_prompt = false
                let strip_thinking_response = true
                let enable_web_search = "off"
            }
            struct StreamOptions: Encodable { let include_usage = true }
            let model: String
            let messages: [[String: String]]
            let stream = true
            let stream_options = StreamOptions()
            let venice_parameters = Params()
        }
        let enc = JSONEncoder()
        enc.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return try! enc.encode(Body(model: model, messages: messages))
    }

    func request(
        _ method: String, _ path: String, body: Data? = nil, extraHeaders: [String: String] = [:]
    ) async throws(VeniceStop) -> VeniceRequest {
        let url = URL(string: Self.base + path)!
        var headers = extraHeaders
        if body != nil { headers["content-type"] = "application/json" }
        switch auth {
        case .key(let key): headers["authorization"] = "Bearer \(key)"
        case .wallet(let signer):
            headers["sign-in-with-x"] = try await VeniceWallet.signIn(
                for: url, signer: signer, now: now(), nonce: VeniceWallet.hex(random(16))
            )
        }
        return VeniceRequest(method: method, url: url, headers: headers, body: body)
    }

    static func carry(_ request: VeniceRequest, _ transport: VeniceTransport) async throws(VeniceStop) -> VeniceResponse {
        try await StreamHTTP.carry(request, transport) { sent, cancelled, detail in
            VeniceStop(cancelled ? .cancelled : .unreachable, sent: sent, detail)
        }
    }

    static func whole(_ response: VeniceResponse) async throws(VeniceStop) -> Data {
        try await StreamHTTP.whole(response, maxBytes: 1 << 20) { kind, detail in
            switch kind { case .tooLarge: VeniceStop(.failed, sent: true, detail); case .cancelled: VeniceStop(.cancelled, sent: true, detail); case .broken: VeniceStop(.unreachable, sent: true, detail) }
        }
    }

    static func read(_ response: VeniceResponse, model: String, partial: @Sendable (String) -> Void) async throws(VeniceStop) -> VeniceAnswer {
        struct Chunk: Decodable {
            struct Choice: Decodable { struct Delta: Decodable { let content: String? }; let delta: Delta?; let finish_reason: String? }
            struct Usage: Decodable { let prompt_tokens: Int, completion_tokens: Int }
            struct Cost: Decodable { let usd: Decimal?, diem: Decimal? }
            struct Failure: Decodable { let code: String? }
            let model: String?, choices: [Choice]?, usage: Usage?, cost: Cost?, error: Failure?
        }
        let decoder = JSONDecoder()
        var events = Events(), text = "", finish: String?, usage: Chunk.Usage?, usageCost: VeniceCost?
        do {
            for try await piece in response.body {
                let batch: [String]
                do { batch = try events.addChecked(piece) } catch { throw VeniceStop(.failed, sent: true, "stream line exceeded safety limit") }
                for event in batch {
                    if event == "[DONE]" {
                        guard let finish, ["stop", "length"].contains(finish) else {
                            let named = finish.flatMap { ["tool_calls", "content_filter"].contains($0) ? $0 : nil }
                            throw VeniceStop(.failed, sent: true, "finish reason \(named ?? "missing or unknown")")
                        }
                        guard !text.unicodeScalars.allSatisfy(\.properties.isWhitespace) else { throw VeniceStop(.failed, sent: true, "no text") }
                        let balRaw = response.headers.first { $0.key.lowercased() == "x-balance-remaining" }?.value
                        return VeniceAnswer(text: text, finish: finish, promptTokens: usage?.prompt_tokens, answerTokens: usage?.completion_tokens,
                                            cost: usageCost?.computeValueUSD, usageCost: usageCost,
                                            balance: balRaw.flatMap { Decimal(string: $0, locale: Locale(identifier: "en_US_POSIX")) })
                    }
                    guard let chunk = try? decoder.decode(Chunk.self, from: Data(event.utf8)) else { throw VeniceStop(.failed, sent: true, "a chunk did not read") }
                    if let failure = chunk.error { throw VeniceStop.midway(failure.code.flatMap(VeniceCode.init(rawValue:))) }
                    guard chunk.model == nil || chunk.model == model else { throw VeniceStop(.otherModel, sent: true, "a chunk named another model") }
                    for choice in chunk.choices ?? [] {
                        if let c = choice.delta?.content, !c.isEmpty { text += c; partial(text) }
                        if let r = choice.finish_reason { finish = r }
                    }
                    if let used = chunk.usage { usage = used }
                    if let spent = chunk.cost { let p = VeniceCost(usd: spent.usd, diem: spent.diem); if p.hasReportedComponent { usageCost = p } }
                }
            }
        } catch let stop as VeniceStop { throw stop } catch {
            throw Task.isCancelled ? VeniceStop(.cancelled, sent: true, "cancelled while reading") : VeniceStop(.unreachable, sent: true, "the answer broke off")
        }
        guard !Task.isCancelled else { throw VeniceStop(.cancelled, sent: true, "cancelled while answering") }
        throw VeniceStop(.failed, sent: true, "the answer ended before [DONE]")
    }
}

struct Events {
    enum LimitError: Error { case lineTooLong }
    static let maxLineBytes = 1 << 20
    private var line = Data(), data: [String] = []
    mutating func add(_ bytes: Data) -> [String] { (try? addChecked(bytes)) ?? [] }
    mutating func addChecked(_ bytes: Data) throws(LimitError) -> [String] {
        var complete: [String] = [], cursor = bytes.startIndex
        while cursor < bytes.endIndex {
            let nl = bytes[cursor...].firstIndex(of: 0x0a), end = nl ?? bytes.endIndex
            guard line.count + bytes.distance(from: cursor, to: end) <= Self.maxLineBytes else { line.removeAll(); throw .lineTooLong }
            line.append(bytes[cursor..<end])
            guard let nl else { break }
            if line.last == 0x0d { line.removeLast() }
            let text = String(decoding: line, as: UTF8.self); line.removeAll(keepingCapacity: true)
            if text.isEmpty { if !data.isEmpty { complete.append(data.joined(separator: "\n")) }; data.removeAll() }
            else if text.hasPrefix("data:") { let v = text.dropFirst(5); data.append(String(v.hasPrefix(" ") ? v.dropFirst() : v)) }
            cursor = bytes.index(after: nl)
        }
        return complete
    }
}

enum StreamHTTP {
    enum ReadFailure { case tooLarge, cancelled, broken }

    static func carry<E: Error>(_ request: VeniceRequest, _ transport: VeniceTransport, makeError: (Bool, Bool, String) -> E) async throws(E) -> VeniceResponse {
        guard !Task.isCancelled else { throw makeError(false, true, "cancelled before sending") }
        do { return try await transport(request) } catch {
            throw makeError(error.sent, Task.isCancelled, Task.isCancelled ? "cancelled while waiting" : "the transport did not carry \(request)")
        }
    }

    static func whole<E: Error>(_ response: VeniceResponse, maxBytes: Int, makeError: (ReadFailure, String) -> E) async throws(E) -> Data {
        var body = Data()
        do {
            for try await piece in response.body {
                body += piece
                guard body.count <= maxBytes else { throw makeError(.tooLarge, "response exceeded \(maxBytes) bytes") }
            }
        } catch let stop as E { throw stop } catch {
            throw makeError(Task.isCancelled ? .cancelled : .broken, Task.isCancelled ? "cancelled while reading" : "the answer broke off")
        }
        guard !Task.isCancelled else { throw makeError(.cancelled, "cancelled while reading") }
        return body
    }
}

private struct Listed: Decodable {
    struct LossyEntry: Decodable { let entry: Entry?; init(from decoder: any Decoder) throws { entry = try? Entry(from: decoder) } }
    struct Entry: Decodable { let id: String, type: String, created: Double?, model_spec: Spec }
    struct Spec: Decodable {
        enum Privacy: String, Decodable { case `private`, anonymized }
        struct Capabilities: Decodable {
            let supportsTeeAttestation: Bool
            let supportsFunctionCalling: Bool?
            let supportsReasoning: Bool?
            let supportsVision: Bool?
            let optimizedForCode: Bool?
        }
        struct Pricing: Decodable { struct Price: Decodable { let usd: Decimal }; let input: Price, output: Price }
        struct Deprecation: Decodable { let autoRemap: Bool }
        let name: String, privacy: Privacy, offline: Bool, availableContextTokens: Int, capabilities: Capabilities, pricing: Pricing, deprecation: Deprecation?
    }
    let data: [LossyEntry]
    var models: [VeniceModel] {
        data.compactMap(\.entry).filter { $0.type == "text" }.map { e in
            let s = e.model_spec
            let c = s.capabilities
            let tier: VeniceTier = c.supportsTeeAttestation ? .tee : s.privacy == .private ? .private : .anonymous
            let caps = VeniceModel.Capabilities(
                functionCalling: c.supportsFunctionCalling ?? false,
                reasoning: c.supportsReasoning ?? false,
                vision: c.supportsVision ?? false,
                code: c.optimizedForCode ?? false
            )
            return VeniceModel(
                id: e.id, name: s.name, tier: tier, offline: s.offline,
                remapped: s.deprecation?.autoRemap ?? false, context: s.availableContextTokens,
                input: s.pricing.input.usd, output: s.pricing.output.usd,
                createdAt: e.created.flatMap(CloudModelFreshness.dateFromUnix),
                capabilities: caps
            )
        }
    }
}
