import Foundation

/// Tracks when dynamic cloud models first appeared (combining upstream `created` timestamps
/// with a persisted local first-seen ledger) so newly launched models show a calm `New` badge
/// for 7 days and expire automatically.
public enum CloudModelFreshness {
    /// Duration a newly launched or newly discovered cloud model displays a `New` badge.
    public static let badgeWindow: TimeInterval = 7 * 24 * 60 * 60
    /// Minimum plausible upstream Unix timestamp (2020-01-01T00:00:00Z).
    public static let minimumPlausibleTimestamp: TimeInterval = 1_577_836_800
    /// Maximum allowed forward clock skew on upstream `created` timestamps (24 hours).
    public static let maximumFutureSkew: TimeInterval = 24 * 60 * 60
    /// If a multi-model catalog stamps all models within this span, treat `created` as server-now noise.
    private static let uniformCatalogSpan: TimeInterval = 60

    public enum Source: String, Codable, Equatable, Sendable {
        case upstreamCreated
        case localFirstSeen
    }

    public struct Item: Equatable, Sendable {
        public let id: String
        public let createdAt: Date?
        public init(id: String, createdAt: Date? = nil) {
            self.id = id
            self.createdAt = createdAt
        }
    }

    public struct Badge: Equatable, Sendable {
        public let since: Date
        public let source: Source
        public let daysAgo: Int
        public let daysRemaining: Int

        public var tooltip: String {
            let remaining = daysRemaining == 1 ? "1 day" : "\(daysRemaining) days"
            let age = daysAgo <= 0 ? "today" : (daysAgo == 1 ? "1 day ago" : "\(daysAgo) days ago")
            switch source {
            case .upstreamCreated:
                return "New model (added \(age)) · badge clears in \(remaining)."
            case .localFirstSeen:
                return "New in this catalog (first seen \(age)) · badge clears in \(remaining)."
            }
        }
    }

    /// Parses an upstream OpenAI-compatible `created` or `created_at` JSON value.
    public static func parseTimestamp(_ raw: Any?) -> Date? {
        if let n = raw as? NSNumber {
            return dateFromUnix(n.doubleValue)
        }
        if let i = raw as? Int64 {
            return dateFromUnix(Double(i))
        }
        if let i = raw as? Int {
            return dateFromUnix(Double(i))
        }
        if let d = raw as? Double {
            return dateFromUnix(d)
        }
        if let s = raw as? String {
            let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
            if let numeric = Double(trimmed) {
                return dateFromUnix(numeric)
            }
            if let parsed = ISO8601DateFormatter().date(from: trimmed) {
                return dateFromUnix(parsed.timeIntervalSince1970)
            }
        }
        return nil
    }

    public static func dateFromUnix(_ raw: Double) -> Date? {
        guard raw.isFinite, raw > 0 else { return nil }
        // Normalize millisecond Unix epochs (e.g. 1_797_280_000_000) down to seconds.
        let seconds = raw > 10_000_000_000 ? raw / 1_000.0 : raw
        guard seconds >= minimumPlausibleTimestamp else { return nil }
        return Date(timeIntervalSince1970: seconds)
    }

    /// Returns whether the catalog's upstream `createdAt` dates appear genuine rather than
    /// a constant placeholder or current server wall-clock stamped identically onto every model.
    public static func hasReliableUpstreamTimestamps(_ items: [Item], now: Date) -> Bool {
        let valid = items.compactMap(\.createdAt).filter { isPlausible($0, now: now) }
        guard !valid.isEmpty else { return false }
        if valid.count < 3 { return true }
        guard let minDate = valid.min(), let maxDate = valid.max() else { return false }
        return maxDate.timeIntervalSince(minDate) > uniformCatalogSpan
    }

    public static func isPlausible(_ date: Date, now: Date) -> Bool {
        let ts = date.timeIntervalSince1970
        guard ts >= minimumPlausibleTimestamp else { return false }
        return date <= now.addingTimeInterval(maximumFutureSkew)
    }
}

/// Pure, Codable value-type ledger that tracks initial baseline seeding and first-seen dates
/// per dynamic cloud provider so models without upstream `created` dates still get a 7-day `New` badge.
public struct CloudModelFreshnessLedger: Codable, Equatable, Sendable {
    /// Sentinel value meaning a model was already present during the provider's initial baseline fetch.
    public static let baselineSentinel: TimeInterval = 0
    /// Maximum remembered model IDs per provider to bound persistence size.
    public static let maxEntriesPerProvider = 1_500

    public var seededProviders: Set<String>
    public var firstSeenByProvider: [String: [String: TimeInterval]]
    public var upstreamCreatedByProvider: [String: [String: TimeInterval]]

    public init(
        seededProviders: Set<String> = [],
        firstSeenByProvider: [String: [String: TimeInterval]] = [:],
        upstreamCreatedByProvider: [String: [String: TimeInterval]] = [:]
    ) {
        self.seededProviders = seededProviders
        self.firstSeenByProvider = firstSeenByProvider
        self.upstreamCreatedByProvider = upstreamCreatedByProvider
    }

