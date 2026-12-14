import Foundation

/// Input descriptor for grouping GGUF quantization options (including multi-shard split GGUFs).
public struct SwarmQuantFileInput: Equatable, Sendable {
    public let path: String
    public let sizeBytes: UInt64

    public init(path: String, sizeBytes: UInt64 = 0) {
        self.path = path
        self.sizeBytes = sizeBytes
    }
}

/// A selectable quantization option presented in Swarm pickers.
/// Split GGUF shard families (`*-00001-of-00003.gguf`..`*-00003-of-00003.gguf`) are always
/// grouped into a single option carrying aggregate byte size and every sibling shard path.
public struct SwarmQuantOption: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let displayName: String
    public let totalBytes: UInt64
    public let shardCount: Int
    public let expectedShardCount: Int
    public let isComplete: Bool
    public let includePatterns: [String]

    public init(
        id: String,
        displayName: String,
        totalBytes: UInt64,
        shardCount: Int,
        expectedShardCount: Int,
        isComplete: Bool,
        includePatterns: [String]
    ) {
        self.id = id
        self.displayName = displayName
        self.totalBytes = totalBytes
        self.shardCount = shardCount
        self.expectedShardCount = expectedShardCount
        self.isComplete = isComplete
        self.includePatterns = includePatterns
    }
}

/// Parsed split GGUF shard identity (`<prefix>-NNNNN-of-MMMMM.gguf`).
public struct SwarmGGUFShardInfo: Equatable, Sendable {
    public let familyKey: String
    public let displayPrefix: String
    public let index: Int
    public let total: Int

    public init(familyKey: String, displayPrefix: String, index: Int, total: Int) {
        self.familyKey = familyKey
        self.displayPrefix = displayPrefix
        self.index = index
        self.total = total
    }
}

/// Complete filter/source tuple identifying a Swarm catalog browse query.
public struct SwarmBrowseQueryKey: Equatable, Sendable {
    public let mirrorURL: String
    public let useTorControlPlane: Bool
    public let offlineSnapshotOnly: Bool
    public let searchQuery: String
    public let healthFilter: String
    public let safeOnly: Bool
    public let officialOnly: Bool

    public init(
        mirrorURL: String,
        useTorControlPlane: Bool,
        offlineSnapshotOnly: Bool,
        searchQuery: String,
        healthFilter: String,
        safeOnly: Bool,
        officialOnly: Bool = false
    ) {
        self.mirrorURL = mirrorURL
        self.useTorControlPlane = useTorControlPlane
        self.offlineSnapshotOnly = offlineSnapshotOnly
        self.searchQuery = searchQuery
        self.healthFilter = healthFilter
        self.safeOnly = safeOnly
        self.officialOnly = officialOnly
    }
}

/// Deterministic state machine for Swarm catalog browsing:
/// - Tracks the exact active `SwarmBrowseQueryKey` so programmatic filter presets (e.g. "Browse Endangered")
///   do not trigger SwiftUI `.onChange` self-cancellation of the request they just launched.
/// - Manages real backend pagination (`offset` / `limit`, deduped page append, loaded vs total counts).
public struct SwarmBrowseState<Item: Identifiable & Sendable>: Sendable where Item.ID: Hashable & Sendable {
    public static var pageSize: Int { 25 }
    public static var initialVisibleLimit: Int { 8 }
    public static var visibleStep: Int { 12 }

    public private(set) var seq: Int = 0
    public private(set) var activeQueryKey: SwarmBrowseQueryKey?
    public private(set) var isLoadingInitial: Bool = false
    public private(set) var isLoadingMore: Bool = false
    public private(set) var items: [Item] = []
    public private(set) var totalMatches: UInt64 = 0
    public private(set) var nextBackendOffset: UInt64 = 0
    public private(set) var hasMoreBackendPages: Bool = false
    public private(set) var hasResult: Bool = false
    public private(set) var lastError: String?
    public var visibleLimit: Int = 8

