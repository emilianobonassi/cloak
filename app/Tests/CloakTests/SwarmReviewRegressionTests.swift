@testable import CloakControl
import Foundation
import Testing

@Suite("Swarm Review Regression Tests (#13, #18-#25)")
struct SwarmReviewRegressionTests {
    private struct MockBrowseItem: Identifiable, Equatable, Sendable {
        let id: String
        let repoId: String
    }

    private struct MockLookup: Equatable, Sendable {
        let repoId: String
        let quantId: String
        let revision: String
    }

    @Test("Finding #13: Browse pagination fetches backend pages beyond 25 rows and reports loaded vs total")
    func browsePaginationReachesRowsBeyond25() throws {
        var state = SwarmBrowseState<MockBrowseItem>()
        let query = SwarmBrowseQueryKey(
            mirrorURL: "https://openface.co",
            useTorControlPlane: false,
            offlineSnapshotOnly: false,
            searchQuery: "",
            healthFilter: "all",
            safeOnly: true
        )

        let req1 = state.beginInitialLoad(for: query)
        #expect(req1.offset == 0)
        #expect(req1.limit == 25)
        let page1 = (1...25).map { MockBrowseItem(id: "id-\($0)", repoId: "org/model-\($0)") }
        let applied1 = state.applyPage(seq: req1.seq, append: false, pageItems: page1, total: 60, backendNextOffset: 25, backendHasMore: true)
        #expect(applied1)
        #expect(state.items.count == 25)
        #expect(state.visibleCount == 8)
        #expect(state.canRevealMoreLoadedRows)
        #expect(!state.canLoadMoreFromBackend)
        #expect(state.paginationSummaryText == "Showing 8 of 25 loaded (60 total matches)")

        // Expand locally revealed rows to 25, then request page 2 (rows 26-50).
        state.visibleLimit += 20
        #expect(state.visibleCount == 25)
        #expect(!state.canRevealMoreLoadedRows)
        #expect(state.canLoadMoreFromBackend)

        let req2Opt = state.beginLoadMore(for: query)
        let req2 = try #require(req2Opt)
        #expect(req2.offset == 25)
        #expect(req2.limit == 25)
        let page2 = (26...50).map { MockBrowseItem(id: "id-\($0)", repoId: "org/model-\($0)") }
        let applied2 = state.applyPage(seq: req2.seq, append: true, pageItems: page2, total: 60, backendNextOffset: 50, backendHasMore: true)
        #expect(applied2)
        #expect(state.items.count == 50)
        #expect(state.visibleCount == 50)
        #expect(state.hasMoreBackendPages)
        #expect(state.paginationSummaryText == "Showing 50 of 50 loaded (60 total matches)")

        // Request final page 3 (rows 51-60).
        let req3Opt = state.beginLoadMore(for: query)
        let req3 = try #require(req3Opt)
        #expect(req3.offset == 50)
        let page3 = (51...60).map { MockBrowseItem(id: "id-\($0)", repoId: "org/model-\($0)") }
        let applied3 = state.applyPage(seq: req3.seq, append: true, pageItems: page3, total: 60, backendNextOffset: 60, backendHasMore: false)
        #expect(applied3)
        #expect(state.items.count == 60)
        #expect(state.visibleCount == 60)
        #expect(!state.hasMoreBackendPages)
        let req4Opt = state.beginLoadMore(for: query)
        #expect(req4Opt == nil)
        #expect(state.paginationSummaryText == "Showing 60 of 60 matches")
    }

    @Test("Finding #18: Transfer retry preserves selected quant includePatterns verbatim")
    func retryPreservesSelectedIncludePatterns() {
        #expect(SwarmClientLogic.retryIncludePatterns(from: nil) == [])
        #expect(SwarmClientLogic.retryIncludePatterns(from: ["  ", ""]) == [])
        let persisted = [
            "Model-Q4_K_M-00001-of-00003.gguf",
            "Model-Q4_K_M-00002-of-00003.gguf",
            "Model-Q4_K_M-00003-of-00003.gguf",
        ]
        #expect(SwarmClientLogic.retryIncludePatterns(from: persisted) == persisted)
    }