    /// Records a live non-empty catalog snapshot for `provider`. Returns `true` if persisted state changed.
    @discardableResult
    public mutating func observe(provider: String, items: [CloudModelFreshness.Item], now: Date = .now) -> Bool {
        let key = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !key.isEmpty, !items.isEmpty else { return false }

        var changed = false
        let reliableUpstream = CloudModelFreshness.hasReliableUpstreamTimestamps(items, now: now)
        var upstreamMap = upstreamCreatedByProvider[key] ?? [:]
        var seenMap = firstSeenByProvider[key] ?? [:]
        let wasSeeded = seededProviders.contains(key)

        if !wasSeeded {
            seededProviders.insert(key)
            changed = true
        }

        let nowUnix = now.timeIntervalSince1970
        for item in items {
            let modelID = item.id.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !modelID.isEmpty else { continue }

            if reliableUpstream, let createdAt = item.createdAt, CloudModelFreshness.isPlausible(createdAt, now: now) {
                let ts = createdAt.timeIntervalSince1970
                if upstreamMap[modelID] != ts {
                    upstreamMap[modelID] = ts
                    changed = true
                }
            } else if !reliableUpstream, upstreamMap[modelID] != nil {
                // Provider switched to unreliable uniform timestamps; rely on local first-seen instead.
                upstreamMap.removeValue(forKey: modelID)
                changed = true
            }

            if seenMap[modelID] == nil {
                seenMap[modelID] = wasSeeded ? nowUnix : Self.baselineSentinel
                changed = true
            }
        }

        if seenMap.count > Self.maxEntriesPerProvider {
            let liveSet = Set(items.map { $0.id.trimmingCharacters(in: .whitespacesAndNewlines) })
            let removable = seenMap.keys.filter { !liveSet.contains($0) }
                .sorted { (seenMap[$0] ?? 0) < (seenMap[$1] ?? 0) }
            for stale in removable.prefix(seenMap.count - Self.maxEntriesPerProvider) {
                seenMap.removeValue(forKey: stale)
                upstreamMap.removeValue(forKey: stale)
                changed = true
            }
        }

        if changed {
            firstSeenByProvider[key] = seenMap
            if upstreamMap.isEmpty {
                upstreamCreatedByProvider.removeValue(forKey: key)
            } else {
                upstreamCreatedByProvider[key] = upstreamMap
            }
        }
        return changed
    }

    /// Evaluates whether `modelID` on `provider` should display a `New` badge at `now`.
    public func badge(
        provider: String,
        modelID: String,
        inlineCreatedAt: Date? = nil,
        now: Date = .now
    ) -> CloudModelFreshness.Badge? {
        let key = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let trimmedID = modelID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty, !trimmedID.isEmpty else { return nil }

        // Prefer reliable upstream `created` timestamp (works even on a brand-new install).
        if let storedTs = upstreamCreatedByProvider[key]?[trimmedID] {
            let created = Date(timeIntervalSince1970: storedTs)
            if let badge = Self.evaluateWindow(since: created, source: .upstreamCreated, now: now) {
                return badge
            }
            // Upstream timestamp is reliable and older than 7 days -> explicitly not new.
            return nil
        }

        if let inlineCreatedAt, CloudModelFreshness.isPlausible(inlineCreatedAt, now: now),
           upstreamCreatedByProvider[key] == nil,
           firstSeenByProvider[key]?[trimmedID] == nil {
            return Self.evaluateWindow(since: inlineCreatedAt, source: .upstreamCreated, now: now)
        }

        // Fall back to local first-seen ledger for providers without reliable `created` timestamps.
        guard let seenTs = firstSeenByProvider[key]?[trimmedID], seenTs > Self.baselineSentinel else {
            return nil
        }
        return Self.evaluateWindow(since: Date(timeIntervalSince1970: seenTs), source: .localFirstSeen, now: now)
    }

    private static func evaluateWindow(
        since: Date,
        source: CloudModelFreshness.Source,
        now: Date
    ) -> CloudModelFreshness.Badge? {
        let elapsed = now.timeIntervalSince(since)
        guard elapsed >= -CloudModelFreshness.maximumFutureSkew,
              elapsed <= CloudModelFreshness.badgeWindow else {
            return nil
        }
        let clampedElapsed = max(0, elapsed)
        let daysAgo = Int(clampedElapsed / 86_400.0)
        let remainingSeconds = max(1, CloudModelFreshness.badgeWindow - clampedElapsed)
        let daysRemaining = max(1, Int((remainingSeconds / 86_400.0).rounded(.up)))
        return CloudModelFreshness.Badge(since: since, source: source, daysAgo: daysAgo, daysRemaining: daysRemaining)
    }
}

/// Thread-safe persisted store wrapping `CloudModelFreshnessLedger` in `UserDefaults`.
public final class CloudModelFreshnessStore: @unchecked Sendable {
    public static let shared = CloudModelFreshnessStore()
    public static let defaultsKey = "sh.regents.cloak.cloudModelFreshnessLedger.v1"

    private let lock = NSLock()
    private let defaults: UserDefaults
    private var ledger: CloudModelFreshnessLedger

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        if let data = defaults.data(forKey: Self.defaultsKey),
           let decoded = try? JSONDecoder().decode(CloudModelFreshnessLedger.self, from: data) {
            self.ledger = decoded
        } else {
            self.ledger = CloudModelFreshnessLedger()
        }
    }

    public func observe(provider: String, items: [CloudModelFreshness.Item], now: Date = .now) {
        let encoded: Data? = lock.withLock {
            guard ledger.observe(provider: provider, items: items, now: now) else { return nil }
            return try? JSONEncoder().encode(ledger)
        }
        if let encoded {
            defaults.set(encoded, forKey: Self.defaultsKey)
        }
    }

    public func badge(
        provider: String,
        modelID: String,
        inlineCreatedAt: Date? = nil,
        now: Date = .now
    ) -> CloudModelFreshness.Badge? {
        lock.withLock {
            ledger.badge(provider: provider, modelID: modelID, inlineCreatedAt: inlineCreatedAt, now: now)
        }
    }

    public func reset() {
        lock.withLock { ledger = CloudModelFreshnessLedger() }
        defaults.removeObject(forKey: Self.defaultsKey)
    }
}

// MARK: - Canonical Model Matching & Private-Serving Posture

/// Conservative model-slug normalizer used to match equivalent open-weights models across
/// providers (e.g. `deepseek-ai/DeepSeek-V4.1-Flash-1017` <-> `deepseek-v4.1-flash-1017`
/// or `meta-llama/Llama-3.3-70B-Instruct` <-> `llama-3.3-70b`) while keeping distinct sizes,
/// versions, and uncensored/abliterated variants separate.
public enum CloudModelCanonicalizer {
    private static let stripPrefixes = [
        "e2ee-", "tee-", "private-", "meta-",
    ]
    private static let stripSuffixes = [
        "-instruct", "-it", "-chat", "-fp8", "-fp16", "-bf16", "-int8", "-int4",
        "-turbo", "-free", ":free",
    ]

