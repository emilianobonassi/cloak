import Foundation

/// Pure state machine for local comparison of public, manually supplied GPU VM quotes.
/// Holds no seller credentials, network connections, or settlement state.
public struct ArkhaiDraft: Codable, Equatable, Sendable {
    public enum Tab: String, CaseIterable, Codable, Sendable {
        case market = "Market"
        case deals = "My deals"
        case sell = "Sell"
        case agents = "Agents & activity"
    }

    public enum GPU: String, CaseIterable, Codable, Sendable {
        case H200, H100, B200, A100
    }

    public enum StorageState: Equatable, Sendable {
        case empty
        case loaded(ArkhaiDraft)
        case corrupt
    }

    public enum EditOutcome: Equatable, Sendable {
        case unchanged
        case saved(ArkhaiDraft, reviewCleared: Bool)
        case rejectedPaste
        case rejectedField
    }

    public enum ReviewState: Equatable, Sendable {
        case none
        case active(Quote)
        case excluded(Quote)
        case orphaned(Int)
    }

    public var tab = Tab.market
    public var gpu = GPU.H200
    public var count = "1"
    public var hours = ""
    public var ceiling = ""
    public var quotes = ""
    public var review: Int?
    public var floor = ""
    public var sellHours = ""

    public init(
        tab: Tab = .market,
        gpu: GPU = .H200,
        count: String = "1",
        hours: String = "",
        ceiling: String = "",
        quotes: String = "",
        review: Int? = nil,
        floor: String = "",
        sellHours: String = ""
    ) {
        self.tab = tab
        self.gpu = gpu
        self.count = count
        self.hours = hours
        self.ceiling = ceiling
        self.quotes = quotes
        self.review = review
        self.floor = floor
        self.sellHours = sellHours
    }

    public static let format = "Reference | GPU | Count | Hours | Currency | VM/hour | Total fees | Expiry UTC"
    public static let maxBytes = 4096
    public static let maxFieldBytes = 16
    private static let trimChars = CharacterSet.whitespaces.union(CharacterSet(charactersIn: "\u{FEFF}"))
    private static let enUS = Locale(identifier: "en_US")

    public var validLength: Bool {
        quotes.utf8.count <= Self.maxBytes
            && [count, hours, ceiling, floor, sellHours].allSatisfy { $0.utf8.count <= Self.maxFieldBytes }
    }

    public var hasUserContent: Bool {
        var normalized = self
        normalized.tab = .market
        return normalized != ArkhaiDraft()
    }

    public static func decodeValidated(_ data: Data?) -> StorageState {
        guard let data else { return .empty }
        guard let value = try? JSONDecoder().decode(ArkhaiDraft.self, from: data),
              value.validLength,
              value.review.map({ (1...3).contains($0) }) ?? true
        else { return .corrupt }
        return .loaded(value)
    }

    public func applyingEdit(_ candidate: ArkhaiDraft) -> EditOutcome {
        if candidate.quotes.utf8.count > Self.maxBytes { return .rejectedPaste }
        guard candidate.validLength else { return .rejectedField }
        if candidate == self { return .unchanged }
        var next = candidate
        let termsChanged = next.gpu != gpu
            || next.count != count
            || next.hours != hours
            || next.ceiling != ceiling
            || next.quotes != quotes
        let reviewCleared = review != nil && termsChanged
        if reviewCleared {
            next.review = nil
        }
        return .saved(next, reviewCleared: reviewCleared)
    }

    public struct Quote: Identifiable, Equatable, Sendable {
        public let id: Int
        public var reference = ""
        public var total: Int?
        public var detail = ""
        public var expiryDate: Date?
        public var reason: String?
        public var rateCents: Int?
        public var feeCents: Int?
        public var termHours: Int?
        public var gpuCount: Int?
        public var gpuModel: GPU?

        public var baseCents: Int? {
            guard let total, let feeCents else { return nil }
            return max(0, total - feeCents)
        }

        public var feeSharePercent: Int? {
            guard let total, total > 0, let feeCents else { return nil }
            return min(100, (feeCents * 100) / total)
        }

        public var effectiveHourlyPerGpuCents: Int? {
            guard let total, let termHours, termHours > 0, let gpuCount, gpuCount > 0 else { return nil }
            let denom = termHours * gpuCount
            guard denom > 0 else { return nil }
            return total / denom
        }
    }