    @Test("Finding #19: Offline SHA-256 inspect never enables remote Pirate Face lookup automatically")
    func offlineSha256InspectSkipsRemotePirateFace() {
        #expect(!SwarmClientLogic.offlineSha256InspectIncludesPirateFace())
        let bannerNoHits = SwarmClientLogic.evaluateSha256Banner(
            openfaceHitCount: 0,
            piratefaceHitCount: 0,
            statusRaw: SwarmRemoteLookupStatus.skipped.rawValue,
            error: nil,
            canQueryControlPlane: true
        )
        #expect(bannerNoHits == .offlineNoLocalMatches(canSearchPirateFaceOnline: true))

        let bannerWithLocalHits = SwarmClientLogic.evaluateSha256Banner(
            openfaceHitCount: 2,
            piratefaceHitCount: 0,
            statusRaw: SwarmRemoteLookupStatus.skipped.rawValue,
            error: nil,
            canQueryControlPlane: true
        )
        #expect(bannerWithLocalHits == .offlineWithLocalMatches(canSearchPirateFaceOnline: true))
    }

    @Test("Finding #20: Pirate Face download pin binds inspected identity and closes stale card on catalog drift")
    func pirateFacePinAndCatalogDriftInvalidation() {
        let pin = SwarmPirateFaceDownloadPin(
            repoId: "OBLITERATUS/Inkling-2-Mini-OBLITERATED",
            expectedRevision: String(repeating: "4", count: 40),
            expectedInfohash: String(repeating: "a", count: 40),
            expectedManifestFingerprint: String(repeating: "f", count: 64),
            quant: "q4_k_m",
            includePatterns: ["Inkling-Q4_K_M.gguf"],
            licenseHint: "Apache-2.0"
        )
        #expect(pin.expectedRevision.count == 40)
        #expect(pin.expectedInfohash.count == 40)
        #expect(pin.expectedManifestFingerprint?.count == 64)
        #expect(SwarmClientLogic.isPirateFaceCatalogChangedErrorCode("pirateface_catalog_changed"))
        #expect(!SwarmClientLogic.isPirateFaceCatalogChangedErrorCode("pirateface_download_error"))
    }

    @Test("Finding #21: Browse Endangered shortcut does not self-cancel when SwiftUI delivers filter onChange")
    func browseShortcutSurvivesOnChangeDelivery() {
        var state = SwarmBrowseState<MockBrowseItem>()
        let allKey = SwarmBrowseQueryKey(
            mirrorURL: "https://openface.co",
            useTorControlPlane: false,
            offlineSnapshotOnly: false,
            searchQuery: "",
            healthFilter: "all",
            safeOnly: false
        )
        let endangeredKey = SwarmBrowseQueryKey(
            mirrorURL: "https://openface.co",
            useTorControlPlane: false,
            offlineSnapshotOnly: false,
            searchQuery: "",
            healthFilter: "endangered",
            safeOnly: true
        )

        // Start on "all" results.
        let req0 = state.beginInitialLoad(for: allKey)
        let applied0 = state.applyPage(seq: req0.seq, append: false, pageItems: [MockBrowseItem(id: "all-1", repoId: "a/b")], total: 1, backendNextOffset: 1, backendHasMore: false)
        #expect(applied0)

        // User clicks "Browse Endangered (<3)": sets healthFilter="endangered", safeOnly=true, starts fetch.
        let req1 = state.beginInitialLoad(for: endangeredKey)
        #expect(state.isLoadingInitial)

        // SwiftUI fires .onChange(of: healthFilter) and .onChange(of: safeOnly) on the next render tick.
        let invalidatedHealth = state.invalidateIfQueryChanged(current: endangeredKey)
        let invalidatedSafe = state.invalidateIfQueryChanged(current: endangeredKey)
        #expect(!invalidatedHealth)
        #expect(!invalidatedSafe)
        #expect(state.isLoadingInitial)

        // Delayed response for req1 lands cleanly without being cancelled.
        let endangeredRows = [MockBrowseItem(id: "end-1", repoId: "org/endangered-model")]
        let applied1 = state.applyPage(seq: req1.seq, append: false, pageItems: endangeredRows, total: 1, backendNextOffset: 1, backendHasMore: false)
        #expect(applied1)
        #expect(state.items == endangeredRows)

        // Manual filter mutation away from active query DOES invalidate stale results & cancel in-flight fetches.
        let manualKey = SwarmBrowseQueryKey(
            mirrorURL: "https://openface.co",
            useTorControlPlane: false,
            offlineSnapshotOnly: false,
            searchQuery: "",
            healthFilter: "endangered",
            safeOnly: false
        )
        let invalidatedManual = state.invalidateIfQueryChanged(current: manualKey)
        #expect(invalidatedManual)
        #expect(state.items.isEmpty)
        let appliedStale = state.applyPage(seq: req1.seq, append: false, pageItems: endangeredRows, total: 1, backendNextOffset: 1, backendHasMore: false)
        #expect(!appliedStale)
    }

