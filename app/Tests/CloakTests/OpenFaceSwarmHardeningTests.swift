import CloakChat
import CloakControl
import Foundation
import Testing

@Suite("OpenFace Model Swarm Stable Hardening Tests")
struct OpenFaceSwarmHardeningTests {
    private struct MockBrowseItem: Identifiable, Equatable, Sendable {
        let id: String
        let repoId: String
    }

    private struct MockLookup: Equatable, Sendable {
        let repoId: String
        let quantId: String
    }

    private func fmtTestBytes(_ bytes: UInt64) -> String {
        if bytes >= 1_000_000_000 {
            let gb = Double(bytes) / 1_000_000_000.0
            return String(format: "%.1f GB", gb)
        }
        if bytes >= 1_000_000 {
            let mb = Double(bytes) / 1_000_000.0
            return String(format: "%.1f MB", mb)
        }
        return "\(bytes) B"
    }

    // MARK: - 1. Full Security Profile × Offline × Tor × .onion × Local Snapshot Posture Matrix

    @Test("Posture matrix uses canonical Cloak profile titles and never emits Anon Net or Local-only")
    func postureMatrixCanonicalTitlesAndNoLegacyTerms() {
        #expect(SecurityProfile.localOnly.title == "Local only")
        #expect(SecurityProfile.anonCloud.title == "Anon only")
        #expect(SecurityProfile.privateCloud.title == "All modes")

        let profiles = [
            SecurityProfile.localOnly.rawValue,
            SecurityProfile.anonCloud.rawValue,
            SecurityProfile.privateCloud.rawValue,
            "unknown_profile",
        ]
        for profile in profiles {
            for offline in [false, true] {
                for useTor in [false, true] {
                    for onion in [false, true] {
                        for torUp in [false, true] {
                            for localSnap in [false, true] {
                                for helperReady in [false, true] {
                                    let decision = SwarmClientLogic.evaluatePosture(
                                        profileRaw: profile,
                                        offlineSessionEnforced: offline,
                                        useTorControlPlane: useTor,
                                        mirrorIsOnion: onion,
                                        torSocketAvailable: torUp,
                                        offlineSnapshotOnly: localSnap,
                                        sandboxEnforced: helperReady,
                                        workerBinaryAvailable: helperReady
                                    )
                                    let allCopy = [
                                        decision.catalogBlockedReason,
                                        decision.spotlightTorBlockedReason,
                                        decision.httpsBlockedReason,
                                        decision.p2pBlockedReason,
                                    ].compactMap { $0 }
                                    for text in allCopy {
                                        #expect(!text.contains("Anon Net"), "Found non-canonical 'Anon Net' in: \(text)")
                                        #expect(!text.contains("Local-only"), "Found non-canonical 'Local-only' in: \(text)")
                                    }
                                    if offline || profile == SecurityProfile.localOnly.rawValue {
                                        #expect(!decision.httpsAllowed)
                                        #expect(!decision.p2pModeAllowed)
                                        #expect(!decision.p2pAllowed)
                                        #expect(!decision.canQueryControlPlane)
                                        #expect(!decision.canOfferClearnetOpenFaceSwitch)
                                        #expect(decision.canBrowseCatalog == localSnap)
                                    }
                                    if localSnap {
                                        #expect(decision.canBrowseCatalog)
                                        #expect(decision.catalogBlockedReason == nil)
                                        #expect(!decision.canOfferLocalSnapshotSwitch)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @Test("Strict Local only blocks both clearnet HTTPS and Tor egress, keeps Local Snapshot usable, and offers snapshot recovery")
    func localOnlyPostureAndTorRecovery() {
        let clearnet = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.localOnly.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: false,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(!clearnet.httpsAllowed)
        #expect(!clearnet.canQueryControlPlane)
        #expect(!clearnet.canBrowseCatalog)
        #expect(!clearnet.p2pModeAllowed)
        #expect(!clearnet.p2pAllowed)
        #expect(!clearnet.canOfferClearnetOpenFaceSwitch)
        #expect(clearnet.canOfferLocalSnapshotSwitch)
        #expect(clearnet.httpsBlockedReason?.contains("Local only") == true)
        #expect(clearnet.httpsBlockedReason?.contains("All modes") == true)
        #expect(clearnet.p2pBlockedReason == "P2P requires All modes.")
        #expect(clearnet.catalogBlockedReason?.contains("Local only") == true)
        #expect(clearnet.spotlightTorBlockedReason == clearnet.catalogBlockedReason)

        let offlineSnapshotInLocalOnly = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.localOnly.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: false,
            offlineSnapshotOnly: true,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(!offlineSnapshotInLocalOnly.httpsAllowed)
        #expect(!offlineSnapshotInLocalOnly.canQueryControlPlane)
        #expect(offlineSnapshotInLocalOnly.canBrowseCatalog)
        #expect(offlineSnapshotInLocalOnly.catalogBlockedReason == nil)

        let onionAttempt = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.localOnly.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: true,
            torSocketAvailable: true,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(onionAttempt.effectiveControlPlaneTor)
        #expect(!onionAttempt.torControlPlaneAllowed)
        #expect(!onionAttempt.httpsAllowed)
        #expect(!onionAttempt.canQueryControlPlane)
        #expect(!onionAttempt.canBrowseCatalog)
        #expect(!onionAttempt.needsStartTor)
        #expect(!onionAttempt.canOfferClearnetOpenFaceSwitch)
        #expect(onionAttempt.canOfferLocalSnapshotSwitch)
        #expect(onionAttempt.catalogBlockedReason?.contains("Local only") == true)
        #expect(onionAttempt.catalogBlockedReason?.contains("All modes") == true)
        #expect(onionAttempt.spotlightTorBlockedReason == onionAttempt.catalogBlockedReason)
    }

    @Test("Anon only enforces Tor control plane, explains why direct HTTPS is disabled, and never offers clearnet switch")
    func anonOnlyPostureMatrix() {
        let torStopped = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.anonCloud.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: false,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(torStopped.effectiveControlPlaneTor)
        #expect(torStopped.torControlPlaneAllowed)
        #expect(torStopped.needsStartTor)
        #expect(!torStopped.canQueryControlPlane)
        #expect(!torStopped.canBrowseCatalog)
        #expect(!torStopped.httpsAllowed)
        #expect(!torStopped.p2pAllowed)
        #expect(!torStopped.canOfferClearnetOpenFaceSwitch)
        #expect(torStopped.canOfferLocalSnapshotSwitch)
        #expect(torStopped.httpsBlockedReason?.contains("Anon only") == true)
        #expect(torStopped.p2pBlockedReason == "P2P requires All modes.")

        let torRunning = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.anonCloud.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: true,
            torSocketAvailable: true,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(torRunning.canQueryControlPlane)
        #expect(torRunning.canBrowseCatalog)
        #expect(!torRunning.needsStartTor)
        #expect(!torRunning.httpsAllowed)
        #expect(!torRunning.p2pAllowed)
        #expect(torRunning.httpsBlockedReason?.contains("Switch to All modes") == true)
        #expect(torRunning.httpsBlockedReason?.contains("Local only") == false)
    }

    @Test("All modes handles helper-missing, Offline Session pause, and unknown profile fail-closed accurately")
    func allModesOfflineAndFailClosed() {
        let allModesReady = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.privateCloud.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: false,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(allModesReady.httpsAllowed)
        #expect(allModesReady.p2pModeAllowed)
        #expect(allModesReady.p2pAllowed)
        #expect(allModesReady.httpsBlockedReason == nil)
        #expect(allModesReady.p2pBlockedReason == nil)

        let missingWorker = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.privateCloud.rawValue,
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: false,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: false
        )
        #expect(missingWorker.httpsAllowed)
        #expect(missingWorker.p2pModeAllowed)
        #expect(!missingWorker.p2pAllowed)
        #expect(missingWorker.p2pBlockedReason == "P2P requires the confined transfer helper.")

        // Regression: All modes + Offline Session MUST say Offline Session paused P2P, not "P2P requires All modes."
        let allModesOfflineSnapshot = SwarmClientLogic.evaluatePosture(
            profileRaw: SecurityProfile.privateCloud.rawValue,
            offlineSessionEnforced: true,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: true,
            offlineSnapshotOnly: true,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(allModesOfflineSnapshot.canBrowseCatalog)
        #expect(!allModesOfflineSnapshot.canQueryControlPlane)
        #expect(!allModesOfflineSnapshot.httpsAllowed)
        #expect(!allModesOfflineSnapshot.p2pAllowed)
        #expect(allModesOfflineSnapshot.httpsBlockedReason == "Downloads are paused while Offline Session is on.")
        #expect(allModesOfflineSnapshot.p2pBlockedReason == "P2P is paused while Offline Session is on.")

        let unknownProfile = SwarmClientLogic.evaluatePosture(
            profileRaw: "",
            offlineSessionEnforced: false,
            useTorControlPlane: false,
            mirrorIsOnion: false,
            torSocketAvailable: true,
            offlineSnapshotOnly: false,
            sandboxEnforced: true,
            workerBinaryAvailable: true
        )
        #expect(!unknownProfile.httpsAllowed)
        #expect(!unknownProfile.p2pAllowed)
        #expect(!unknownProfile.torControlPlaneAllowed)
        #expect(!unknownProfile.canQueryControlPlane)
        #expect(!unknownProfile.canBrowseCatalog)
    }

    // MARK: - 2. Pre-Download Disk-Full Guard (APFS 1× vs exFAT/SMB 2× Reservation)

    @Test("Disk reservation matches Rust coordinator.rs math across min/10%/256 MiB clamps and 2× non-hard-link volumes")
    func diskReservationMatchesCoordinatorMath() {
        let oneMiB: UInt64 = 1_048_576
        let maxOverhead: UInt64 = 256 * oneMiB

        // Small payload (500 KiB): 1 MiB minimum overhead clamp
        let smallPayload: UInt64 = 512_000
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: smallPayload, supportsHardLinks: true) == smallPayload + oneMiB)
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: smallPayload, supportsHardLinks: false) == smallPayload * 2 + oneMiB)

        // Medium payload (1 GiB): 10% overhead
        let oneGiB: UInt64 = 1_073_741_824
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: oneGiB, supportsHardLinks: true) == oneGiB + (oneGiB / 10))
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: oneGiB, supportsHardLinks: false) == oneGiB * 2 + (oneGiB / 10))

        // Large payload (10 GiB): 256 MiB maximum overhead clamp
        let tenGiB: UInt64 = 10 * oneGiB
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: tenGiB, supportsHardLinks: true) == tenGiB + maxOverhead)
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: tenGiB, supportsHardLinks: false) == tenGiB * 2 + maxOverhead)

        // Overflow safety
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: UInt64.max, supportsHardLinks: true) == UInt64.max)
        #expect(SwarmClientLogic.requiredDownloadBytes(payloadBytes: UInt64.max, supportsHardLinks: false) == UInt64.max)
    }

    @Test("Pre-download disk check gates exact threshold, 2× exFAT warning, selected quant sizing, and unknown disk")
    func diskSpaceCheckThresholdsAndSelectedQuant() {
        let fourGB: UInt64 = 4_000_000_000
        let sixtyGB: UInt64 = 60_000_000_000
        let requiredAPFS = SwarmClientLogic.requiredDownloadBytes(payloadBytes: fourGB, supportsHardLinks: true)
        let requiredExFAT = SwarmClientLogic.requiredDownloadBytes(payloadBytes: fourGB, supportsHardLinks: false)

        // Exact threshold boundary on APFS
        let exactFit = SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: fourGB, availableBytes: requiredAPFS, supportsHardLinks: true)
        #expect(exactFit == .sufficient(requiredBytes: requiredAPFS, availableBytes: requiredAPFS))
        #expect(SwarmClientLogic.diskSpaceInsufficientMessage(exactFit, formatBytes: fmtTestBytes) == nil)

        let shortByOne = SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: fourGB, availableBytes: requiredAPFS - 1, supportsHardLinks: true)
        #expect(shortByOne == .insufficient(requiredBytes: requiredAPFS, availableBytes: requiredAPFS - 1, shortfallBytes: 1, requiresDoubleSpace: false))
        let apfsMsg = SwarmClientLogic.diskSpaceInsufficientMessage(shortByOne, formatBytes: fmtTestBytes)
        #expect(apfsMsg?.contains("Not enough disk space") == true)
        #expect(apfsMsg?.contains("2× reserved") == false)

        // Volume without hard links (exFAT/SMB/HFS+) requires 2× payload + overhead
        let exfatLow = SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: fourGB, availableBytes: requiredAPFS + 500_000_000, supportsHardLinks: false)
        if case .insufficient(let req, _, let shortfall, let doubleSpace) = exfatLow {
            #expect(req == requiredExFAT)
            #expect(shortfall > 0)
            #expect(doubleSpace)
        } else {
            Issue.record("Expected .insufficient on volume lacking hard links")
        }
        let exfatMsg = SwarmClientLogic.diskSpaceInsufficientMessage(exfatLow, formatBytes: fmtTestBytes)
        #expect(exfatMsg?.contains("2× reserved on volumes without hard links") == true)

        // Selected quant uses quant size instead of falsely blocking on full multi-quant repo size
        let options = SwarmClientLogic.groupGGUFQuantOptions([
            SwarmQuantFileInput(path: "Model-Q4_K_M.gguf", sizeBytes: fourGB),
            SwarmQuantFileInput(path: "Model-Q8_0.gguf", sizeBytes: 16_000_000_000),
        ])
        let q4Bytes = SwarmClientLogic.selectedDownloadBytes(itemTotalBytes: sixtyGB, selectedOptionID: "Model-Q4_K_M.gguf", options: options)
        let allBytes = SwarmClientLogic.selectedDownloadBytes(itemTotalBytes: sixtyGB, selectedOptionID: "", options: options)
        #expect(q4Bytes == fourGB)
        #expect(allBytes == sixtyGB)
        #expect(SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: q4Bytes, availableBytes: 8_000_000_000, supportsHardLinks: true) == .sufficient(requiredBytes: requiredAPFS, availableBytes: 8_000_000_000))
        if case .insufficient = SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: allBytes, availableBytes: 8_000_000_000, supportsHardLinks: true) {
            // Expected
        } else {
            Issue.record("Expected full 60 GB repo to fail pre-flight on 8 GB free disk")
        }

        // Unknown disk or 0-byte payload never false-blocks
        #expect(SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: 0, availableBytes: 100, supportsHardLinks: true) == .unknown)
        #expect(SwarmClientLogic.checkDownloadDiskSpace(payloadBytes: fourGB, availableBytes: nil, supportsHardLinks: true) == .unknown)
    }

    // MARK: - 3. Bad Manifest / Ed25519 Signature-v2 / Symlink / ELOOP / Disk-Full / SPDX Error UX

    @Test("Rust FFI errors translate into calm, actionable user copy across security, CoW, snapshot, and disk failures")
    func friendlyErrorTranslationsCoverRealRustErrors() {
        let verificationCases = [
            "torrent/manifest verification failed: snapshot failed Ed25519 witness verification (14 entries rejected)",
            "torrent/manifest verification failed: invalid attestation signature_v2_hex",
            "torrent/manifest verification failed: torrent infohash_v2 aaaa != manifest bbbb",
            "HashMismatch: file 'weights.gguf' failed verification (size 10/20)",
            "torrent/manifest verification failed: piece_length 262144 != manifest 524288",
            "torrent/manifest verification failed: size mismatch on 'model.gguf': torrent 10 != manifest 20",
        ]
        for raw in verificationCases {
            let msg = SwarmClientLogic.friendlyError(raw)
            #expect(msg.contains("Ed25519 signature or SHA-256 manifest"), "Unexpected verification copy for: \(raw) -> \(msg)")
        }

        let symlinkCases = [
            "torrent/manifest verification failed: refusing symlinked file '/Users/test/.ollama/models/blobs/sha256-abc'",
            "torrent/manifest verification failed: refusing to clone symlink or non-regular source '/tmp/link.gguf'",
            "torrent/manifest verification failed: refusing to overwrite symlink destination '/Users/test/.cache/huggingface/hub/blob'",
            "I/O error: CLONE_NOFOLLOW failed with ELOOP",
        ]
        for raw in symlinkCases {
            let msg = SwarmClientLogic.friendlyError(raw)
            #expect(msg.contains("symbolic link or non-regular file"), "Unexpected symlink copy for: \(raw) -> \(msg)")
        }

        let payloadCapCases = [
            "invalid OpenFace payload: corrupt gzip snapshot: invalid gzip header",
            "invalid OpenFace payload: decompressed snapshot exceeded 134217728-byte safety cap",
            "invalid OpenFace payload: response exceeded 16777216-byte cap",
        ]
        for raw in payloadCapCases {
            let msg = SwarmClientLogic.friendlyError(raw)
            #expect(msg.contains("malformed or exceeded Cloak's safety limit"), "Unexpected payload copy for: \(raw) -> \(msg)")
        }

        let diskMsg = SwarmClientLogic.friendlyError("InsufficientSpace: need 12000000000 bytes, available 4000000000 bytes")
        #expect(diskMsg.contains("Not enough free disk space"))

        let noSnapMsg = SwarmClientLogic.friendlyError("I/O error: No cached OpenFace snapshot on disk yet. Click Sync Snapshot once first.")
        #expect(noSnapMsg.contains("Click Sync Snapshot once"))

        let spdxMsg = SwarmClientLogic.friendlyError("policy denied: Cross-seed ingest refused: license 'missing' is not in Cloak's permissive SPDX allowlist.")
        #expect(spdxMsg.contains("permissive open-weight SPDX allowlist"))

        let rightsMsg = SwarmClientLogic.friendlyError("RightsDenied: license 'llama3' is not in Cloak's permissive SPDX allowlist")
        #expect(rightsMsg.contains("permissive open-weight SPDX allowlist"))

        let torMsg = SwarmClientLogic.friendlyError("policy denied: Tor SOCKS proxy socks5h://127.0.0.1:9050 unavailable")
        #expect(torMsg.contains("Anon only or All modes"))

        let sandboxMsg = SwarmClientLogic.friendlyError("SandboxUnavailable: confined transfer helper missing")
        #expect(sandboxMsg.contains("verified HTTPS download"))

        // Unrelated errors (like HTTP 429 rate-limit exceeded) MUST pass through untouched.
        let rateLimit = "Mirror returned HTTP 429: rate limit exceeded, retry in 30s"
        #expect(SwarmClientLogic.friendlyError(rateLimit) == rateLimit)

        // Blank/whitespace input falls back cleanly.
        #expect(SwarmClientLogic.friendlyError("   \n\t  ") == "Operation failed. Try again.")
    }

    // MARK: - 4. Endangered (<3 Seeders) Rescue CTA Clarity

    @Test("Endangered <3-seed rescue hint covers 0-seeder WebSeed, 1-2 seeders, non-permissive license, and healthy swarms")
    func endangeredRescueHintStates() {
        let zeroPermissive = SwarmClientLogic.endangeredRescueHint(health: "endangered", seederCount: 0, seedingEligible: true)
        #expect(zeroPermissive?.contains("WebSeed active") == true)
        #expect(zeroPermissive?.contains("Seed (1 MiB/s)") == true)

        let twoSeeders = SwarmClientLogic.endangeredRescueHint(health: "vulnerable", seederCount: 2, seedingEligible: true)
        #expect(twoSeeders?.contains("<3 seeders") == true)
        #expect(twoSeeders?.contains("Seed (1 MiB/s)") == true)

        let nonPermissive = SwarmClientLogic.endangeredRescueHint(health: "endangered", seederCount: 1, seedingEligible: false)
        #expect(nonPermissive?.contains("download-only") == true)
        #expect(nonPermissive?.contains("Seed (1 MiB/s)") == false)

        let healthy = SwarmClientLogic.endangeredRescueHint(health: "healthy", seederCount: 3, seedingEligible: true)
        #expect(healthy == nil)

        let explicitEndangeredTag = SwarmClientLogic.endangeredRescueHint(health: "  ENDANGERED  ", seederCount: 5, seedingEligible: true)
        #expect(explicitEndangeredTag != nil)
    }

    // MARK: - 5. /break-ui Worst-Case Data & State-Machine Resilience

    @Test("/break-ui worst-case split GGUF shards, overflow sizes, invalid bounds, and incomplete detection")
    func breakUISplitGGUFAndOverflowResilience() {
        let files = [
            // Incomplete split family (missing shard 2 of 3)
            SwarmQuantFileInput(path: "Model-Q4_K_M-00001-of-00003.gguf", sizeBytes: UInt64.max - 10),
            SwarmQuantFileInput(path: "Model-Q4_K_M-00003-of-00003.gguf", sizeBytes: 500),
            // Duplicate path with whitespace
            SwarmQuantFileInput(path: "  Model-Q4_K_M-00001-of-00003.gguf  ", sizeBytes: 123),
            // Companion files that must never appear as standalone quant choices
            SwarmQuantFileInput(path: "mmproj-model-f16.gguf", sizeBytes: 800_000_000),
            SwarmQuantFileInput(path: "weights/imatrix.gguf", sizeBytes: 12_000_000),
            // Invalid shard numbers fall back to standalone rather than crashing
            SwarmQuantFileInput(path: "Weird-00000-of-00003.gguf", sizeBytes: 100),
            SwarmQuantFileInput(path: "Weird-00004-of-00003.gguf", sizeBytes: 100),
            SwarmQuantFileInput(path: "Single-00001-of-00001.gguf", sizeBytes: 100),
            // Zero-byte GGUF
            SwarmQuantFileInput(path: "Empty-Q2_K.gguf", sizeBytes: 0),
        ]

        let options = SwarmClientLogic.groupGGUFQuantOptions(files)
        #expect(options.count == 5)

        let incomplete = options[0]
        #expect(!incomplete.isComplete)
        #expect(incomplete.shardCount == 2)
        #expect(incomplete.expectedShardCount == 3)
        #expect(incomplete.totalBytes == UInt64.max)
        #expect(incomplete.displayName.contains("2/3 shards · incomplete"))

        #expect(options.allSatisfy { !$0.id.lowercased().contains("mmproj") && !$0.id.lowercased().contains("imatrix") })
        #expect(SwarmClientLogic.parseGGUFShardFamily("-00001-of-00002.gguf") == nil)
    }

    @Test("/break-ui extreme pagination offset clamping, dedupe, and Pirate Face estimatedBytes lifecycle")
    func breakUIPaginationAndPirateFacePinLifecycle() throws {
        var browse = SwarmBrowseState<MockBrowseItem>()
        let key = SwarmBrowseQueryKey(
            mirrorURL: "https://mirror.northwind-industries-holdings.example.test",
            useTorControlPlane: true,
            offlineSnapshotOnly: false,
            searchQuery: "Đặng-Thị-Ngọc-Hân/نور-الهدى-<script>",
            healthFilter: "endangered",
            safeOnly: true,
            officialOnly: true
        )

        let req1 = browse.beginInitialLoad(for: key)
        let dupes = [
            MockBrowseItem(id: "dup", repoId: "org/a"),
            MockBrowseItem(id: "dup", repoId: "org/a"),
        ]
        let applied1 = browse.applyPage(
            seq: req1.seq,
            append: false,
            pageItems: dupes,
            total: 1_000_000,
            backendNextOffset: UInt64.max,
            backendHasMore: true
        )
        #expect(applied1)
        #expect(browse.items.count == 1)
        #expect(browse.canLoadMoreFromBackend)

        let req2Opt = browse.beginLoadMore(for: key)
        let req2 = try #require(req2Opt)
        #expect(req2.offset == Int.max)

        // Pirate Face lookup state preserves Spotlight estimatedBytes across Load Quant and resets on close
        var pf = SwarmPirateFaceLookupState<MockLookup>()
        let s1 = pf.beginLookup(licenseHint: "Apache-2.0", estimatedBytes: 6_140_000_000)
        let ok1 = pf.complete(seq: s1, value: MockLookup(repoId: "org/m", quantId: "q4"), defaultQuantID: "q4")
        #expect(ok1)
        #expect(pf.estimatedBytes == 6_140_000_000)

        let s2 = pf.beginLookup(licenseHint: "Apache-2.0", estimatedBytes: 0)
        #expect(pf.estimatedBytes == 6_140_000_000)
        let ok2 = pf.complete(seq: s2, value: MockLookup(repoId: "org/m", quantId: "q8"), defaultQuantID: "q8")
        #expect(ok2)

        pf.close()
        #expect(pf.estimatedBytes == 0)
        #expect(pf.lookup == nil)
        #expect(pf.licenseHint == nil)
    }

    @Test("Sprint 1-3 HardwareFit, recommendedQuantID, speed formatting, preview allowlist, and SwarmDetailPreviewState races")
    func sprint10xHubHelpersAndPreviewStateMachine() {
        let ram16: UInt64 = 16 * 1_073_741_824
        #expect(SwarmClientLogic.hardwareFitVerdict(sizeBytes: 0, hostRamBytes: ram16) == .unknown)
        #expect(SwarmClientLogic.hardwareFitVerdict(sizeBytes: 6_000_000_000, hostRamBytes: ram16) == .comfortable(label: "Fits 16 GB Mac"))
        #expect(SwarmClientLogic.hardwareFitVerdict(sizeBytes: 11_000_000_000, hostRamBytes: ram16) == .tight(label: "Tight on 16 GB"))
        #expect(SwarmClientLogic.hardwareFitVerdict(sizeBytes: 20_000_000_000, hostRamBytes: ram16) == .tooLarge(label: "Exceeds 16 GB RAM"))

        let quants = SwarmClientLogic.groupGGUFQuantOptions([
            SwarmQuantFileInput(path: "Model-Q2_K.gguf", sizeBytes: 3_000_000_000),
            SwarmQuantFileInput(path: "Model-Q4_K_M.gguf", sizeBytes: 5_000_000_000),
            SwarmQuantFileInput(path: "Model-Q8_0.gguf", sizeBytes: 12_000_000_000),
        ])
        #expect(SwarmClientLogic.recommendedQuantID(options: quants, hostRamBytes: ram16) == "Model-Q4_K_M.gguf")
        #expect(SwarmClientLogic.formatSpeedBps(0) == "—")
        #expect(SwarmClientLogic.formatSpeedBps(12_500_000) == "12.5 MB/s")
        #expect(SwarmClientLogic.isPreviewablePath("README.md"))
        #expect(SwarmClientLogic.isPreviewablePath("modeling_custom.py"))
        #expect(!SwarmClientLogic.isPreviewablePath("../etc/passwd"))
        #expect(!SwarmClientLogic.isPreviewablePath("index.html"))
        #expect(!SwarmClientLogic.isPreviewablePath("model.gguf"))

        // SwarmDetailPreviewState rejects stale responses after rapid file switching or sheet dismiss
        var preview = SwarmDetailPreviewState<String>()
        let seq1 = preview.begin(path: "README.md")
        let seq2 = preview.begin(path: "modeling.py")
        let staleApplied = preview.complete(seq: seq1, value: "stale readme")
        #expect(!staleApplied)
        let freshApplied = preview.complete(seq: seq2, value: "print('ok')")
        #expect(freshApplied)
        #expect(preview.preview == "print('ok')")

        let seq3 = preview.begin(path: "config.json")
        preview.reset()
        let lateComplete = preview.complete(seq: seq3, value: "late response after dismiss")
        let lateFail = preview.fail(seq: seq3, message: "late error after dismiss")
        #expect(!lateComplete)
        #expect(!lateFail)
        #expect(preview.preview == nil && preview.lastError == nil && !preview.isLoading)

        // Extended SwarmBrowseQueryKey invalidates on category/sort/fitsMachineOnly transitions
        var browse = SwarmBrowseState<MockBrowseItem>()
        let k1 = SwarmBrowseQueryKey(mirrorURL: "https://openface.co", useTorControlPlane: false, offlineSnapshotOnly: true, searchQuery: "", healthFilter: "all", safeOnly: true, officialOnly: false, categoryFilter: "chat", sortBy: "recommended", fitsMachineOnly: false)
        let k2 = SwarmBrowseQueryKey(mirrorURL: "https://openface.co", useTorControlPlane: false, offlineSnapshotOnly: true, searchQuery: "", healthFilter: "all", safeOnly: true, officialOnly: false, categoryFilter: "coding", sortBy: "smallest", fitsMachineOnly: true)
        _ = browse.beginInitialLoad(for: k1)
        let invalidated = browse.invalidateIfQueryChanged(current: k2)
        #expect(invalidated)
    }
}