    public func reviewState(in rows: [Quote]) -> ReviewState {
        guard let review else { return .none }
        guard let row = rows.first(where: { $0.id == review }) else { return .orphaned(review) }
        return row.reason == nil ? .active(row) : .excluded(row)
    }

    public static func usd(_ cents: Int, locale: Locale = .autoupdatingCurrent) -> String {
        (Decimal(cents) / 100).formatted(.currency(code: "USD").locale(locale).presentation(.isoCode))
    }

    public static func usdc(_ cents: Int, locale: Locale = .autoupdatingCurrent) -> String {
        "\((Decimal(cents) / 100).formatted(.number.locale(locale).precision(.fractionLength(2)))) USDC"
    }

    public static func grouped(_ value: Int, locale: Locale = .autoupdatingCurrent) -> String {
        value.formatted(.number.locale(locale))
    }

    public static func plural(_ count: Int, singular: String, plural: String? = nil) -> String {
        let word = count == 1 ? singular : (plural ?? "\(singular)s")
        return "\(grouped(count)) \(word)"
    }

    public static func cleanDisplay(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else { return nil }
        return trimmed
    }

    /// Formats a bounded, overflow-safe expiry countdown (rolls up to days and UTC date beyond 30 days).
    public static func formatExpiryCountdown(
        until expiry: Date,
        now: Date
    ) -> (text: String, isUrgent: Bool, isExpired: Bool) {
        let delta = expiry.timeIntervalSince(now)
        guard delta.isFinite, delta > 0 else { return ("Expired", false, true) }
        if delta > 30 * 86_400 {
            let utc = expiry.formatted(.iso8601.year().month().day().dateSeparator(.dash))
            return ("Expires \(utc)", false, false)
        }
        let secs = Int(min(delta, Double(Int.max / 2)))
        if secs >= 48 * 3600 {
            return ("Expires in \(grouped(secs / 86_400))d", false, false)
        }
        let hours = secs / 3600
        let mins = (secs % 3600) / 60
        let text = hours > 0 ? "Expires in \(hours)h \(mins)m" : "Expires in \(max(1, mins))m"
        return (text, secs < 1800, false)
    }

    /// Builds a bounded sample `nvidia-smi` CSV probe so huge GPU counts (e.g. 999) never freeze the editor.
    public static func sampleHardwareProbe(gpu: String, count: Int, maxLines: Int = 16) -> (text: String, truncated: Bool) {
        let vram = gpu == "B200" ? 192 : (gpu == "H200" ? 141 : 80)
        let requested = max(1, count)
        let cap = max(1, maxLines)
        let emitted = min(requested, cap)
        let line = "NVIDIA \(gpu), \(vram) GiB, ECC On, NVLink 900 GB/s, 989 TFLOPS"
        return (Array(repeating: line, count: emitted).joined(separator: "\n"), requested > cap)
    }

    /// Strips control characters, line breaks, and Unicode bidi overrides so untrusted labels stay confined to a single shell comment line.
    public static func sanitizeShellComment(_ raw: String, maxChars: Int = 96) -> String {
        var cleaned = String()
        cleaned.reserveCapacity(min(raw.count, maxChars))
        for scalar in raw.unicodeScalars {
            let v = scalar.value
            if scalar.properties.generalCategory == .control
                || v == 0x2028 || v == 0x2029
                || v == 0x061C || v == 0x200E || v == 0x200F
                || (0x202A...0x202E).contains(v)
                || (0x2066...0x2069).contains(v) {
                cleaned.append(" ")
            } else {
                cleaned.unicodeScalars.append(scalar)
            }
        }
        let collapsed = cleaned.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
        return String(collapsed.prefix(max(0, maxChars)))
    }

    /// Builds a copy-only `nvidia-smi` CSV probe command with sanitized comment metadata (never auto-executed).
    public static func guardedHardwareProbeCommand(reference: String?, dealId: String) -> String {
        let cleanId = sanitizeShellComment(dealId, maxChars: 64)
        let cleanRef = reference.map { sanitizeShellComment($0, maxChars: 96) } ?? ""
        let parts = [cleanId, cleanRef].filter { !$0.isEmpty }
        let header = parts.isEmpty
            ? "# Arkhai SCM hardware probe (copy-only; paste output into Cloak Hardware Truth Verifier)"
            : "# Arkhai SCM hardware probe · \(parts.joined(separator: " · "))"
        return "\(header)\nnvidia-smi --query-gpu=name,memory.total,ecc.mode.current --format=csv,noheader"
    }