    public init() {}

    public var isBusy: Bool { isLoadingInitial || isLoadingMore }
    public var visibleCount: Int { min(visibleLimit, items.count) }
    public var canRevealMoreLoadedRows: Bool { items.count > visibleCount }
    public var canLoadMoreFromBackend: Bool {
        !isLoadingInitial && !isLoadingMore && hasMoreBackendPages && !canRevealMoreLoadedRows
    }

    public var paginationSummaryText: String {
        if totalMatches > UInt64(items.count) {
            return "Showing \(visibleCount.formatted()) of \(items.count.formatted()) loaded (\(totalMatches.formatted()) total matches)"
        }
        let noun = items.count == 1 ? "match" : "matches"
        return "Showing \(visibleCount.formatted()) of \(items.count.formatted()) \(noun)"
    }

    public mutating func invalidate() {
        seq += 1
        activeQueryKey = nil
        isLoadingInitial = false
        isLoadingMore = false
        items = []
        totalMatches = 0
        nextBackendOffset = 0
        hasMoreBackendPages = false
        hasResult = false
        lastError = nil
        visibleLimit = Self.initialVisibleLimit
    }

    /// Invalidates stale results ONLY when the current UI query diverges from the query that
    /// started the active or displayed fetch. Returns `true` if invalidation occurred.
    @discardableResult
    public mutating func invalidateIfQueryChanged(current: SwarmBrowseQueryKey) -> Bool {
        if activeQueryKey == current {
            return false
        }
        invalidate()
        return true
    }

    public mutating func beginInitialLoad(for queryKey: SwarmBrowseQueryKey) -> (seq: Int, offset: Int, limit: Int) {
        invalidate()
        activeQueryKey = queryKey
        isLoadingInitial = true
        return (seq: seq, offset: 0, limit: Self.pageSize)
    }

    public mutating func beginLoadMore(for queryKey: SwarmBrowseQueryKey) -> (seq: Int, offset: Int, limit: Int)? {
        guard !isLoadingInitial, !isLoadingMore, hasMoreBackendPages, activeQueryKey == queryKey else {
            return nil
        }
        seq += 1
        isLoadingMore = true
        lastError = nil
        let safeOffset = Int(min(nextBackendOffset, UInt64(Int.max)))
        return (seq: seq, offset: safeOffset, limit: Self.pageSize)
    }

    @discardableResult
    public mutating func applyPage(
        seq responseSeq: Int,
        append: Bool,
        pageItems: [Item],
        total: UInt64,
        backendNextOffset: UInt64?,
        backendHasMore: Bool?
    ) -> Bool {
        guard responseSeq == seq else { return false }
        isLoadingInitial = false
        isLoadingMore = false
        hasResult = true
        totalMatches = total
        lastError = nil

        if append {
            var seen = Set(items.map(\.id))
            for item in pageItems where seen.insert(item.id).inserted {
                items.append(item)
            }
            visibleLimit = max(visibleLimit, items.count)
        } else {
            var seen = Set<Item.ID>()
            var deduped: [Item] = []
            deduped.reserveCapacity(pageItems.count)
            for item in pageItems where seen.insert(item.id).inserted {
                deduped.append(item)
            }
            items = deduped
            visibleLimit = Self.initialVisibleLimit
        }

        if let explicitNext = backendNextOffset {
            nextBackendOffset = explicitNext
        } else {
            let base = append ? nextBackendOffset : 0
            nextBackendOffset = base &+ UInt64(pageItems.count)
        }

        if let explicitMore = backendHasMore {
            hasMoreBackendPages = explicitMore
        } else {
            hasMoreBackendPages = !pageItems.isEmpty && nextBackendOffset < total
        }
        return true
    }

    @discardableResult
    public mutating func fail(seq responseSeq: Int, message: String) -> Bool {
        guard responseSeq == seq else { return false }
        isLoadingInitial = false
        isLoadingMore = false
        lastError = message
        return true
    }
}