    /// Produces a strict canonical slug for matching the same underlying model across providers.
    public static func canonicalKey(for rawID: String) -> String {
        var s = rawID.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !s.isEmpty else { return "" }

        // Strip provider/organization namespace prefix (e.g. "deepseek-ai/", "meta-llama/", "phala/deepseek/").
        if let lastSlash = s.lastIndex(of: "/") {
            s = String(s[s.index(after: lastSlash)...])
        }
        for prefix in stripPrefixes where s.hasPrefix(prefix) {
            s.removeFirst(prefix.count)
        }

        // Normalize separators while keeping decimal versions readable ("v4.1" -> "v4-1", "3.3" -> "3-3").
        s = s.replacingOccurrences(of: "_", with: "-")
            .replacingOccurrences(of: ".", with: "-")
            .replacingOccurrences(of: " ", with: "-")
        while s.contains("--") { s = s.replacingOccurrences(of: "--", with: "-") }
        s = s.trimmingCharacters(in: CharacterSet(charactersIn: "-"))

        // Strip benign serving/format suffixes iteratively, never stripping variant markers
        // like "-uncensored", "-abliterated", "-flash", "-pro", "-mini", "-r1", or parameter counts.
        var changed = true
        while changed {
            changed = false
            for suffix in stripSuffixes where s.hasSuffix(suffix) && s.count > suffix.count + 2 {
                s.removeLast(suffix.count)
                changed = true
            }
        }
        return s
    }

    /// Secondary family key that strips trailing release-date snapshots (e.g. `-1214`, `-1017`, `-0324`, `-20250219`)
    /// so `deepseek-v4.1-flash-1214` can match `deepseek-v4.1-flash-1017` ONLY when exact key doesn't match.
    public static func familyKey(for rawID: String) -> String {
        let base = canonicalKey(for: rawID)
        guard !base.isEmpty else { return "" }
        let stripped = base.replacing(/-(?:20\d{6}|\d{4})$/, with: "")
        return stripped.count >= 6 ? stripped : base
    }
}

/// Describes a live or built-in private route that can serve a given model.
public struct CloudPrivateRouteMatch: Equatable, Sendable, Identifiable {
    public enum Strength: Int, Comparable, Sendable {
        case zeroRetentionOption = 1
        case zeroRetentionContract = 2
        case verifiedTEE = 3
        public static func < (lhs: Strength, rhs: Strength) -> Bool { lhs.rawValue < rhs.rawValue }
    }

    public var id: String { "\(providerID)::\(modelID)" }
    public let providerID: String
    public let providerTitle: String
    public let modelID: String
    public let modelName: String
    public let strength: Strength
    public let guaranteeLabel: String
    public let priceSummary: String?
    public let isConfigured: Bool
    public let exactMatch: Bool

    public init(
        providerID: String,
        providerTitle: String,
        modelID: String,
        modelName: String,
        strength: Strength,
        guaranteeLabel: String,
        priceSummary: String? = nil,
        isConfigured: Bool,
        exactMatch: Bool = true
    ) {
        self.providerID = providerID
        self.providerTitle = providerTitle
        self.modelID = modelID
        self.modelName = modelName
        self.strength = strength
        self.guaranteeLabel = guaranteeLabel
        self.priceSummary = priceSummary
        self.isConfigured = isConfigured
        self.exactMatch = exactMatch
    }
}

/// Honest privacy indicator displayed wherever a cloud model is listed or shown.
public enum CloudModelPrivacyBadge: Equatable, Sendable {
    /// Currently served inside locally verified hardware TEE (NEAR AI, Phala, Orbio Incognito).
    case verifiedTEE(label: String, tooltip: String)
    /// Currently served on a provider's private / zero-retention or confidential OHTTP tier (Venice Private/TEE, OpenGradient Private).
    case servedPrivately(label: String, tooltip: String)
    /// Not currently on a private route, OR provider has an opt-in private mode (ZDR / cross-provider private match).
    case canServePrivately(label: String, tooltip: String)

    public var label: String {
        switch self {
        case .verifiedTEE(let l, _), .servedPrivately(let l, _), .canServePrivately(let l, _): l
        }
    }

    public var tooltip: String {
        switch self {
        case .verifiedTEE(_, let t), .servedPrivately(_, let t), .canServePrivately(_, let t): t
        }
    }

    public var symbol: String {
        switch self {
        case .verifiedTEE: "lock.shield.fill"
        case .servedPrivately: "lock.fill"
        case .canServePrivately: "lock.shield"
        }
    }

    public var isCurrentlyPrivate: Bool {
        switch self {
        case .verifiedTEE, .servedPrivately: true
        case .canServePrivately: false
        }
    }
}

/// Action executed when the user picks one of the serving options on first model selection.
public enum CloudServingAction: Equatable, Sendable {
    case keepModel(torEnabled: Bool? = nil, zdrEnabled: Bool? = nil)
    case switchProvider(providerID: String, modelID: String, modelName: String)
}