    private static func trim(_ text: String) -> String {
        text.trimmingCharacters(in: trimChars)
    }

    private static func quantity(_ text: String, digits: Int) -> Int? {
        let s = trim(text)
        guard s.utf8.count <= digits, s.wholeMatch(of: /[1-9][0-9]*/) != nil else { return nil }
        return Int(s)
    }

    public static func cents(_ text: String, allowZero: Bool = false) -> Int? {
        let s = trim(text)
        guard s.wholeMatch(of: /[0-9]{1,8}(?:\.[0-9]{1,2})?/) != nil else { return nil }
        let parts = s.split(separator: ".")
        let fraction = parts.count == 1 ? "00" : (parts[1] + "0").prefix(2)
        guard let amount = Int(String(parts[0]) + fraction) else { return nil }
        return amount > 0 || allowZero ? amount : nil
    }

    public var countValue: Int? { Self.quantity(count, digits: 3) }
    public var hoursValue: Int? { Self.quantity(hours, digits: 4) }
    public var limit: Int? { Self.cents(ceiling) }

    public var requestIssue: String? {
        if countValue == nil { return "Enter 1–999 GPUs." }
        if hoursValue == nil { return "Enter 1–9,999 whole hours." }
        if limit == nil { return "Enter a total from 0.01 to 99,999,999.99 USD." }
        return nil
    }

    public var gross: String? {
        guard let price = Self.cents(floor), let duration = Self.quantity(sellHours, digits: 4) else { return nil }
        let (product, overflow) = price.multipliedReportingOverflow(by: duration)
        return overflow ? nil : Self.usd(product)
    }

    private static func expiry(_ text: String) -> Date? {
        guard text.wholeMatch(of: /[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}Z/) != nil else { return nil }
        let full = text.dropLast() + ":00Z"
        guard let date = try? Date(String(full), strategy: .iso8601), date.ISO8601Format() == full else { return nil }
        return date
    }

    public func compare(at now: Date) -> [Quote] {
        let rows = quotes.split(whereSeparator: \.isNewline)
            .map { Self.trim(String($0)) }
            .filter { !$0.isEmpty }
            .map { $0.components(separatedBy: "|").map { Self.trim($0) } }
        guard rows.count <= 3 else {
            return [Quote(id: 0, reason: "Keep up to three quotes. No rows were compared.")]
        }
        let canonicalRefs = rows.map { $0.first?.precomposedStringWithCanonicalMapping.lowercased() }
        return rows.enumerated().map { index, fields -> Quote in
            let id = index + 1
            guard fields.count == 8 else {
                return Quote(id: id, reason: "Use all eight columns, separated by |.")
            }
            let ref = fields[0]
            guard !ref.isEmpty, ref != "?", ref.unicodeScalars.count <= 80,
                  ref.unicodeScalars.allSatisfy({ !$0.properties.isBidiControl && $0.properties.generalCategory != .control })
            else {
                return Quote(id: id, reason: "Use a public reference of 1–80 characters without control characters.")
            }
            func excluded(_ reason: String, expiryDate: Date? = nil) -> Quote {
                Quote(id: id, reference: ref, expiryDate: expiryDate, reason: reason)
            }
            guard canonicalRefs.filter({ $0 == canonicalRefs[index] }).count == 1 else {
                return excluded("Duplicate reference.")
            }
            guard let model = GPU(rawValue: fields[1].uppercased()),
                  let units = Self.quantity(fields[2], digits: 3),
                  let term = Self.quantity(fields[3], digits: 4)
            else { return excluded("Unknown GPU, count or fixed term.") }
            guard fields[4].uppercased() == "USD" else {
                return excluded("Only USD quotes can be compared.")
            }
            guard let rate = Self.cents(fields[5]) else {
                return excluded("Enter a positive hourly VM price with up to two decimals.")
            }
            guard let fees = Self.cents(fields[6], allowZero: true) else {
                return excluded("Confirm total fees. Enter 0 only if there are none.")
            }
            guard let end = Self.expiry(fields[7]) else {
                return excluded("Use a valid UTC expiry, YYYY-MM-DDTHH:mmZ.")
            }
            guard end > now else {
                return excluded("Expired. Get a fresh quote.")
            }
            guard let limit, let reqCount = countValue, let reqHours = hoursValue else {
                return excluded("Complete the request first.", expiryDate: end)
            }
            guard model == gpu, units == reqCount, term == reqHours else {
                return excluded("GPU, count or duration differs from your request.", expiryDate: end)
            }
            let (base, mulOverflow) = rate.multipliedReportingOverflow(by: term)
            let (total, addOverflow) = base.addingReportingOverflow(fees)
            guard !mulOverflow, !addOverflow else {
                return excluded("Total exceeds supported range.", expiryDate: end)
            }
            let detail = "\(Self.usd(rate))/h × \(Self.grouped(term)) h + \(Self.usd(fees)) fees · expires \(fields[7])"
            return Quote(
                id: id,
                reference: ref,
                total: total,
                detail: detail,
                expiryDate: end,
                reason: total > limit ? "Over budget." : nil,
                rateCents: rate,
                feeCents: fees,
                termHours: term,
                gpuCount: units,
                gpuModel: model
            )
        }.sorted { lhs, rhs in
            let leftTotal = lhs.reason == nil ? lhs.total : nil
            let rightTotal = rhs.reason == nil ? rhs.total : nil
            return (leftTotal ?? Int.max, lhs.id) < (rightTotal ?? Int.max, rhs.id)
        }
    }