/// Pinned Pirate Face listing identity carried from user inspection into HTTPS or P2P execution.
public struct SwarmPirateFaceDownloadPin: Equatable, Sendable {
    public let repoId: String
    public let expectedRevision: String
    public let expectedInfohash: String
    public let expectedManifestFingerprint: String?
    public let quant: String?
    public let includePatterns: [String]
    public let licenseHint: String?

    public init(
        repoId: String,
        expectedRevision: String,
        expectedInfohash: String,
        expectedManifestFingerprint: String?,
        quant: String?,
        includePatterns: [String],
        licenseHint: String?
    ) {
        self.repoId = repoId
        self.expectedRevision = expectedRevision
        self.expectedInfohash = expectedInfohash
        self.expectedManifestFingerprint = expectedManifestFingerprint
        self.quant = quant
        self.includePatterns = includePatterns
        self.licenseHint = licenseHint
    }
}

/// Deterministic lifecycle controller for the Pirate Face quant inspection card.
/// Closing the card increments `seq` and clears `isLoading`, ensuring any in-flight `Load Quant`
/// or `Inspect Quants` request cannot reopen a dismissed card upon completion.
public struct SwarmPirateFaceLookupState<Lookup: Sendable>: Sendable {
    public private(set) var seq: Int = 0
    public private(set) var isLoading: Bool = false
    public private(set) var lookup: Lookup?
    public var selectedQuantID: String = ""
    public var selectedOptionID: String = ""
    public var licenseHint: String?
    public var pendingP2P: SwarmPirateFaceDownloadPin?
    public private(set) var lastError: String?

    public init() {}

    public mutating func beginLookup(licenseHint: String?) -> Int {
        seq += 1
        isLoading = true
        lastError = nil
        self.licenseHint = licenseHint
        return seq
    }

    public mutating func close() {
        seq += 1
        isLoading = false
        lookup = nil
        selectedQuantID = ""
        selectedOptionID = ""
        licenseHint = nil
        pendingP2P = nil
        lastError = nil
    }

    @discardableResult
    public mutating func complete(seq responseSeq: Int, value: Lookup, defaultQuantID: String) -> Bool {
        guard responseSeq == seq else { return false }
        isLoading = false
        lookup = value
        selectedQuantID = defaultQuantID
        selectedOptionID = ""
        lastError = nil
        return true
    }

    @discardableResult
    public mutating func fail(seq responseSeq: Int, message: String) -> Bool {
        guard responseSeq == seq else { return false }
        isLoading = false
        lastError = message
        return true
    }
}

/// Remote lookup status returned by `models.openface_find_sha256`.
public enum SwarmRemoteLookupStatus: String, Equatable, Sendable {
    case skipped
    case ok
    case unavailable
    case policyDenied = "policy_denied"
}

/// Explicit presentation state for SHA-256 provenance results, keeping offline zero-egress
/// lookups, clean empty-200 online lookups, and remote Pirate Face outages strictly distinct.
public enum SwarmSha256BannerState: Equatable, Sendable {
    case offlineNoLocalMatches(canSearchPirateFaceOnline: Bool)
    case offlineWithLocalMatches(canSearchPirateFaceOnline: Bool)
    case onlineCheckedNoMatches
    case onlineMatchesFound
    case pirateFaceUnavailable(error: String, canRetry: Bool)
    case pirateFacePolicyDenied(error: String)
}

/// Pure, testable Swarm client helpers shared between `RegentsCloak` UI and `CloakTests`.
public enum SwarmClientLogic {
    /// Offline SHA-256 inspect MUST NEVER trigger a remote Pirate Face POST automatically.
    public static func offlineSha256InspectIncludesPirateFace() -> Bool {
        false
    }