/// One selectable serving mode card presented when first selecting a model that can be served privately.
public struct CloudModelServingOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let badge: String?
    public let isPrivate: Bool
    public let isRecommended: Bool
    public let requiresSetup: Bool
    public let disablesSharedTor: Bool
    public let scopeNote: String?
    public let costSummary: String
    public let costTooltip: String
    public let latencySummary: String
    public let latencyTooltip: String
    public let securitySummary: String
    public let securityTooltip: String
    public let action: CloudServingAction

    public var overallTooltip: String {
        var lines = [
            title,
            "• Cost: \(costTooltip)",
            "• Latency: \(latencyTooltip)",
            "• Security: \(securityTooltip)",
        ]
        if let scopeNote {
            lines.append("• Scope: \(scopeNote)")
        }
        return lines.joined(separator: "\n")
    }

    public init(
        id: String,
        title: String,
        badge: String? = nil,
        isPrivate: Bool,
        isRecommended: Bool = false,
        requiresSetup: Bool = false,
        disablesSharedTor: Bool = false,
        scopeNote: String? = nil,
        costSummary: String,
        costTooltip: String,
        latencySummary: String,
        latencyTooltip: String,
        securitySummary: String,
        securityTooltip: String,
        action: CloudServingAction
    ) {
        self.id = id
        self.title = title
        self.badge = badge
        self.isPrivate = isPrivate
        self.isRecommended = isRecommended
        self.requiresSetup = requiresSetup
        self.disablesSharedTor = disablesSharedTor
        self.scopeNote = scopeNote
        self.costSummary = costSummary
        self.costTooltip = costTooltip
        self.latencySummary = latencySummary
        self.latencyTooltip = latencyTooltip
        self.securitySummary = securitySummary
        self.securityTooltip = securityTooltip
        self.action = action
    }
}

/// Pure planner that resolves a model's privacy posture badge, cross-provider private matches,
/// and first-selection serving options with explicit cost / latency / security tooltips.
public enum CloudModelServingPlanner {
    public struct Context: Sendable {
        public let providerID: String
        public let providerTitle: String
        public let modelID: String
        public let modelName: String
        public let priceSummary: String?
        public let veniceTier: VeniceTier?
        public let torEnabled: Bool
        public let zdrEnabled: Bool
        public let surplusZDRAvailable: Bool
        public let privateMatches: [CloudPrivateRouteMatch]

        public init(
            providerID: String,
            providerTitle: String,
            modelID: String,
            modelName: String,
            priceSummary: String? = nil,
            veniceTier: VeniceTier? = nil,
            torEnabled: Bool = true,
            zdrEnabled: Bool = false,
            surplusZDRAvailable: Bool = false,
            privateMatches: [CloudPrivateRouteMatch] = []
        ) {
            self.providerID = providerID
            self.providerTitle = providerTitle
            self.modelID = modelID
            self.modelName = modelName
            self.priceSummary = priceSummary
            self.veniceTier = veniceTier
            self.torEnabled = torEnabled
            self.zdrEnabled = zdrEnabled
            self.surplusZDRAvailable = surplusZDRAvailable
            self.privateMatches = privateMatches
        }
    }

    /// Matches a candidate model against a list of known private-route models (excluding `excludingProviderID`).
    public static func findPrivateMatches(
        for modelID: String,
        excludingProviderID: String,
        candidates: [CloudPrivateRouteMatch]
    ) -> [CloudPrivateRouteMatch] {
        let key = CloudModelCanonicalizer.canonicalKey(for: modelID)
        let fam = CloudModelCanonicalizer.familyKey(for: modelID)
        guard !key.isEmpty else { return [] }

        var matched: [CloudPrivateRouteMatch] = []
        var seenProviders: Set<String> = []
        for c in candidates where c.providerID != excludingProviderID {
            let ck = CloudModelCanonicalizer.canonicalKey(for: c.modelID)
            let cf = CloudModelCanonicalizer.familyKey(for: c.modelID)
            let isExact = ck == key
            let isFamily = !isExact && !fam.isEmpty && cf == fam
            guard isExact || isFamily else { continue }
            guard seenProviders.insert(c.providerID).inserted else { continue }
            matched.append(CloudPrivateRouteMatch(
                providerID: c.providerID,
                providerTitle: c.providerTitle,
                modelID: c.modelID,
                modelName: c.modelName,
                strength: c.strength,
                guaranteeLabel: c.guaranteeLabel,
                priceSummary: c.priceSummary,
                isConfigured: c.isConfigured,
                exactMatch: isExact
            ))
        }
        return matched.sorted { lhs, rhs in
            if lhs.exactMatch != rhs.exactMatch { return lhs.exactMatch }
            if lhs.isConfigured != rhs.isConfigured { return lhs.isConfigured }
            if lhs.strength != rhs.strength { return lhs.strength > rhs.strength }
            return lhs.providerTitle < rhs.providerTitle
        }
    }