    public func nextExpiry(after now: Date) -> Date? {
        upcomingExpiries(after: now).first
    }

    /// Returns all unique finite future quote expiry instants in ascending order (capped at 256) so `TimelineView(.explicit(...))`
    /// transitions 1st, 2nd, and 3rd staggered quotes automatically without stale visual state (Finding #17).
    public func upcomingExpiries(after now: Date) -> [Date] {
        let future = Set(
            compare(at: now).compactMap(\.expiryDate).filter {
                $0.timeIntervalSinceReferenceDate.isFinite && $0 > now && $0 < Date.distantFuture
            }
        )
        return Array(future.sorted().prefix(256))
    }

    public func selectReview(_ id: Int, at now: Date) -> ArkhaiDraft? {
        guard compare(at: now).contains(where: { $0.id == id && $0.reason == nil }) else { return nil }
        var updated = self
        updated.review = id
        updated.tab = .deals
        return updated
    }

    /// Only normalized numbers, GPU choices and validated times enter Chat.
    public func brief(_ rows: [Quote]) -> String? {
        guard let reqCount = countValue, let reqHours = hoursValue, let limit else { return nil }
        let terms = rows.compactMap { row -> String? in
            guard let total = row.total, row.reason == nil else { return nil }
            let tag = review == row.id ? " (under review)" : ""
            let detail: String = if let r = row.rateCents, let t = row.termHours, let f = row.feeCents, let exp = row.expiryDate {
                "\(Self.usd(r, locale: Self.enUS))/h × \(Self.grouped(t, locale: Self.enUS)) h + \(Self.usd(f, locale: Self.enUS)) fees · expires \(exp.ISO8601Format().dropLast(4))Z"
            } else { row.detail }
            return "Row \(row.id)\(tag) · \(Self.usd(total, locale: Self.enUS)) total · \(detail)"
        }
        return ([
            "Review only. One fixed-term Arkhai SCM VM, \(reqCount) × \(gpu.rawValue), \(Self.grouped(reqHours, locale: Self.enUS)) h, no renewal. Limit \(Self.usd(limit, locale: Self.enUS)) including fees."
        ] + terms + [
            "Check the math and flag missing evidence for fees, delivery, preemption and settlement. Use only supplied public data. Do not contact anyone, agree, pay or request access.",
            "Return up to three quotes, one per line. Use ? for unknowns, USD per whole VM and YYYY-MM-DDTHH:mmZ for expiry. Never invent quotes.",
            Self.format
        ]).joined(separator: "\n")
    }

    public func verifiedBrief(displayed: String, at now: Date) -> String? {
        brief(compare(at: now)) == displayed ? displayed : nil
    }

    /// Parses RFC3339 deal reclaim deadlines and returns unique sorted future instants (capped at 256)
    /// so `TimelineView(.explicit(...))` transitions expired escrows to Reclaimable automatically.
    public static func upcomingDealDeadlines(from isoDeadlines: [String], after now: Date) -> [Date] {
        let dates = Set(isoDeadlines.compactMap(parseISO).filter {
            $0.timeIntervalSinceReferenceDate.isFinite && $0 > now && $0 < Date.distantFuture
        })
        return Array(dates.sorted().prefix(256))
    }
}

