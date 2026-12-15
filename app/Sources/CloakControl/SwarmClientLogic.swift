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
}

/// Parsed split GGUF shard identity (`<prefix>-NNNNN-of-MMMMM.gguf`).
public struct SwarmGGUFShardInfo: Equatable, Sendable {
    public let familyKey: String
    public let displayPrefix: String
    public let index: Int
    public let total: Int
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
    public let categoryFilter: String
    public let sortBy: String
    public let fitsMachineOnly: Bool

    public init(
        mirrorURL: String,
        useTorControlPlane: Bool,
        offlineSnapshotOnly: Bool,
        searchQuery: String,
        healthFilter: String,
        safeOnly: Bool,
        officialOnly: Bool = false,
        categoryFilter: String = "all",
        sortBy: String = "recommended",
        fitsMachineOnly: Bool = false
    ) {
        self.mirrorURL = mirrorURL
        self.useTorControlPlane = useTorControlPlane
        self.offlineSnapshotOnly = offlineSnapshotOnly
        self.searchQuery = searchQuery
        self.healthFilter = healthFilter
        self.safeOnly = safeOnly
        self.officialOnly = officialOnly
        self.categoryFilter = categoryFilter
        self.sortBy = sortBy
        self.fitsMachineOnly = fitsMachineOnly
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
    public let estimatedBytes: UInt64

    public init(
        repoId: String,
        expectedRevision: String,
        expectedInfohash: String,
        expectedManifestFingerprint: String?,
        quant: String?,
        includePatterns: [String],
        licenseHint: String?,
        estimatedBytes: UInt64 = 0
    ) {
        self.repoId = repoId
        self.expectedRevision = expectedRevision
        self.expectedInfohash = expectedInfohash
        self.expectedManifestFingerprint = expectedManifestFingerprint
        self.quant = quant
        self.includePatterns = includePatterns
        self.licenseHint = licenseHint
        self.estimatedBytes = estimatedBytes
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
    public var estimatedBytes: UInt64 = 0
    public var pendingP2P: SwarmPirateFaceDownloadPin?
    public private(set) var lastError: String?

    public init() {}

    public mutating func beginLookup(licenseHint: String?, estimatedBytes: UInt64 = 0) -> Int {
        seq += 1
        isLoading = true
        lastError = nil
        self.licenseHint = licenseHint
        if estimatedBytes > 0 {
            self.estimatedBytes = estimatedBytes
        }
        return seq
    }

    public mutating func close() {
        seq += 1
        isLoading = false
        lookup = nil
        selectedQuantID = ""
        selectedOptionID = ""
        licenseHint = nil
        estimatedBytes = 0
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

/// Canonical security-posture decision for OpenFace / Model Swarm browsing, downloads, and Tor routing.
/// Uses Cloak's exact profile titles ("Local only", "Anon only", "All modes") and fails closed on unknown inputs.
public struct SwarmPostureDecision: Equatable, Sendable {
    public let httpsAllowed: Bool
    public let p2pModeAllowed: Bool
    public let p2pAllowed: Bool
    public let torControlPlaneAllowed: Bool
    public let effectiveControlPlaneTor: Bool
    public let canQueryControlPlane: Bool
    public let canBrowseCatalog: Bool
    public let needsStartTor: Bool
    public let canOfferLocalSnapshotSwitch: Bool
    public let canOfferClearnetOpenFaceSwitch: Bool
    public let catalogBlockedReason: String?
    public let spotlightTorBlockedReason: String?
    public let httpsBlockedReason: String?
    public let p2pBlockedReason: String?
}

/// Pre-flight disk-space check matching Rust `coordinator.rs` reservation math
/// (`payload * (supportsHardLinks ? 1 : 2) + clamp(payload / 10, 1 MiB, 256 MiB)`).
public enum SwarmDiskCheckResult: Equatable, Sendable {
    case unknown
    case sufficient(requiredBytes: UInt64, availableBytes: UInt64)
    case insufficient(
        requiredBytes: UInt64,
        availableBytes: UInt64,
        shortfallBytes: UInt64,
        requiresDoubleSpace: Bool
    )
}

/// Pure, testable Swarm client helpers shared between `RegentsCloak` UI and `CloakTests`.
public enum SwarmClientLogic {
    /// Evaluates the full privacy-mode, Offline Session, Tor, `.onion`, Local Snapshot, and helper matrix.
    public static func evaluatePosture(
        profileRaw: String,
        offlineSessionEnforced: Bool,
        useTorControlPlane: Bool,
        mirrorIsOnion: Bool,
        torSocketAvailable: Bool,
        offlineSnapshotOnly: Bool,
        sandboxEnforced: Bool,
        workerBinaryAvailable: Bool
    ) -> SwarmPostureDecision {
        let isLocalOnly = profileRaw == "localOnly"
        let isAnonOnly = profileRaw == "anonCloud"
        let isAllModes = profileRaw == "privateCloud"
        let knownProfile = isLocalOnly || isAnonOnly || isAllModes

        let httpsAllowed = !offlineSessionEnforced && isAllModes
        let p2pModeAllowed = !offlineSessionEnforced && isAllModes
        let p2pAllowed = p2pModeAllowed && sandboxEnforced && workerBinaryAvailable
        let torControlPlaneAllowed = !offlineSessionEnforced && (isAnonOnly || isAllModes)
        let effectiveControlPlaneTor = useTorControlPlane || mirrorIsOnion || isAnonOnly
        let canQueryControlPlane = !offlineSessionEnforced && knownProfile && (
            effectiveControlPlaneTor ? (torControlPlaneAllowed && torSocketAvailable) : httpsAllowed
        )
        let canBrowseCatalog = offlineSnapshotOnly || canQueryControlPlane
        let needsStartTor = !offlineSessionEnforced && effectiveControlPlaneTor && torControlPlaneAllowed && !torSocketAvailable
        let localOnlyNetworkBlocked = !offlineSessionEnforced && isLocalOnly

        let localOnlyCopy = "External catalog lookups are off in Local only mode (zero external egress). Switch to All modes (or Anon only for Tor), or use Local Snapshot."
        let catalogBlockedReason: String?
        if canBrowseCatalog {
            catalogBlockedReason = nil
        } else if offlineSessionEnforced {
            catalogBlockedReason = "Offline Session is active. Switch to Local Snapshot to search your cached Ed25519-verified catalog with zero network egress."
        } else if localOnlyNetworkBlocked {
            catalogBlockedReason = localOnlyCopy
        } else if needsStartTor {
            catalogBlockedReason = "Start Tor to query .onion or Tor-routed catalog mirrors, or switch to Local Snapshot."
        } else {
            catalogBlockedReason = "Browsing requires All modes (or Anon only with Tor) and Offline Session off, or Local Snapshot."
        }

        let httpsBlockedReason: String?
        if httpsAllowed {
            httpsBlockedReason = nil
        } else if offlineSessionEnforced {
            httpsBlockedReason = "Downloads are paused while Offline Session is on."
        } else if isLocalOnly {
            httpsBlockedReason = "Direct HTTPS downloads are off in Local only mode (zero external egress). Switch to All modes to download, or use Local Snapshot."
        } else if isAnonOnly {
            httpsBlockedReason = "Direct HTTPS downloads are off in Anon only mode. Switch to All modes to download."
        } else {
            httpsBlockedReason = "Direct HTTPS downloads are disabled in the active privacy mode."
        }

        let p2pBlockedReason: String?
        if p2pAllowed {
            p2pBlockedReason = nil
        } else if offlineSessionEnforced {
            p2pBlockedReason = "P2P is paused while Offline Session is on."
        } else if !isAllModes {
            p2pBlockedReason = "P2P requires All modes."
        } else {
            p2pBlockedReason = "P2P requires the confined transfer helper."
        }

        return SwarmPostureDecision(
            httpsAllowed: httpsAllowed,
            p2pModeAllowed: p2pModeAllowed,
            p2pAllowed: p2pAllowed,
            torControlPlaneAllowed: torControlPlaneAllowed,
            effectiveControlPlaneTor: effectiveControlPlaneTor,
            canQueryControlPlane: canQueryControlPlane,
            canBrowseCatalog: canBrowseCatalog,
            needsStartTor: needsStartTor,
            canOfferLocalSnapshotSwitch: !offlineSnapshotOnly && !canBrowseCatalog,
            canOfferClearnetOpenFaceSwitch: false,
            catalogBlockedReason: catalogBlockedReason,
            spotlightTorBlockedReason: localOnlyNetworkBlocked ? localOnlyCopy : nil,
            httpsBlockedReason: httpsBlockedReason,
            p2pBlockedReason: p2pBlockedReason
        )
    }

    /// Computes required staging + commit disk space matching Rust `coordinator.rs` (`STORE-03`).
    public static func requiredDownloadBytes(payloadBytes: UInt64, supportsHardLinks: Bool) -> UInt64 {
        let oneMiB: UInt64 = 1_048_576
        let maxOverhead: UInt64 = 256 * oneMiB
        let overhead = min(max(payloadBytes / 10, oneMiB), maxOverhead)
        let (doubled, doubledOverflow) = payloadBytes.multipliedReportingOverflow(by: 2)
        let baseSpace = supportsHardLinks ? payloadBytes : (doubledOverflow ? UInt64.max : doubled)
        let (total, totalOverflow) = baseSpace.addingReportingOverflow(overhead)
        return totalOverflow ? UInt64.max : total
    }

    /// Resolves payload bytes for either a selected quantization option or the full listing.
    public static func selectedDownloadBytes(
        itemTotalBytes: UInt64,
        selectedOptionID: String,
        options: [SwarmQuantOption]
    ) -> UInt64 {
        if !selectedOptionID.isEmpty,
           let opt = options.first(where: { $0.id == selectedOptionID }),
           opt.totalBytes > 0 {
            return opt.totalBytes
        }
        return itemTotalBytes
    }

    /// Evaluates whether the destination volume has enough free space before starting a download.
    public static func checkDownloadDiskSpace(
        payloadBytes: UInt64,
        availableBytes: UInt64?,
        supportsHardLinks: Bool
    ) -> SwarmDiskCheckResult {
        guard payloadBytes > 0, let availableBytes else {
            return .unknown
        }
        let required = requiredDownloadBytes(payloadBytes: payloadBytes, supportsHardLinks: supportsHardLinks)
        if availableBytes >= required {
            return .sufficient(requiredBytes: required, availableBytes: availableBytes)
        }
        return .insufficient(
            requiredBytes: required,
            availableBytes: availableBytes,
            shortfallBytes: required - availableBytes,
            requiresDoubleSpace: !supportsHardLinks
        )
    }

    /// Formats an actionable disk-space blocker message for insufficient free space.
    public static func diskSpaceInsufficientMessage(
        _ check: SwarmDiskCheckResult,
        formatBytes: (UInt64) -> String
    ) -> String? {
        guard case .insufficient(let required, let available, let shortfall, let doubleSpace) = check else {
            return nil
        }
        let note = doubleSpace ? " (2× reserved on volumes without hard links)" : ""
        return "Not enough disk space: need \(formatBytes(required))\(note), \(formatBytes(available)) free. Free at least \(formatBytes(shortfall)) or pick a smaller quant."
    }

    /// Translates low-level Rust FFI errors into calm, actionable user copy without hiding failures.
    public static func friendlyError(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return "Operation failed. Try again."
        }
        let lower = trimmed.lowercased()
        let rules: [([String], String)] = [
            (["symlink", "eloop", "clone_nofollow", "non-regular"],
             "Cloak blocked a symbolic link or non-regular file for safety. Choose a folder with real model files instead of symlinks."),
            (["ed25519", "witness verification", "invalid attestation", "signature_v2", "infohash_v1", "infohash_v2", "piece_length", "hashmismatch", "size mismatch", "failed verification"],
             "Verification blocked this model because its Ed25519 signature or SHA-256 manifest did not match. Refresh the catalog or try another mirror."),
            (["corrupt gzip", "safety cap", "-byte cap", "invalid openface payload"],
             "The catalog response was malformed or exceeded Cloak's safety limit. Retry or switch to another OpenFace mirror."),
            (["insufficientspace", "no space left", "enospc"],
             "Not enough free disk space for this model and its temporary verification headroom. Free space or pick a smaller quant."),
            (["no cached openface snapshot"],
             "No local OpenFace snapshot is cached yet. Click Sync Snapshot once while online or over Tor for offline search and cross-seeding."),
            (["permissive spdx", "rightsdenied"],
             "Seeding is unavailable because this model's license is missing or outside Cloak's permissive open-weight SPDX allowlist."),
            (["tor socks", "socks5h", "tor is not running", "tor routing"],
             "Tor connection failed or is disabled in the current privacy mode. Start Tor in Anon only or All modes, or switch to openface.co or Local Snapshot."),
            (["sandboxunavailable", "confined transfer helper"],
             "The confined P2P transfer helper is unavailable. Use verified HTTPS download instead."),
        ]
        for (needles, message) in rules where needles.contains(where: lower.contains) {
            return message
        }
        return trimmed
    }

    /// Provides clear rescue guidance for endangered (<3 seeders) models without auto-enabling seeding.
    public static func endangeredRescueHint(
        health: String,
        seederCount: UInt64,
        seedingEligible: Bool
    ) -> String? {
        let isEndangered = health.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "endangered" || seederCount < 3
        guard isEndangered else {
            return nil
        }
        guard seedingEligible else {
            return "Low seeder count (<3), download-only because the license is missing or non-permissive."
        }
        if seederCount == 0 {
            return "Endangered (0 P2P · WebSeed active). Download over HTTPS, then enable Seed (1 MiB/s) in Verified local bundles to preserve this swarm."
        }
        return "Endangered (<3 seeders). Download and verify, then enable Seed (1 MiB/s) in Verified local bundles to help keep this swarm alive."
    }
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

    /// Honest RAM fit classification for a model archive or GGUF quant on the local machine.
    public enum HardwareFit: Equatable, Sendable {
        case unknown
        case comfortable(label: String)
        case tight(label: String)
        case tooLarge(label: String)

        public var label: String {
            switch self {
            case .unknown: "Size unknown"
            case .comfortable(let s), .tight(let s), .tooLarge(let s): s
            }
        }
    }

    public static func hardwareFitVerdict(sizeBytes: UInt64, hostRamBytes: UInt64) -> HardwareFit {
        guard sizeBytes > 0, hostRamBytes > 0 else { return .unknown }
        let ramGiB = max(1, Int((Double(hostRamBytes) / 1_073_741_824.0).rounded()))
        let ratio = Double(sizeBytes) / Double(hostRamBytes)
        if ratio <= 0.55 {
            return .comfortable(label: "Fits \(ramGiB) GB Mac")
        }
        if ratio <= 0.78 {
            return .tight(label: "Tight on \(ramGiB) GB")
        }
        return .tooLarge(label: "Exceeds \(ramGiB) GB RAM")
    }

    /// Selects the highest-quality complete GGUF quant that fits comfortably in host RAM
    /// (preferring Q4_K_M / Q5_K_M / Q6_K / Q8_0 over extreme tiny quants when headroom exists).
    public static func recommendedQuantID(options: [SwarmQuantOption], hostRamBytes: UInt64) -> String? {
        guard hostRamBytes > 0 else { return options.first(where: \.isComplete)?.id }
        let budget = UInt64(Double(hostRamBytes) * 0.60)
        let complete = options.filter(\.isComplete)
        guard !complete.isEmpty else { return nil }
        let fitting = complete.filter { $0.totalBytes > 0 && $0.totalBytes <= budget }
        if !fitting.isEmpty {
            let preferredTags = ["q4_k_m", "q5_k_m", "q6_k", "q8_0", "iq4_xs", "q4_k_s"]
            for tag in preferredTags {
                if let match = fitting.first(where: { $0.displayName.lowercased().contains(tag) }) {
                    return match.id
                }
            }
            return fitting.max(by: { $0.totalBytes < $1.totalBytes })?.id
        }
        return complete.min(by: { $0.totalBytes < $1.totalBytes })?.id
    }

    public static func formatSpeedBps(_ bps: UInt64) -> String {
        guard bps > 0 else { return "—" }
        let d = Double(bps)
        if d >= 1_000_000 { return String(format: "%.1f MB/s", d / 1_000_000.0) }
        if d >= 1_000 { return String(format: "%.0f KB/s", d / 1_000.0) }
        return "\(bps) B/s"
    }

    public static func isPreviewablePath(_ relPath: String) -> Bool {
        let trimmed = relPath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("..") else { return false }
        let base = (trimmed.split(separator: "/").last.map(String.init) ?? trimmed).lowercased()
        if ["readme", "license", "notice", ".gitattributes"].contains(base) { return true }
        guard let dot = base.lastIndex(of: ".") else { return false }
        let ext = String(base[base.index(after: dot)...])
        return ["md", "txt", "json", "py", "yaml", "yml", "jinja", "cfg", "toml", "ini", "sh", "rst", "csv"].contains(ext)
    }
}

/// Sequence-guarded state machine for verified file previews inside the Model Detail Sheet.
public struct SwarmDetailPreviewState<Preview: Sendable>: Sendable {
    public private(set) var seq: Int = 0
    public private(set) var activePath: String?
    public private(set) var isLoading: Bool = false
    public private(set) var preview: Preview?
    public private(set) var lastError: String?

    public init() {}

    public mutating func begin(path: String) -> Int {
        seq += 1
        activePath = path
        isLoading = true
        preview = nil
        lastError = nil
        return seq
    }

    public mutating func reset() {
        seq += 1
        activePath = nil
        isLoading = false
        preview = nil
        lastError = nil
    }

    @discardableResult
    public mutating func complete(seq responseSeq: Int, value: Preview) -> Bool {
        guard responseSeq == seq else { return false }
        isLoading = false
        preview = value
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