    /// Computes the honest privacy badge for a model row or active model indicator.
    public static func privacyBadge(for ctx: Context) -> CloudModelPrivacyBadge? {
        switch ctx.providerID {
        case "near":
            return .verifiedTEE(
                label: "Private · TEE",
                tooltip: "Served on NEAR AI verified hardware enclaves (Intel TDX + NVIDIA GPU attestation). Prompts are end-to-end encrypted to the enclave; complete replies are verified before display (non-streaming)."
            )
        case "phala":
            return .verifiedTEE(
                label: "Private · Attested",
                tooltip: "Phala's dstack gateway passes local hardware/code attestation and signs receipts, and requests contractual zero-retention. Gateway and serving host still handle plaintext (not GPU-enclave E2EE); replies are non-streaming."
            )
        case "orbioIncognito":
            return .verifiedTEE(
                label: "Private · TEE",
                tooltip: "Served via Orbio Incognito attested TEE enclaves with local attestation verification and prompt E2EE (keyCustodyAppraised=false). Complete replies are verified before display (non-streaming)."
            )
        case "venice":
            switch ctx.veniceTier ?? .private {
            case .tee:
                return .servedPrivately(
                    label: "Private · TEE",
                    tooltip: "Venice lists this model as TEE + zero-retention (sealed hardware, keeps nothing after answering). Cloak does not locally verify Venice's TEE quote, and Tor hides your IP."
                )
            case .private:
                return .servedPrivately(
                    label: "Private",
                    tooltip: "Served privately on Venice (zero-retention by contract; Venice states prompts are not stored or trained on). Pair with Tor to also hide your IP address."
                )
            case .anonymous:
                return crossProviderBadge(for: ctx.privateMatches, currentProvider: "Venice Anonymized")
            }
        case "openGradientPrivate":
            return .servedPrivately(
                label: "Private · OHTTP",
                tooltip: "Prompt is HPKE-encrypted to an on-chain attested Nitro TEE proxy (hides IP and account linkage from the upstream model host; upstream commercial lab still processes plaintext)."
            )
        case "openRouter":
            if ctx.zdrEnabled {
                return .servedPrivately(
                    label: "Private · ZDR",
                    tooltip: "Zero Data Retention (ZDR) is enabled for OpenRouter (allow_fallbacks: false). Requests stop rather than routing to non-ZDR hosts; also verify Safety Retention is off in OpenRouter privacy settings."
                )
            }
            return .canServePrivately(
                label: "Can serve privately",
                tooltip: combineZDRAndMatches(
                    zdrNote: "OpenRouter supports Zero Data Retention (ZDR) routing and blocks fallback to non-ZDR hosts (also verify Safety Retention is off in OpenRouter privacy settings).",
                    matches: ctx.privateMatches
                )
            )
        case "engy":
            if ctx.zdrEnabled {
                return .servedPrivately(
                    label: "Private · ZDR",
                    tooltip: "Certified Zero Data Retention (ZDR) is enabled for Engy. Cloak blocks requests if no ZDR worker is available."
                )
            }
            return .canServePrivately(
                label: "Can serve privately",
                tooltip: combineZDRAndMatches(
                    zdrNote: "Engy supports Certified Zero Retention (provider.zdr = true) and blocks non-ZDR fallback.",
                    matches: ctx.privateMatches
                )
            )
        case "surplus":
            if ctx.zdrEnabled && ctx.surplusZDRAvailable {
                return .servedPrivately(
                    label: "Private · ZDR",
                    tooltip: "Zero Data Retention (ZDR) is enabled for Surplus and available upstream (blocks requests if unavailable)."
                )
            }
            if ctx.surplusZDRAvailable {
                return .canServePrivately(
                    label: "Can serve privately",
                    tooltip: combineZDRAndMatches(
                        zdrNote: "Surplus currently has Zero Data Retention (ZDR) routing available for this catalog.",
                        matches: ctx.privateMatches
                    )
                )
            }
            return crossProviderBadge(for: ctx.privateMatches, currentProvider: ctx.providerTitle)
        default:
            return crossProviderBadge(for: ctx.privateMatches, currentProvider: ctx.providerTitle)
        }
    }