/// Monotonic `(generation, revision)` request gate that discards stale post-`await` responses across
/// rapid network switches, SecurityProfile/Offline toggles, VRAM clicks, clear-sign previews, and clears.
public struct ArkhaiEpochGate: Equatable, Sendable {
    public enum Domain: Sendable {
        case snapshot, wallet, orderbook, route, clearSign
    }

    public struct Token: Equatable, Sendable {
        public let generation: UInt64
        public let revision: UInt64
    }

    public private(set) var snapshot: UInt64 = 0
    public private(set) var wallet: UInt64 = 0
    public private(set) var orderbook: UInt64 = 0
    public private(set) var route: UInt64 = 0
    public private(set) var clearSign: UInt64 = 0
    public private(set) var env: UInt64 = 0

    public init() {}

    public mutating func begin(_ domain: Domain) -> UInt64 {
        switch domain {
        case .snapshot:
            snapshot &+= 1
            return snapshot
        case .wallet:
            wallet &+= 1
            return wallet
        case .orderbook:
            orderbook &+= 1
            return orderbook
        case .route:
            route &+= 1
            return route
        case .clearSign:
            clearSign &+= 1
            return clearSign
        }
    }

    public mutating func beginToken(_ domain: Domain) -> Token {
        Token(generation: env, revision: begin(domain))
    }

    public func isCurrent(_ token: UInt64, for domain: Domain) -> Bool {
        switch domain {
        case .snapshot: return token == snapshot
        case .wallet: return token == wallet
        case .orderbook: return token == orderbook
        case .route: return token == route
        case .clearSign: return token == clearSign
        }
    }

    public func isCurrent(_ token: Token, for domain: Domain) -> Bool {
        token.generation == env && isCurrent(token.revision, for: domain)
    }

    public func isCurrentEnv(_ token: UInt64) -> Bool {
        token == env
    }

    public mutating func invalidateNetworkBound() {
        wallet &+= 1
        orderbook &+= 1
        route &+= 1
        clearSign &+= 1
    }

    public mutating func invalidateAll() {
        env &+= 1
        snapshot &+= 1
        invalidateNetworkBound()
    }
}

public enum ArkhaiWalletPolicy: Sendable {
    public static func createWalletBlockReason(walletTermsAccepted: Bool) -> String? {
        walletTermsAccepted ? nil : "Review and accept Wallet Terms before creating a dedicated Arkhai Wallet."
    }

    public static func liveSigningBlockReason(walletTermsAccepted: Bool) -> String? {
        walletTermsAccepted ? nil : "Review and accept Wallet Terms before signing live on-chain Arkhai transactions."
    }
}

public enum ArkhaiDealActionState: Equatable, Sendable {
    case demandExpired
    case awaitingApproveTx
    case readyToLock(resumeAfterApprove: Bool)
    case awaitingEscrowConfirm
    case readyToVerifyHardware
    case fulfilledSim
    case fulfilledLive
    case disputedWaitingDeadline(remaining: String)
    case readyToReclaim
    case awaitingReclaimConfirm
    case terminal(settled: Bool)

    public var isReadyToLock: Bool {
        if case .readyToLock = self { return true }
        return false
    }

    public static func evaluate(
        stage: String, isLive: Bool, broadcastStatus: String?, escrowUid: String?,
        reclaimDeadlineUtc: String?, now: Date
    ) -> Self {
        let expired = ArkhaiDraft.isDeadlineExpired(reclaimDeadlineUtc, at: now)
        if isLive, broadcastStatus == "reclaimPending" || broadcastStatus == "reclaimSubmitting" { return .awaitingReclaimConfirm }
        switch stage {
        case "demand":
            if isLive, broadcastStatus == "approvePending" || broadcastStatus == "lockSubmitting" { return .awaitingApproveTx }
            if expired { return .demandExpired }
            return .readyToLock(resumeAfterApprove: isLive && broadcastStatus == "approveConfirmed")
        case "escrowLocked", "arbiterCheck":
            if isLive, broadcastStatus != "confirmed", escrowUid == nil { return .awaitingEscrowConfirm }
            return .readyToVerifyHardware
        case "fulfilled": return isLive ? .fulfilledLive : .fulfilledSim
        case "disputed":
            if isLive, !expired, let dl = ArkhaiDraft.parseISO(reclaimDeadlineUtc) {
                let countdown = ArkhaiDraft.formatExpiryCountdown(until: dl, now: now).text
                    .replacingOccurrences(of: "Expires ", with: "")
                return .disputedWaitingDeadline(remaining: countdown)
            }
            return .readyToReclaim
        case "reclaimable": return .readyToReclaim
        case "settled": return .terminal(settled: true)
        case "reclaimed": return .terminal(settled: false)
        default: return .readyToLock(resumeAfterApprove: false)
        }
    }
}