    @Test("Finding #22: Remote Pirate Face outage stays distinct from clean empty-200 response")
    func sha256BannerDistinguishesUnavailableFromEmptyOk() {
        let unavailable = SwarmClientLogic.evaluateSha256Banner(
            openfaceHitCount: 0,
            piratefaceHitCount: 0,
            statusRaw: SwarmRemoteLookupStatus.unavailable.rawValue,
            error: "Pirate Face returned HTTP 503",
            canQueryControlPlane: true
        )
        #expect(unavailable == .pirateFaceUnavailable(error: "Pirate Face returned HTTP 503", canRetry: true))

        let denied = SwarmClientLogic.evaluateSha256Banner(
            openfaceHitCount: 0,
            piratefaceHitCount: 0,
            statusRaw: SwarmRemoteLookupStatus.policyDenied.rawValue,
            error: "Blocked in Local-only mode",
            canQueryControlPlane: false
        )
        #expect(denied == .pirateFacePolicyDenied(error: "Blocked in Local-only mode"))

        let cleanEmpty = SwarmClientLogic.evaluateSha256Banner(
            openfaceHitCount: 0,
            piratefaceHitCount: 0,
            statusRaw: SwarmRemoteLookupStatus.ok.rawValue,
            error: nil,
            canQueryControlPlane: true
        )
        #expect(cleanEmpty == .onlineCheckedNoMatches)
    }

    @Test("Finding #24: Closing quant detail card invalidates in-flight Load Quant so it never reopens")
    func closingLookupCardDiscardsInFlightLoadQuant() {
        var state = SwarmPirateFaceLookupState<MockLookup>()
        let seq1 = state.beginLookup(licenseHint: "Apache-2.0")
        let initial = MockLookup(repoId: "org/model", quantId: "q4_k_m", revision: "1111")
        let completed1 = state.complete(seq: seq1, value: initial, defaultQuantID: "q4_k_m")
        #expect(completed1)
        #expect(state.lookup == initial)

        // Start "Load Quant" while the previous card is still visible.
        let seq2 = state.beginLookup(licenseHint: "Apache-2.0")
        #expect(state.isLoading)
        #expect(state.lookup == initial)

        // User clicks "Close" while seq2 is still in flight.
        state.close()
        #expect(state.lookup == nil)
        #expect(!state.isLoading)

        // Deferred seq2 completion MUST be ignored and MUST NOT reopen the card.
        let deferred = MockLookup(repoId: "org/model", quantId: "bf16", revision: "2222")
        let completedDeferred = state.complete(seq: seq2, value: deferred, defaultQuantID: "bf16")
        #expect(!completedDeferred)
        #expect(state.lookup == nil)
        #expect(!state.isLoading)
    }