    /// Produces the ordered list of serving options shown on first selection of a model.
    /// Returns fewer than 2 options when no meaningful privacy/routing choice exists.
    public static func servingOptions(for ctx: Context) -> [CloudModelServingOption] {
        let baseCost = ctx.priceSummary ?? "Provider token rate"
        var options: [CloudModelServingOption] = []

        switch ctx.providerID {
        case "venice":
            let isTEE = ctx.veniceTier == .tee
            let isPrivate = (ctx.veniceTier ?? .private) != .anonymous
            if isPrivate {
                let tierLabel = isTEE ? "Private (TEE)" : "Private (Zero-retention)"
                let sharedTorNote = "Applies to shared cloud Tor (Venice, Phala, Surplus, Boundless, OpenGradient)."
                options.append(CloudModelServingOption(
                    id: "venice-tor",
                    title: "\(tierLabel) · Over Tor",
                    badge: "Recommended",
                    isPrivate: true,
                    isRecommended: true,
                    scopeNote: sharedTorNote,
                    costSummary: baseCost,
                    costTooltip: "Same Venice token price (\(baseCost)). Routing over Tor adds $0 extra.",
                    latencySummary: "+1–3s (Tor)",
                    latencyTooltip: "Streams tokens through Tor to hide your IP address, adding roughly 1–3 seconds to first token.",
                    securitySummary: "Zero-retention + hidden IP",
                    securityTooltip: isTEE
                        ? "Venice states sealed TEE hardware + zero retention by contract, and shared cloud Tor hides your Mac's IP address. Cloak does not verify Venice's TEE quote locally."
                        : "Venice states zero data retention by contract (prompts are not stored or trained on), and shared cloud Tor hides your Mac's IP address.",
                    action: .keepModel(torEnabled: true)
                ))
                options.append(CloudModelServingOption(
                    id: "venice-direct",
                    title: "\(tierLabel) · Direct",
                    badge: "Cloud Tor off",
                    isPrivate: true,
                    disablesSharedTor: true,
                    scopeNote: "Warning: turns off shared cloud Tor for Venice, Phala, Surplus, Boundless, and OpenGradient.",
                    costSummary: baseCost,
                    costTooltip: "Same Venice token price (\(baseCost)).",
                    latencySummary: "Fastest streaming",
                    latencyTooltip: "Direct TLS streaming to Venice for lowest latency.",
                    securitySummary: "Zero-retention · turns off cloud Tor",
                    securityTooltip: "Same Venice zero-retention tier, but turns off shared cloud Tor across Venice, Phala, Surplus, Boundless, and OpenGradient so providers see your IP address.",
                    action: .keepModel(torEnabled: false)
                ))
                appendCrossProviderOptions(into: &options, from: ctx.privateMatches.filter { $0.strength == .verifiedTEE }, currentCost: baseCost, maxCount: 1)
            } else {
                appendCrossProviderOptions(into: &options, from: ctx.privateMatches, currentCost: baseCost, maxCount: 2)
                if !options.isEmpty {
                    options.append(standardContinueOption(ctx: ctx, baseCost: baseCost))
                }
            }

        case "near":
            let nearScope = "Applies to all NEAR AI models (NEAR Tor setting)."
            options.append(CloudModelServingOption(
                id: "near-tor",
                title: "Verified TEE · Over Tor",
                badge: "Max privacy",
                isPrivate: true,
                isRecommended: ctx.torEnabled,
                scopeNote: nearScope,
                costSummary: baseCost,
                costTooltip: "Same NEAR AI token price (\(baseCost)). Tor adds $0 extra.",
                latencySummary: "Buffered · +5–30s Tor",
                latencyTooltip: "Non-streaming: buffers the complete reply for local signature verification and routes attestation + request over Tor (~5–30s if exits are busy).",
                securitySummary: "Hardware TEE E2EE + hidden IP",
                securityTooltip: "Locally verifies Intel TDX + NVIDIA GPU attestation, end-to-end encrypts prompts to the enclave, and hides your IP over Tor.",
                action: .keepModel(torEnabled: true)
            ))
            options.append(CloudModelServingOption(
                id: "near-direct",
                title: "Verified TEE · Direct",
                badge: ctx.torEnabled ? "Faster" : "Recommended",
                isPrivate: true,
                isRecommended: !ctx.torEnabled,
                scopeNote: nearScope,
                costSummary: baseCost,
                costTooltip: "Same NEAR AI token price (\(baseCost)).",
                latencySummary: "Buffered · direct TLS",
                latencyTooltip: "Direct TLS to NEAR's verified enclave (faster than Tor), still buffers the complete reply for local signature verification before display (non-streaming).",
                securitySummary: "Hardware TEE E2EE · IP visible",
                securityTooltip: "Prompts remain end-to-end encrypted inside locally verified TEE hardware, but turns off NEAR's Tor setting so NEAR sees your IP address.",
                action: .keepModel(torEnabled: false)
            ))

        case "phala":
            let sharedTorNote = "Applies to shared cloud Tor (Phala, Venice, Surplus, Boundless, OpenGradient)."
            options.append(CloudModelServingOption(
                id: "phala-tor",
                title: "Attested Gateway · Over Tor",
                badge: "Recommended",
                isPrivate: true,
                isRecommended: true,
                scopeNote: sharedTorNote,
                costSummary: baseCost,
                costTooltip: "Same Phala token price (\(baseCost)). Tor adds $0 extra.",
                latencySummary: "Buffered · +2–6s Tor",
                latencyTooltip: "Non-streaming: buffers the complete reply to verify Phala's signed receipt and routes through shared cloud Tor to hide your IP.",
                securitySummary: "Attested gateway + hidden IP",
                securityTooltip: "Checks Phala's dstack gateway attestation and signed receipts, requests contractual no-retention, and hides your IP over Tor. Note: gateway and serving host still read plaintext (not GPU-enclave E2EE).",
                action: .keepModel(torEnabled: true)
            ))
            options.append(CloudModelServingOption(
                id: "phala-direct",
                title: "Attested Gateway · Direct",
                badge: "Cloud Tor off",
                isPrivate: true,
                disablesSharedTor: true,
                scopeNote: "Warning: turns off shared cloud Tor for Phala, Venice, Surplus, Boundless, and OpenGradient.",
                costSummary: baseCost,
                costTooltip: "Same Phala token price (\(baseCost)).",
                latencySummary: "Buffered · direct TLS",
                latencyTooltip: "Direct TLS to Phala's attested gateway (faster than Tor), still buffers the complete reply to verify the signed receipt (non-streaming).",
                securitySummary: "Attested gateway · turns off cloud Tor",
                securityTooltip: "Gateway attestation and signed receipts stay verified (gateway and serving host still read plaintext), but turns off shared cloud Tor across Phala, Venice, Surplus, Boundless, and OpenGradient.",
                action: .keepModel(torEnabled: false)
            ))

        case "orbioIncognito":
            let orbioScope = "Applies to Orbio Incognito and Orbio Gateway (Orbio Tor setting)."
            options.append(CloudModelServingOption(
                id: "orbioIncognito-tor",
                title: "Attested TEE · Over Tor",
                badge: "Max privacy",
                isPrivate: true,
                isRecommended: ctx.torEnabled,
                scopeNote: orbioScope,
                costSummary: baseCost,
                costTooltip: "Same Orbio Incognito rate (\(baseCost)). Tor adds $0 extra.",
                latencySummary: "Buffered · +2–6s Tor",
                latencyTooltip: "Non-streaming (Orbio Incognito verifies complete replies and does not support streaming); routes through Orbio's Tor setting to hide your IP.",
                securitySummary: "Attested TEE E2EE + hidden IP",
                securityTooltip: "Prompts are encrypted to a locally verified enclave (Phala v2 / NEAR v3 / Orbio-Private; keyCustodyAppraised=false) and Orbio's Tor setting hides your IP.",
                action: .keepModel(torEnabled: true)
            ))
            options.append(CloudModelServingOption(
                id: "orbioIncognito-direct",
                title: "Attested TEE · Direct",
                badge: ctx.torEnabled ? "Faster" : "Recommended",
                isPrivate: true,
                isRecommended: !ctx.torEnabled,
                scopeNote: orbioScope,
                costSummary: baseCost,
                costTooltip: "Same Orbio Incognito rate (\(baseCost)).",
                latencySummary: "Buffered · direct TLS",
                latencyTooltip: "Direct TLS to Orbio Incognito (faster than Tor), still buffers complete replies for verification (non-streaming).",
                securitySummary: "Attested TEE E2EE · IP visible",
                securityTooltip: "Prompts remain encrypted to the attested enclave (keyCustodyAppraised=false), but turns off Orbio's Tor setting so Orbio sees your IP.",
                action: .keepModel(torEnabled: false)
            ))

        case "openGradientPrivate":
            let sharedTorNote = "Applies to shared cloud Tor (OpenGradient, Venice, Phala, Surplus, Boundless)."
            options.append(CloudModelServingOption(
                id: "og-private-tor",
                title: "Confidential OHTTP · Over Tor",
                badge: "Recommended",
                isPrivate: true,
                isRecommended: true,
                scopeNote: sharedTorNote,
                costSummary: baseCost,
                costTooltip: "Same OpenGradient Private rate (\(baseCost)). Tor adds $0 extra.",
                latencySummary: "+1–3s (Tor + OHTTP)",
                latencyTooltip: "HPKE-encrypts your prompt to the attested Nitro TEE proxy and hides your IP over shared cloud Tor.",
                securitySummary: "OHTTP TEE proxy + hidden IP",
                securityTooltip: "Relay sees ciphertext only and shared cloud Tor hides your IP. Note: the upstream commercial model lab still processes plaintext from the enclave.",
                action: .keepModel(torEnabled: true)
            ))
            options.append(CloudModelServingOption(
                id: "og-private-direct",
                title: "Confidential OHTTP · Direct",
                badge: "Cloud Tor off",
                isPrivate: true,
                disablesSharedTor: true,
                scopeNote: "Warning: turns off shared cloud Tor for OpenGradient, Venice, Phala, Surplus, and Boundless.",
                costSummary: baseCost,
                costTooltip: "Same OpenGradient Private rate (\(baseCost)).",
                latencySummary: "Fastest OHTTP",
                latencyTooltip: "Direct HTTPS to the OHTTP relay without Tor hop latency.",
                securitySummary: "OHTTP proxy · turns off cloud Tor",
                securityTooltip: "Prompt is still HPKE-encrypted to the attested Nitro TEE proxy, but turns off shared cloud Tor across OpenGradient, Venice, Phala, Surplus, and Boundless.",
                action: .keepModel(torEnabled: false)
            ))

        case "openRouter", "engy":
            let isOpenRouter = ctx.providerID == "openRouter"
            let zdrName = isOpenRouter ? "Zero Data Retention (ZDR)" : "Certified Zero Retention (ZDR)"
            let providerScope = "Applies to all \(ctx.providerTitle) models (\(ctx.providerTitle) ZDR setting)."
            options.append(CloudModelServingOption(
                id: "\(ctx.providerID)-zdr",
                title: "Serve Privately · \(zdrName)",
                badge: "Recommended",
                isPrivate: true,
                isRecommended: true,
                scopeNote: providerScope,
                costSummary: ctx.priceSummary.map { "\($0) (ZDR hosts)" } ?? "ZDR host rates",
                costTooltip: "Restricts routing to Zero Data Retention hosts (\(baseCost)). ZDR hosts can occasionally cost slightly more than non-ZDR hosts.",
                latencySummary: "Slightly narrower pool",
                latencyTooltip: "Routes only to ZDR-certified hosts, which can have slightly higher latency or fewer fallbacks than standard routing.",
                securitySummary: "Zero retention · strict",
                securityTooltip: isOpenRouter
                    ? "Enforces OpenRouter ZDR routing (allow_fallbacks: false) and blocks requests if unavailable. Also verify Safety Retention is off in your OpenRouter privacy settings. Note: contractual ZDR, not hardware TEE."
                    : "Enforces Engy Certified Zero Retention (provider.zdr = true) and blocks requests if no ZDR worker is available. Note: contractual ZDR, not local hardware TEE verification.",
                action: .keepModel(zdrEnabled: true)
            ))
            appendCrossProviderOptions(into: &options, from: ctx.privateMatches, currentCost: baseCost, maxCount: 1)
            options.append(CloudModelServingOption(
                id: "\(ctx.providerID)-standard",
                title: "Standard \(ctx.providerTitle) Routing",
                badge: "Fastest",
                isPrivate: false,
                scopeNote: providerScope,
                costSummary: baseCost,
                costTooltip: "Standard \(ctx.providerTitle) pricing (\(baseCost)) across all eligible upstream hosts.",
                latencySummary: "Lowest latency",
                latencyTooltip: "Uses the full host pool with automatic failover for lowest latency.",
                securitySummary: "Standard cloud terms",
                securityTooltip: "Turns off \(ctx.providerTitle) ZDR routing; upstream hosts may log or retain prompts under their standard terms. Cloak still strips detected secrets/PII locally.",
                action: .keepModel(zdrEnabled: false)
            ))

        case "surplus":
            if ctx.surplusZDRAvailable {
                let surplusScope = "Applies to all Surplus models (Surplus ZDR setting)."
                options.append(CloudModelServingOption(
                    id: "surplus-zdr",
                    title: "Serve Privately · Zero Retention (ZDR)",
                    badge: "Recommended",
                    isPrivate: true,
                    isRecommended: true,
                    scopeNote: surplusScope,
                    costSummary: ctx.priceSummary.map { "\($0) (ZDR)" } ?? "ZDR seller rate",
                    costTooltip: "Matches only Zero Data Retention sellers (\(baseCost)); discount depth can be smaller than open order-book sellers.",
                    latencySummary: "ZDR seller pool",
                    latencyTooltip: "Routes strictly through ZDR-eligible sellers; stops if none are online.",
                    securitySummary: "Zero retention · strict",
                    securityTooltip: "Sends `/zdr` + `X-SI-Require: data.zdr` and refuses to downgrade to non-ZDR sellers.",
                    action: .keepModel(zdrEnabled: true)
                ))
                appendCrossProviderOptions(into: &options, from: ctx.privateMatches, currentCost: baseCost, maxCount: 1)
                options.append(CloudModelServingOption(
                    id: "surplus-standard",
                    title: "Trusted Sellers (Standard)",
                    badge: "Best discount",
                    isPrivate: false,
                    scopeNote: surplusScope,
                    costSummary: baseCost,
                    costTooltip: "Deepest order-book discounts on Surplus (\(baseCost)).",
                    latencySummary: "Fastest match",
                    latencyTooltip: "Widest trusted seller pool for lowest latency and highest availability.",
                    securitySummary: "Trusted sellers · may log",
                    securityTooltip: "Turns off Surplus ZDR requirement; matches curated trusted sellers whose upstream accounts may retain prompts under provider policy.",
                    action: .keepModel(zdrEnabled: false)
                ))
            } else {
                appendCrossProviderOptions(into: &options, from: ctx.privateMatches, currentCost: baseCost, maxCount: 2)
                if !options.isEmpty {
                    options.append(standardContinueOption(ctx: ctx, baseCost: baseCost))
                }
            }

        default:
            // Any standard/other cloud provider (DeepInfra, Orbio Gateway, AkashML, Prime, Pearl,
            // Malibu, Chutes, Boundless, zkAPI, OpenGradient Verified) whose model also exists privately!
            appendCrossProviderOptions(into: &options, from: ctx.privateMatches, currentCost: baseCost, maxCount: 2)
            if !options.isEmpty {
                options.append(standardContinueOption(ctx: ctx, baseCost: baseCost))
            }
        }

        return options
    }