public struct ArkhaiNextAction: Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case reviewWalletTerms, createWallet, openPrivacySettings, switchToMainnet, checkBalances, fundWallet,
             checkPendingTx, reclaimDeal, reviewProposals, verifyHardware, lockDeal, compareOffers, none
    }
    public let kind: Kind
    public let headline: String
    public let detail: String
    public let primaryLabel: String
    public let isAttention: Bool
}

public extension ArkhaiDraft {
    static func parseISO(_ raw: String?) -> Date? {
        guard let raw = cleanDisplay(raw) else { return nil }
        let frac = ISO8601DateFormatter()
        frac.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = frac.date(from: raw) { return d }
        let whole = ISO8601DateFormatter()
        whole.formatOptions = [.withInternetDateTime]
        return whole.date(from: raw)
    }

    static func isDeadlineExpired(_ utc: String?, at now: Date) -> Bool {
        guard let dl = parseISO(utc) else { return false }
        return now >= dl
    }

    /// Merges a registry quote line into existing normalized quotes (max 3), replacing matching references.
    static func mergeListingQuote(existing: String, newLine: String) -> String {
        let canonicalRef: (String) -> String = { line in
            let raw = line.split(separator: "|", maxSplits: 1).first ?? ""
            return raw
                .trimmingCharacters(in: .whitespaces)
                .precomposedStringWithCanonicalMapping
                .lowercased()
        }
        let newRef = canonicalRef(newLine)
        var lines = existing
            .split(whereSeparator: \.isNewline)
            .map(String.init)
            .filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        lines.removeAll { !newRef.isEmpty && canonicalRef($0) == newRef }
        return (lines.prefix(2) + [newLine]).joined(separator: "\n")
    }

    static func canDismissDeal(
        stage: String,
        approveTxHash: String?,
        escrowTxHash: String?,
        reclaimTxHash: String?,
        escrowUid: String?,
        broadcastStatus: String?
    ) -> Bool {
        let inFlight: Set<String> = [
            "lockSubmitting", "approvePending", "pendingReceipt", "reclaimPending", "reclaimSubmitting",
        ]
        let isBusyStatus = broadcastStatus.map { inFlight.contains($0) } ?? false
        return stage == "demand"
            && approveTxHash == nil
            && escrowTxHash == nil
            && reclaimTxHash == nil
            && escrowUid == nil
            && !isBusyStatus
    }

    static func resolvedRestageLiveMode(
        requestedLive: Bool?,
        liveModeEnabled: Bool,
        network: String
    ) -> Bool {
        let supported = network == "ethereumMainnet" || network == "baseSepolia"
        return (requestedLive ?? liveModeEnabled) && supported
    }

    enum DealFilter: String, CaseIterable, Sendable {
        case all = "All"
        case active = "Active"
        case pendingTx = "Pending Tx"
        case reclaimable = "Reclaimable"
        case done = "Done"
    }

    static func isInFlightBroadcast(_ status: String?, isLive: Bool) -> Bool {
        guard isLive, let status else { return false }
        return [
            "lockSubmitting", "approvePending", "pendingReceipt", "reclaimPending", "reclaimSubmitting",
        ].contains(status)
    }

    static func dealMatchesFilter(
        stage: String,
        isLive: Bool,
        broadcastStatus: String?,
        filter: DealFilter
    ) -> Bool {
        switch filter {
        case .all: true
        case .active: ["demand", "escrowLocked", "arbiterCheck", "fulfilled"].contains(stage)
        case .pendingTx: isInFlightBroadcast(broadcastStatus, isLive: isLive)
        case .reclaimable: stage == "reclaimable" || stage == "disputed"
        case .done: stage == "settled" || stage == "reclaimed"
        }
    }