    /// Preserves non-empty selective quant patterns when retrying a failed HTTPS or P2P transfer.
    public static func retryIncludePatterns(from persisted: [String]?) -> [String] {
        (persisted ?? [])
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    /// Identifies FFI error codes indicating a Pirate Face listing drifted between inspection and download.
    public static func isPirateFaceCatalogChangedErrorCode(_ code: String?) -> Bool {
        code == "pirateface_catalog_changed"
    }

    /// OpenFace v0.4.0 Day-1 WebSeed clarity: never display `0 seeders` as if an archive were
    /// unpullable when verified HTTPS WebSeeds remain available.
    public static func seederClarityLabel(_ seederCount: UInt64) -> String {
        if seederCount == 0 {
            return "0 P2P · Verified HTTPS WebSeed active"
        }
        return "\(seederCount.formatted()) \(seederCount == 1 ? "seeder" : "seeders")"
    }

    /// Parses `<prefix>-NNNNN-of-MMMMM.gguf` (case-insensitive) while rejecting `mmproj`/`imatrix`
    /// companions and invalid shard bounds (`total < 2`, `index < 1`, or `index > total`).
    public static func parseGGUFShardFamily(_ path: String) -> SwarmGGUFShardInfo? {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count > 5, trimmed.lowercased().hasSuffix(".gguf") else {
            return nil
        }
        let stemEnd = trimmed.index(trimmed.endIndex, offsetBy: -5)
        let stem = trimmed[..<stemEnd]
        let lowerBase = (stem.split(separator: "/").last.map(String.init) ?? String(stem)).lowercased()
        if lowerBase.hasPrefix("mmproj") || lowerBase.contains("imatrix") {
            return nil
        }
        guard let ofRange = stem.range(of: "-of-", options: [.backwards, .caseInsensitive]) else {
            return nil
        }
        let totalSub = stem[ofRange.upperBound...]
        guard (1...6).contains(totalSub.count), totalSub.utf8.allSatisfy({ $0 >= 48 && $0 <= 57 }),
              let total = Int(totalSub), total >= 2 else {
            return nil
        }
        let left = stem[..<ofRange.lowerBound]
        guard let dashIdx = left.lastIndex(of: "-") else {
            return nil
        }
        let indexSub = left[left.index(after: dashIdx)...]
        guard (1...6).contains(indexSub.count), indexSub.utf8.allSatisfy({ $0 >= 48 && $0 <= 57 }),
              let index = Int(indexSub), index >= 1, index <= total else {
            return nil
        }
        let prefix = String(left[..<dashIdx])
        let prefixBase = prefix.split(separator: "/").last.map(String.init) ?? prefix
        guard !prefixBase.isEmpty else {
            return nil
        }
        return SwarmGGUFShardInfo(
            familyKey: prefix.lowercased(),
            displayPrefix: prefix,
            index: index,
            total: total
        )
    }

    /// Groups selectable GGUF files into complete quantization options so split GGUF shards are
    /// never exposed individually without their sibling shards.
    public static func groupGGUFQuantOptions(_ files: [SwarmQuantFileInput]) -> [SwarmQuantOption] {
        struct ShardBucket {
            let familyKey: String
            let displayPrefix: String
            let total: Int
            var shards: [(index: Int, file: SwarmQuantFileInput)]
        }

        enum EntryRef {
            case standalone(SwarmQuantFileInput)
            case bucket(String)
        }

        var order: [EntryRef] = []
        var buckets: [String: ShardBucket] = [:]
        var seenPaths = Set<String>()

        for file in files {
            let trimmedPath = file.path.trimmingCharacters(in: .whitespacesAndNewlines)
            let lower = trimmedPath.lowercased()
            let base = lower.split(separator: "/").last.map(String.init) ?? lower
            guard lower.hasSuffix(".gguf"), !base.hasPrefix("mmproj"), !base.contains("imatrix") else {
                continue
            }
            guard seenPaths.insert(trimmedPath).inserted else {
                continue
            }
            let normalizedFile = SwarmQuantFileInput(path: trimmedPath, sizeBytes: file.sizeBytes)
            if let shard = parseGGUFShardFamily(trimmedPath) {
                let bucketKey = "\(shard.familyKey)#of#\(shard.total)"
                if var existing = buckets[bucketKey] {
                    existing.shards.append((shard.index, normalizedFile))
                    buckets[bucketKey] = existing
                } else {
                    buckets[bucketKey] = ShardBucket(
                        familyKey: shard.familyKey,
                        displayPrefix: shard.displayPrefix,
                        total: shard.total,
                        shards: [(shard.index, normalizedFile)]
                    )
                    order.append(.bucket(bucketKey))
                }
            } else {
                order.append(.standalone(normalizedFile))
            }
        }

        var options: [SwarmQuantOption] = []
        options.reserveCapacity(order.count)
        for entry in order {
            switch entry {
            case .standalone(let file):
                options.append(SwarmQuantOption(
                    id: file.path,
                    displayName: file.path,
                    totalBytes: file.sizeBytes,
                    shardCount: 1,
                    expectedShardCount: 1,
                    isComplete: true,
                    includePatterns: [file.path]
                ))
            case .bucket(let bucketKey):
                guard let bucket = buckets[bucketKey] else { continue }
                let sorted = bucket.shards.sorted {
                    if $0.index != $1.index { return $0.index < $1.index }
                    return $0.file.path < $1.file.path
                }
                let uniqueIndices = Set(sorted.map(\.index))
                let isComplete = (1...bucket.total).allSatisfy { uniqueIndices.contains($0) }
                let totalBytes = sorted.reduce(UInt64(0)) { acc, item in
                    let (sum, overflow) = acc.addingReportingOverflow(item.file.sizeBytes)
                    return overflow ? UInt64.max : sum
                }
                let displayName = isComplete
                    ? "\(bucket.displayPrefix) (\(sorted.count) shards)"
                    : "\(bucket.displayPrefix) (\(sorted.count)/\(bucket.total) shards · incomplete)"
                options.append(SwarmQuantOption(
                    id: "shard-family:\(bucket.familyKey):\(bucket.total)",
                    displayName: displayName,
                    totalBytes: totalBytes,
                    shardCount: sorted.count,
                    expectedShardCount: bucket.total,
                    isComplete: isComplete,
                    includePatterns: sorted.map(\.file.path)
                ))
            }
        }
        return options
    }

    /// Resolves the `includePatterns` payload for a selected quant option ID (`""` = all files).
    public static func includePatterns(forSelectedOptionID selectedID: String, in options: [SwarmQuantOption]) -> [String] {
        guard !selectedID.isEmpty else { return [] }
        return options.first(where: { $0.id == selectedID })?.includePatterns ?? []
    }

    /// Maps backend SHA-256 provenance status into an honest UI banner state so transport or
    /// server errors never collapse into "No matches found".
    public static func evaluateSha256Banner(
        openfaceHitCount: Int,
        piratefaceHitCount: Int,
        statusRaw: String?,
        error: String?,
        canQueryControlPlane: Bool
    ) -> SwarmSha256BannerState {
        let status = statusRaw.flatMap(SwarmRemoteLookupStatus.init(rawValue:)) ?? .skipped
        let cleanError = error?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        switch status {
        case .unavailable:
            let msg = cleanError.isEmpty ? "Remote lookup failed or timed out." : cleanError
            return .pirateFaceUnavailable(error: msg, canRetry: canQueryControlPlane)
        case .policyDenied:
            let msg = cleanError.isEmpty ? "Blocked by active privacy mode." : cleanError
            return .pirateFacePolicyDenied(error: msg)
        case .skipped:
            if openfaceHitCount == 0 {
                return .offlineNoLocalMatches(canSearchPirateFaceOnline: canQueryControlPlane)
            }
            return .offlineWithLocalMatches(canSearchPirateFaceOnline: canQueryControlPlane)
        case .ok:
            if openfaceHitCount == 0 && piratefaceHitCount == 0 {
                return .onlineCheckedNoMatches
            }
            return .onlineMatchesFound
        }
    }
}