    private static func crossProviderBadge(
        for matches: [CloudPrivateRouteMatch],
        currentProvider: String
    ) -> CloudModelPrivacyBadge? {
        guard !matches.isEmpty else { return nil }
        let names = matches.prefix(2).map { m in
            let price = m.priceSummary.map { " · \($0)" } ?? ""
            return "\(m.providerTitle) (\(m.guaranteeLabel)\(price))"
        }.joined(separator: " or ")
        return .canServePrivately(
            label: "Can serve privately",
            tooltip: "Available privately via \(names). Select to compare cost, latency, and security guarantees against \(currentProvider)."
        )
    }

    private static func combineZDRAndMatches(zdrNote: String, matches: [CloudPrivateRouteMatch]) -> String {
        guard !matches.isEmpty else { return zdrNote }
        let alt = matches.prefix(2).map { "\($0.providerTitle) (\($0.guaranteeLabel))" }.joined(separator: ", ")
        return "\(zdrNote) Also available privately on \(alt)."
    }

    private static func appendCrossProviderOptions(
        into options: inout [CloudModelServingOption],
        from matches: [CloudPrivateRouteMatch],
        currentCost: String,
        maxCount: Int
    ) {
        for (idx, m) in matches.prefix(maxCount).enumerated() {
            let costSum = m.priceSummary ?? "\(m.providerTitle) rate"
            let latencySum: String
            let latencyTip: String
            let securityTip: String
            switch m.strength {
            case .verifiedTEE:
                if m.providerID == "phala" {
                    latencySum = "Buffered · +1–3s check"
                    latencyTip = "Non-streaming: buffers the complete reply on Phala to verify the signed receipt."
                    securityTip = "Checks Phala's dstack gateway hardware attestation and signed receipts with contractual no-retention (gateway and serving host still handle plaintext; not GPU-enclave E2EE)."
                } else {
                    latencySum = "Buffered · +1–3s check"
                    latencyTip = "Non-streaming: runs inside a verified hardware enclave on \(m.providerTitle) and verifies complete replies before display."
                    securityTip = "Locally verified confidential hardware (\(m.guaranteeLabel)) with prompt E2EE protects prompt contents from the cloud operator."
                }
            case .zeroRetentionContract:
                latencySum = "Streaming / +1–3s Tor"
                latencyTip = "Direct HTTPS streaming speed is similar to standard cloud; enabling Tor adds ~1–3s to hide your IP."
                securityTip = "\(m.providerTitle) serves this model under \(m.guaranteeLabel) (zero retention by contract; pair with Tor to hide your IP)."
            case .zeroRetentionOption:
                latencySum = "ZDR host pool"
                latencyTip = "Routes only through ZDR-certified hosts."
                securityTip = "Contractual zero retention — blocks requests instead of falling back."
            }
            let badgeText = m.isConfigured
                ? (idx == 0 && options.isEmpty ? "Recommended" : "Private")
                : "Needs setup"
            options.append(CloudModelServingOption(
                id: "switch-\(m.providerID)-\(m.modelID)",
                title: "Serve Privately via \(m.providerTitle)",
                badge: badgeText,
                isPrivate: true,
                isRecommended: idx == 0 && options.isEmpty && m.isConfigured,
                requiresSetup: !m.isConfigured,
                scopeNote: "Switches this chat to \(m.providerTitle) (\(m.modelName)).",
                costSummary: costSum,
                costTooltip: "\(m.providerTitle) rate: \(costSum) (vs \(currentCost) on current provider).\(m.isConfigured ? "" : " Requires configuring \(m.providerTitle) in Cloud AI.")",
                latencySummary: latencySum,
                latencyTooltip: latencyTip,
                securitySummary: m.guaranteeLabel,
                securityTooltip: securityTip,
                action: .switchProvider(providerID: m.providerID, modelID: m.modelID, modelName: m.modelName)
            ))
        }
    }

    private static func standardContinueOption(ctx: Context, baseCost: String) -> CloudModelServingOption {
        let isZk = ctx.providerID == "zkapi"
        return CloudModelServingOption(
            id: "continue-\(ctx.providerID)",
            title: "Continue on \(ctx.providerTitle)",
            badge: isZk ? "Unlinkable pay" : "Standard",
            isPrivate: false,
            costSummary: baseCost,
            costTooltip: "Standard \(ctx.providerTitle) token pricing (\(baseCost)).",
            latencySummary: isZk ? "+1–3s (Tor)" : "Fastest",
            latencyTooltip: isZk
                ? "Routes over Tor with one-time unlinkable ZK payment keys."
                : "Direct serving on \(ctx.providerTitle) without hardware enclave attestation overhead.",
            securitySummary: isZk ? "Unlinkable pay · host reads text" : "Standard cloud host",
            securityTooltip: isZk
                ? "Payment and IP are unlinkable via ZK keys + Tor, but the upstream model host can still read prompt text."
                : "\(ctx.providerTitle) serves prompts under its standard cloud policy (not hardware-attested confidential compute). Cloak still masks detected secrets/PII locally.",
            action: .keepModel()
        )
    }
}