    static func matchesSearch(_ query: String, fields: [String?]) -> Bool {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return true }
        return fields.contains { $0?.localizedCaseInsensitiveContains(q) == true }
    }

    static func nextAction(
        liveMode: Bool,
        network: String,
        postureAllowed: Bool,
        walletTermsAccepted: Bool,
        hasWallet: Bool,
        walletChecked: Bool,
        hasMinGas: Bool,
        usdcMicro: UInt64,
        dealStates: [ArkhaiDealActionState],
        pendingLiveProposals: Int,
        hasQuotes: Bool
    ) -> ArkhaiNextAction? {
        let netName = network == "baseSepolia" ? "Base Sepolia" : "Ethereum Mainnet"
        func act(
            _ kind: ArkhaiNextAction.Kind, _ headline: String, _ detail: String,
            _ label: String, attention: Bool = true
        ) -> ArkhaiNextAction {
            ArkhaiNextAction(kind: kind, headline: headline, detail: detail, primaryLabel: label, isAttention: attention)
        }
        if liveMode, !postureAllowed {
            return act(.openPrivacySettings, "Live mode paused by privacy settings",
                       "Direct HTTPS requires Private Cloud with Offline Session off — or switch to Simulation.", "Open Privacy Settings")
        }
        if liveMode, network == "baseMainnet" {
            return act(.switchToMainnet, "Base Mainnet is read-only",
                       "Alkahest escrow is live on Ethereum Mainnet and Base Sepolia.", "Switch to Ethereum Mainnet")
        }
        if liveMode, !walletTermsAccepted {
            return act(.reviewWalletTerms, "Accept Wallet Terms for live escrow",
                       "Review self-custody terms before creating or signing with your Arkhai Wallet.", "Review Wallet Terms…")
        }
        if liveMode, !hasWallet {
            return act(.createWallet, "Create your dedicated Arkhai Wallet",
                       "Isolated from Venice/Base wallets and backed up in .cloakvault.", "Create Arkhai Wallet")
        }
        if liveMode, !walletChecked {
            return act(.checkBalances, "Check Arkhai Wallet balances",
                       "Verify USDC + ETH gas on \(netName) before locking.", "Refresh Balances", attention: false)
        }
        if liveMode, (!hasMinGas || usdcMicro == 0) {
            let need = (!hasMinGas && usdcMicro == 0) ? "ETH gas and USDC" : (!hasMinGas ? "ETH for gas" : "USDC")
            return act(.fundWallet, "Fund Arkhai Wallet with \(need)",
                       "Copy your Arkhai address to fund on \(netName), or test risk-free in Simulation.", "Copy Address")
        }
        let hasPendingTx = dealStates.contains(.awaitingApproveTx)
            || dealStates.contains(.awaitingEscrowConfirm)
            || dealStates.contains(.awaitingReclaimConfirm)
        if hasPendingTx {
            return act(.checkPendingTx, "On-chain transaction confirming",
                       "Check status in Deals to capture receipts and Escrow UIDs.", "Open Deals", attention: false)
        }
        if dealStates.contains(.readyToReclaim) {
            return act(.reclaimDeal, "Escrow ready to reclaim (100%)",
                       "Open Deals to recover escrowed funds cleanly.", "Open Deals")
        }
        if pendingLiveProposals > 0 {
            return act(.reviewProposals, "\(plural(pendingLiveProposals, singular: "agent proposal")) waiting",
                       "Review and approve or decline coding-agent compute proposals.", "Review Proposals")
        }
        if dealStates.contains(.readyToVerifyHardware) {
            return act(.verifyHardware, "Verify delivered GPU hardware",
                       "Open Deals and paste nvidia-smi output to verify hardware before settling.", "Open Deals", attention: false)
        }
        if dealStates.contains(where: \.isReadyToLock) {
            return act(.lockDeal, "Staged deal ready to lock",
                       "Confirm compute terms and authorize escrow with Touch ID in Deals.", "Open Deals", attention: false)
        }
        if dealStates.contains(.demandExpired) {
            return act(.lockDeal, "Staged deal deadline passed",
                       "Open Deals to re-stage fresh terms or dismiss the expired draft.", "Open Deals")
        }
        if dealStates.isEmpty {
            let emptyDetail = hasQuotes
                ? "Review your compared offers below and select Start Escrow."
                : "Load example offers or connect a live SCM registry to compare GPU deals."
            return act(.compareOffers, "Start your first Alkahest escrow", emptyDetail,
                       hasQuotes ? "View Offers" : "Try Example Offers", attention: false)
        }
        return nil
    }
}