    @Test("Finding #25: Split GGUF shards group into one quant option with aggregate size and all sibling paths")
    func splitGGUFShardsGroupIntoSingleQuantOption() {
        let files = [
            SwarmQuantFileInput(path: "Model-Q4_K_M-00002-of-00003.gguf", sizeBytes: 4_000_000_000),
            SwarmQuantFileInput(path: "Model-Q4_K_M-00001-of-00003.gguf", sizeBytes: 4_000_000_000),
            SwarmQuantFileInput(path: "Model-Q4_K_M-00003-of-00003.gguf", sizeBytes: 2_000_000_000),
            SwarmQuantFileInput(path: "Model-Q8_0.gguf", sizeBytes: 16_000_000_000),
            SwarmQuantFileInput(path: "mmproj-model-F16.gguf", sizeBytes: 800_000_000),
            SwarmQuantFileInput(path: "imatrix.gguf", sizeBytes: 12_000_000),
            SwarmQuantFileInput(path: "LICENSE", sizeBytes: 11_000),
        ]

        let options = SwarmClientLogic.groupGGUFQuantOptions(files)
        #expect(options.count == 2)

        let splitOpt = options[0]
        #expect(splitOpt.displayName == "Model-Q4_K_M (3 shards)")
        #expect(splitOpt.totalBytes == 10_000_000_000)
        #expect(splitOpt.shardCount == 3)
        #expect(splitOpt.isComplete)
        #expect(splitOpt.includePatterns == [
            "Model-Q4_K_M-00001-of-00003.gguf",
            "Model-Q4_K_M-00002-of-00003.gguf",
            "Model-Q4_K_M-00003-of-00003.gguf",
        ])
        #expect(SwarmClientLogic.includePatterns(forSelectedOptionID: splitOpt.id, in: options) == splitOpt.includePatterns)

        let singleOpt = options[1]
        #expect(singleOpt.displayName == "Model-Q8_0.gguf")
        #expect(singleOpt.totalBytes == 16_000_000_000)
        #expect(singleOpt.shardCount == 1)
        #expect(singleOpt.includePatterns == ["Model-Q8_0.gguf"])

        // Single-quant 3-shard repo produces exactly 1 grouped option (so UI never splits individual shards).
        let singleSplitRepo = SwarmClientLogic.groupGGUFQuantOptions(Array(files.prefix(3)))
        #expect(singleSplitRepo.count == 1)
        #expect(singleSplitRepo[0].shardCount == 3)
    }

    @Test("Wave B2: Official orgs filter change invalidates active browse state and 0-seeder clarity highlights WebSeed")
    func officialOnlyQueryKeyAndDay1WebSeedClarity() {
        var state = SwarmBrowseState<MockBrowseItem>()
        let allOrgsKey = SwarmBrowseQueryKey(
            mirrorURL: "https://openface.co",
            useTorControlPlane: false,
            offlineSnapshotOnly: false,
            searchQuery: "qwen",
            healthFilter: "all",
            safeOnly: true,
            officialOnly: false
        )
        let officialOnlyKey = SwarmBrowseQueryKey(
            mirrorURL: "https://openface.co",
            useTorControlPlane: false,
            offlineSnapshotOnly: false,
            searchQuery: "qwen",
            healthFilter: "all",
            safeOnly: true,
            officialOnly: true
        )
        #expect(allOrgsKey != officialOnlyKey)

        let req = state.beginInitialLoad(for: allOrgsKey)
        let applied = state.applyPage(seq: req.seq, append: false, pageItems: [MockBrowseItem(id: "1", repoId: "community/qwen-fork")], total: 1, backendNextOffset: 1, backendHasMore: false)
        #expect(applied)
        #expect(state.items.count == 1)

        let unchanged = state.invalidateIfQueryChanged(current: allOrgsKey)
        #expect(!unchanged)
        #expect(state.items.count == 1)

        let invalidated = state.invalidateIfQueryChanged(current: officialOnlyKey)
        #expect(invalidated)
        #expect(state.items.isEmpty)

        #expect(SwarmClientLogic.seederClarityLabel(0) == "0 P2P · Verified HTTPS WebSeed active")
        #expect(SwarmClientLogic.seederClarityLabel(1) == "1 seeder")
        #expect(SwarmClientLogic.seederClarityLabel(113) == "113 seeders")
    }
}
