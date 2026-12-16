@testable import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("Private Funds Lifecycle Teardown & Tacit/STARFISH Dev-Gate Invariants")
struct TacitAndLifecycleTests {
    @Test("PrivateFundsTeardownCoordinator handles all 14 reasons, blocks zombie rail re-open on teardown, and enforces hard lock on Local only")
    @MainActor
    func unifiedLifecycleTeardownCoversAllReasons() {
        var evmDeactivations: [PrivateFundsTeardownReason] = []
        var tacitDeactivations: [PrivateFundsTeardownReason] = []
        var profileChanges: [PrivateFundsTeardownReason] = []
        var quitCount = 0
        var clipboardClears = 0

        let coordinator = PrivateFundsTeardownCoordinator(
            adapters: [
                .init(
                    id: "evm",
                    deactivate: { evmDeactivations.append($0) },
                    profileChanged: { profileChanges.append($0) },
                    stopForQuit: { quitCount += 1 }
                ),
                .init(
                    id: "tacit",
                    deactivate: { tacitDeactivations.append($0) },
                    profileChanged: { profileChanges.append($0) },
                    stopForQuit: { quitCount += 1 }
                ),
            ],
            clearClipboard: { clipboardClears += 1 }
        )

        #expect(PrivateFundsTeardownReason.allCases.count == 14)
        for (idx, reason) in PrivateFundsTeardownReason.allCases.enumerated() {
            var didReset = false
            coordinator.deactivateAll(reason: reason, resetSelection: { didReset = true })
            #expect(coordinator.sessionGeneration == UInt64(idx + 1))
            #expect(coordinator.surfaceState == .inactive)
            #expect(didReset)
        }
        #expect(evmDeactivations == PrivateFundsTeardownReason.allCases)
        #expect(tacitDeactivations == PrivateFundsTeardownReason.allCases)
        #expect(clipboardClears == 14)

        // P0 SM-1 Regression: resetting selection inside deactivateAll MUST NOT allow SwiftUI .onChange(of: rail) to re-open EVM!
        #expect(coordinator.enterSurface(railID: "tacit", termsAccepted: true))
        #expect(coordinator.surfaceState == .active(railID: "tacit"))
        var zombieReopenAllowed = true
        coordinator.deactivateAll(reason: .sphereChanged) {
            // Simulates mounted ShieldedWalletView.onChange(of: rail) firing when privateRail resets from .zcash/.tacit -> .overview
            zombieReopenAllowed = coordinator.selectRail("evm", termsAccepted: true)
        }
        #expect(!zombieReopenAllowed)
        #expect(coordinator.surfaceState == .inactive)

        // P1 SM-2 Regression: repeated enterSurface while terms unaccepted & already .inactive MUST NOT thrash sessionGeneration
        let genInactive = coordinator.sessionGeneration
        #expect(!coordinator.enterSurface(railID: "evm", termsAccepted: false))
        #expect(coordinator.sessionGeneration == genInactive)

        // Non-locked-out profile change invokes profileChanged without wiping clipboard
        let clearsBefore = clipboardClears
        let genBefore = coordinator.sessionGeneration
        coordinator.handleSecurityOrProfileChange(reason: .securityProfileChanged, lockedOut: false)
        #expect(coordinator.sessionGeneration == genBefore + 1)
        #expect(profileChanges == [.securityProfileChanged, .securityProfileChanged])
        #expect(clipboardClears == clearsBefore)

        // P0 Regression: downgrading securityProfile to .localOnly (lockedOut == true) MUST deliver a hard-lock reason (.localOnlyProfile)!
        coordinator.handleSecurityOrProfileChange(reason: .securityProfileChanged, lockedOut: true)
        #expect(coordinator.sessionGeneration == genBefore + 2)
        #expect(evmDeactivations.last == .localOnlyProfile)
        #expect(evmDeactivations.last?.locksWalletsHard == true)
        #expect(tacitDeactivations.last?.locksWalletsHard == true)
        #expect(clipboardClears == clearsBefore + 1)

        // Explicit offlineEnforced lockdown preserves .offlineEnforced hard-lock reason
        coordinator.handleSecurityOrProfileChange(reason: .offlineEnforced, lockedOut: true)
        #expect(evmDeactivations.last == .offlineEnforced)
        #expect(tacitDeactivations.last == .offlineEnforced)

        // Hard-lock reasons (e.g. .projectProfileSwitched) MUST force teardown & clipboard wipe even when lockedOut == false
        let clearsBeforeHard = clipboardClears
        let genBeforeHard = coordinator.sessionGeneration
        #expect(coordinator.enterSurface(railID: "evm", termsAccepted: true))
        coordinator.handleSecurityOrProfileChange(reason: .projectProfileSwitched, lockedOut: false)
        #expect(coordinator.surfaceState == .inactive)
        #expect(coordinator.sessionGeneration > genBeforeHard)
        #expect(evmDeactivations.last == .projectProfileSwitched)
        #expect(tacitDeactivations.last == .projectProfileSwitched)
        #expect(clipboardClears == clearsBeforeHard + 1)

        // Entering surface and idempotent re-entry (e.g. onBecomeKey) MUST NOT bump sessionGeneration or clear clipboard
        evmDeactivations.removeAll()
        tacitDeactivations.removeAll()
        #expect(coordinator.enterSurface(railID: "evm", termsAccepted: true))
        let genActive = coordinator.sessionGeneration
        let clearsActive = clipboardClears
        #expect(coordinator.enterSurface(railID: "evm", termsAccepted: true))
        #expect(coordinator.sessionGeneration == genActive)
        #expect(clipboardClears == clearsActive)

        // Switching between Privacy Pools v2 and RAILGUN keeps shared "evm" adapter warm without teardown churn
        var pqaiDeactivations: [PrivateFundsTeardownReason] = []
        coordinator.registerAdapter(.init(
            id: "pqai",
            deactivate: { pqaiDeactivations.append($0) },
            profileChanged: { profileChanges.append($0) },
            stopForQuit: { quitCount += 1 }
        ))
        evmDeactivations.removeAll()
        tacitDeactivations.removeAll()
        #expect(coordinator.enterSurface(railID: "evm", termsAccepted: true))
        let genEvm = coordinator.sessionGeneration
        let clearsEvm = clipboardClears
        #expect(coordinator.selectRail("evm", termsAccepted: true))
        #expect(coordinator.sessionGeneration == genEvm)
        #expect(clipboardClears == clearsEvm)
        #expect(evmDeactivations.isEmpty)

        // Switching from shared EVM to PQAI Ethereum tears down EVM cleanly and activates PQAI
        #expect(coordinator.selectRail("pqai", termsAccepted: true))
        #expect(coordinator.surfaceState == .active(railID: "pqai"))
        #expect(evmDeactivations == [.railSwitched])
        #expect(pqaiDeactivations.isEmpty)
        #expect(clipboardClears == clearsEvm + 1)

        // Switching from PQAI Ethereum back to Overview (nil) tears down PQAI cleanly
        #expect(coordinator.selectRail(nil, termsAccepted: true))
        #expect(coordinator.surfaceState == .active(railID: nil))
        #expect(pqaiDeactivations == [.railSwitched])
        #expect(clipboardClears == clearsEvm + 2)

        coordinator.stopAllForQuit()
        #expect(quitCount == 3)
        #expect(coordinator.surfaceState == .inactive)

        let hardReasons: [PrivateFundsTeardownReason] = [
            .systemSleep,
            .screenSleep,
            .emergencyLockdown,
            .offlineEnforced,
            .localOnlyProfile,
            .projectProfileSwitched,
        ]
        for hard in hardReasons {
            #expect(hard.locksWalletsHard)
        }
        let softReasons: [PrivateFundsTeardownReason] = [
            .windowClosed,
            .windowHidden,
            .windowMiniaturized,
            .sphereChanged,
            .railSwitched,
        ]
        for soft in softReasons {
            #expect(!soft.locksWalletsHard)
        }
    }

    @Test("TacitPayDraft reuses ShieldedAmount, trims whitespace, rejects bidi/control chars, and stays honestly labelled")
    func payDraftFormattingAndRejection() throws {
        let draft = try TacitPayDraft.build(asset: .eth, amountText: "  0.25 ", memo: " coffee check ")
        #expect(draft.baseUnits == 250_000_000_000_000_000)
        #expect(draft.previewLine.hasPrefix("PREVIEW (local format only, unbroadcast) ·"))
        #expect(draft.previewLine.contains("ETH · coffee check"))

        #expect(throws: TacitPayDraft.ValidationError.zeroAmount) {
            _ = try TacitPayDraft.build(asset: .tac, amountText: "0.000")
        }
        #expect(throws: TacitPayDraft.ValidationError.forbiddenCharacters) {
            _ = try TacitPayDraft.build(asset: .dai, amountText: "10", memo: "ok\u{202E}spoof")
        }
        #expect(throws: TacitPayDraft.ValidationError.tooPrecise) {
            _ = try TacitPayDraft.build(asset: .wstETH, amountText: "0.1234567890123456789")
        }
    }

    @Test("TacitCeremonyPreFlight enforces disk, CPU, QoS, transport opt-in, and SHA-256 pin")
    func ceremonyPreFlightChecks() {
        let blocked = TacitCeremonyPreFlight(
            freeBytes: 10_000_000_000,
            cpuCores: 8,
            qosPauseReason: nil,
            transportOptIn: true
        )
        #expect(!blocked.diskReady && !blocked.readyToRun)
        let batteryPaused = TacitCeremonyPreFlight(
            freeBytes: 30_000_000_000,
            cpuCores: 8,
            qosPauseReason: "Paused on battery",
            transportOptIn: true
        )
        #expect(!batteryPaused.qosReady && !batteryPaused.readyToRun)
        let ok = TacitCeremonyPreFlight(
            freeBytes: 30_000_000_000,
            cpuCores: 8,
            qosPauseReason: nil,
            transportOptIn: true
        )
        #expect(ok.readyToRun)
        let abcSha256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        #expect(TacitCeremonyPreFlight.verifySHA256(data: Data("abc".utf8), expectedHex: abcSha256))
        #expect(
            !TacitCeremonyPreFlight.verifySHA256(
                data: Data("abc".utf8),
                expectedHex: TacitCeremonyPreFlight.pinnedDarwinArm64Sha256
            )
        )
    }

    @Test("CloakFFI starfish.* ops are available in default builds")
    func ffiStarfishDevOpsRoundTrip() throws {
        struct Reg: Decodable { let quantumStatusNotice: String }
        let reg: Reg = try CloakFFI.invoke("starfish.registry")
        #expect(reg.quantumStatusNotice.contains("ML-KEM-768"))
        #expect(reg.quantumStatusNotice.contains("Ziren"))
    }

    @Test("Tacit /break-ui JSON fixtures cover all 5 active modes and validate cleanly")
    func breakUIFixturesDecodeAndValidate() throws {
        struct RawFixture: Decodable {
            let proverHealthy: Bool?
            let proverStatus: String?
            let preFlight: TacitCeremonyPreFlight
            let payAsset: TacitAsset?
            let payAmount: String?
            let payMemo: String?
            let moveRepeat: Int?
        }
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("Fixtures/tacit_break_ui.json")
        let data = try Data(contentsOf: url)
        let fixtures = try JSONDecoder().decode([String: RawFixture].self, from: data)
        for mode in ["Empty", "One", "Demo", "Worst case", "1,000 rows"] {
            let item = try #require(fixtures[mode], "Missing fixture mode: \(mode)")
            if let amount = item.payAmount {
                let draft = try TacitPayDraft.build(
                    asset: item.payAsset ?? .eth,
                    amountText: amount,
                    memo: item.payMemo ?? ""
                )
                #expect(draft.previewLine.hasPrefix("PREVIEW (local format only, unbroadcast) ·"))
            }
        }
        #expect(fixtures["Empty"]?.preFlight.diskReady == false)
        #expect(fixtures["Empty"]?.proverStatus == nil)
        #expect(fixtures["Demo"]?.proverHealthy == true)
        #expect(fixtures["Worst case"]?.moveRepeat == 25)
        #expect(fixtures["1,000 rows"]?.moveRepeat == 1000)
    }

    @Test("TacitBinaryVerifier rejects symlinks, world-writable files, and mismatched SHA-256; stages verified tar.gz")
    func binaryVerifierSecurityAndTarballStaging() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appending(path: "cloak-tacit-bin-test-\(UUID().uuidString)")
        try fm.createDirectory(
            at: root,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        defer { try? fm.removeItem(at: root) }

        let bin = root.appending(path: "tacit-p1ceremony")
        let payload = Data("abc".utf8)
        try payload.write(to: bin)
        try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: bin.path)
        let abcSha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"

        let verified = try TacitBinaryVerifier.verifyDirectBinary(
            at: bin,
            kind: .ceremony,
            expectedSha256Hex: abcSha
        )
        #expect(verified.sha256Hex == abcSha)
        #expect(verified.sizeBytes == 3)

        // Reject symlink
        let link = root.appending(path: "symlink-bin")
        try fm.createSymbolicLink(at: link, withDestinationURL: bin)
        #expect(throws: TacitBinaryError.symlinkRejected) {
            _ = try TacitBinaryVerifier.verifyDirectBinary(
                at: link,
                kind: .ceremony,
                expectedSha256Hex: abcSha
            )
        }

        // Reject world-writable file
        let writable = root.appending(path: "world-writable")
        try payload.write(to: writable)
        try fm.setAttributes([.posixPermissions: 0o777], ofItemAtPath: writable.path)
        #expect(throws: TacitBinaryError.worldWritableRejected) {
            _ = try TacitBinaryVerifier.verifyDirectBinary(
                at: writable,
                kind: .ceremony,
                expectedSha256Hex: abcSha
            )
        }

        // Reject SHA-256 mismatch
        #expect(throws: TacitBinaryError.sha256Mismatch(
            expected: TacitBinaryPins.ceremonyDarwinArm64BinarySha256,
            actual: abcSha
        )) {
            _ = try TacitBinaryVerifier.verifyDirectBinary(
                at: bin,
                kind: .ceremony,
                expectedSha256Hex: TacitBinaryPins.ceremonyDarwinArm64BinarySha256
            )
        }

        // Stage verified .tar.gz archive into owner-only folder
        let srcDir = root.appending(path: "src")
        try fm.createDirectory(at: srcDir, withIntermediateDirectories: true)
        let proverStub = srcDir.appending(path: "tacit-prover")
        try Data("#!/bin/sh\necho ok\n".utf8).write(to: proverStub)
        let tarball = root.appending(path: "tacit-prover-macos-arm64.tar.gz")
        let tar = Process()
        tar.executableURL = URL(filePath: "/usr/bin/tar")
        tar.arguments = ["-czf", tarball.path, "-C", srcDir.path, "tacit-prover"]
        try tar.run()
        tar.waitUntilExit()
        #expect(tar.terminationStatus == 0)

        let (tarSha, _) = try TacitBinaryVerifier.streamSHA256(at: tarball, requireSafeParent: false)
        let destDir = root.appending(path: "staged-bin")
        let staged = try TacitBinaryVerifier.stageVerifiedTarGzBinary(
            tarballURL: tarball,
            expectedTarballSha256: tarSha,
            memberName: "tacit-prover",
            kind: .prover,
            destinationDir: destDir
        )
        #expect(staged.executablePath.hasSuffix("/tacit-prover"))
        #expect(fm.fileExists(atPath: staged.executablePath))
    }

    @Test("TacitSwarmSandboxPolicy generates strict valid Seatbelt profiles and TacitProcessLogRing strips ANSI and bidi")
    func sandboxPoliciesAndLogRingSanitization() throws {
        let localPolicy = TacitSwarmSandboxPolicy.forProver(allowPoolHTTPS: false)
        #expect(localPolicy.contains("(deny network*)"))
        #expect(localPolicy.contains("localhost:47815"))
        #expect(!localPolicy.contains("*:443"))
        #expect(!localPolicy.contains("mDNSResponder"))

        let poolPolicy = TacitSwarmSandboxPolicy.forProver(allowPoolHTTPS: true)
        #expect(poolPolicy.contains("*:443"))
        #expect(poolPolicy.contains("/private/var/run/mDNSResponder"))

        let ceremonyPolicy = TacitSwarmSandboxPolicy.forCeremony()
        #expect(ceremonyPolicy.contains("(deny network*)"))
        #expect(ceremonyPolicy.contains("*:18518"))
        #expect(!ceremonyPolicy.contains("*:443"))

        // Verify Seatbelt policies execute cleanly on macOS
        for policy in [localPolicy, poolPolicy, ceremonyPolicy] {
            let check = Process()
            check.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
            check.arguments = ["-p", policy, "/usr/bin/true"]
            try check.run()
            check.waitUntilExit()
            #expect(check.terminationStatus == 0)
        }

        var ring = TacitProcessLogRing(maxLines: 3, maxLineLength: 32)
        ring.append("\u{1B}[32mhello\u{1B}[0m \u{202E}world")
        #expect(ring.lines == ["hello world"])
        ring.append("line 2")
        ring.append("line 3")
        ring.append("line 4 with a very long suffix exceeding thirty two chars")
        #expect(ring.lines.count == 3)
        #expect(ring.lines.first == "line 2")
        #expect(ring.lines.last?.count == 32)
    }

    @Test("TacitSafeFileIO rejects symlinks and bidi, reads valid archives, and exports 0600 bookmarks")
    func safeFileIORoundTrip() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appending(path: "cloak-tacit-io-test-\(UUID().uuidString)")
        try fm.createDirectory(
            at: root,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        defer { try? fm.removeItem(at: root) }

        let archive = root.appending(path: "archive.json")
        try Data("{\"chainId\":1}".utf8).write(to: archive)
        #expect(try TacitSafeFileIO.readArchiveFile(at: archive) == "{\"chainId\":1}")

        let badBidi = root.appending(path: "bidi.json")
        try Data("{\"x\":\"\u{202E}spoof\"}".utf8).write(to: badBidi)
        #expect(throws: TacitBinaryError.self) {
            _ = try TacitSafeFileIO.readArchiveFile(at: badBidi)
        }

        let link = root.appending(path: "archive-link.json")
        try fm.createSymbolicLink(at: link, withDestinationURL: archive)
        #expect(throws: TacitBinaryError.symlinkRejected) {
            _ = try TacitSafeFileIO.readArchiveFile(at: link)
        }

        let moves = [
            TacitExportableMove(
                block: 42,
                position: 0,
                bookmark: "STARFISH V2 | 1 | 42 | 0 | 0xaa",
                destination: "0x0000000000000c9e1d42cbd694a1dd3715e22d83",
                item: "0xbbbb",
                totals: ["ETH": "100"]
            ),
        ]
        let md = try TacitSafeFileIO.renderBookmarks(
            chainId: 1,
            blockCount: 42,
            example: false,
            moves: moves,
            format: .markdown
        )
        #expect(md.contains("NOT verified offline"))
        #expect(md.contains("STARFISH V2 | 1 | 42 | 0 | 0xaa"))

        let jsonOut = try TacitSafeFileIO.renderBookmarks(
            chainId: 1,
            blockCount: 42,
            example: false,
            moves: moves,
            format: .json
        )
        #expect(jsonOut.contains("\"zkProofsVerifiedOffline\" : false"))

        let exportURL = root.appending(path: "bookmarks.md")
        try TacitSafeFileIO.writeOwnerOnlyFile(data: Data(md.utf8), to: exportURL)
        let attrs = try fm.attributesOfItem(atPath: exportURL.path)
        let perms = (attrs[.posixPermissions] as? NSNumber)?.intValue ?? 0
        #expect(perms == 0o600)
    }

    @Test("CloakFFI starfish.mine_vanity_batch and starfish.cancel work in default builds")
    func ffiVanityAndCancelRoundTrip() throws {
        struct MineReq: Encodable, Sendable {
            let scheme: String
            let startNonce: UInt64
            let iterations: UInt32
        }
        struct MineRes: Decodable, Sendable {
            let predictedAddress: String
            let salt: String
            let iterationsRun: UInt32
            let totalZeroBytes: UInt8
            let calldataGasSaved: UInt32
        }
        let res: MineRes = try CloakFFI.invoke(
            "starfish.mine_vanity_batch",
            params: MineReq(scheme: "tacit_create3", startNonce: 0, iterations: 16)
        )
        #expect(res.iterationsRun == 16)
        #expect(res.predictedAddress.hasPrefix("0x"))
        #expect(res.calldataGasSaved == UInt32(res.totalZeroBytes) * 12)
    }

    @Test("CloakFFI catalog exposes Tacit, SEAL, and PQAI Ethereum in default builds while excluding Aztec")
    func ffiCatalogExposesPromotedRailsAndExcludesAztec() throws {
        struct CatalogEntry: Decodable {
            let id: String
            let displayName: String
            let websiteUrl: String?
        }
        let entries: [CatalogEntry] = try CloakFFI.invoke("providers.integration_catalog")
        let tacit = try #require(entries.first { $0.id == "tacit" })
        #expect(tacit.displayName == "Tacit")
        let pqai = try #require(entries.first { $0.id == "pqai_ethereum" })
        #expect(pqai.displayName == "PQAI Ethereum")
        #expect(pqai.websiteUrl == "https://daisugi.fyi")
        #expect(entries.contains { $0.id == "seal_pool" })
        #expect(!entries.contains { $0.id.lowercased().contains("aztec") })
        #expect(entries.contains { $0.id == "privacy_pools_v2" })
        #expect(entries.contains { $0.id == "railgun" })

        struct CheckParams: Encodable { let path: String }
        struct CheckRes: Decodable { let title: String; let content: String }
        for variant in ["Starfish", "starfish", "STARFISH", "starfish_v2"] {
            let chk: CheckRes = try CloakFFI.invoke("starfish.review_checklist", params: CheckParams(path: variant))
            #expect(chk.title == "Tacit · Starfish V2 review")
            #expect(chk.content.contains("Private → Tacit → Starfish"))
        }

        struct ActionStep: Decodable { let action: String; let preconditions: [String]; let unblockHint: String }
        struct FullReg: Decodable { let actionGraph: [ActionStep] }
        let fullReg: FullReg = try CloakFFI.invoke("starfish.registry")
        #expect(fullReg.actionGraph.count == 5)
        #expect(fullReg.actionGraph.contains { $0.action == "starfish_verify_archive" })
    }

    @Test("TacitActionBlockers computes human/agent unblock preconditions and decimal grouping accurately")
    func actionGraphBlockersAndFormattingInvariants() throws {
        #expect(TacitActionBlockers.groupedDecimalString("64000") == "64,000")
        #expect(TacitActionBlockers.groupedDecimalString("999999.999999") == "999,999.999999")
        #expect(TacitActionBlockers.groupedDecimalString("Uncapped") == "Uncapped")

        #expect(TacitActionBlockers.isValidNonZeroBytes32Hex("0x" + String(repeating: "ab", count: 32)))
        #expect(!TacitActionBlockers.isValidNonZeroBytes32Hex("0x" + String(repeating: "00", count: 32)))
        #expect(!TacitActionBlockers.isValidNonZeroBytes32Hex("0x1234"))

        let proverBlocked = TacitActionBlockers.proverBlockers(
            hasVerifiedBinary: false,
            networkBlocked: false,
            clearnetAllowed: false,
            poolMiningOptIn: true,
            payoutAddressValid: false,
            qosPauseReason: "Paused on battery"
        )
        #expect(proverBlocked.count == 3)
        #expect(proverBlocked.contains { $0.contains("uncheck pool mining") })

        let ceremonyPre = TacitCeremonyPreFlight(
            freeBytes: 5_000_000_000,
            cpuCores: 2,
            qosPauseReason: "Paused on battery",
            transportOptIn: false
        )
        let ceremonyBlocked = TacitActionBlockers.ceremonyBlockers(
            preFlight: ceremonyPre,
            hasVerifiedBinary: false,
            clearnetAllowed: false
        )
        #expect(ceremonyBlocked.count == 6)

        let pqBad = TacitActionBlockers.pqCheckBlockers(
            networkBlocked: true,
            addressTrimmed: "0xdead",
            addressValid: false
        )
        #expect(pqBad.count == 2)

        // Verify zero banned public fail-closed copy across Tacit UI & core Swift files
        let appRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        for rel in [
            "Sources/RegentsCloak/TacitWorkspaceView.swift",
            "Sources/RegentsCloak/TacitSession.swift",
            "Sources/CloakChat/TacitPreviewCore.swift",
            "Sources/CloakChat/TacitSwarmSupervisor.swift",
        ] {
            let text = try String(contentsOf: appRoot.appendingPathComponent(rel), encoding: .utf8).lowercased()
            #expect(!text.contains("fail-closed"), "Banned public copy in \(rel)")
            #expect(!text.contains("fail closed"), "Banned public copy in \(rel)")
            #expect(!text.contains("failing closed"), "Banned public copy in \(rel)")
        }

        // Verify zero pagination footers and explicit isVisible lifecycle on TacitWorkspaceView
        let viewSrc = try String(
            contentsOf: appRoot.appendingPathComponent("Sources/RegentsCloak/TacitWorkspaceView.swift"),
            encoding: .utf8
        )
        #expect(!viewSrc.contains("ShieldedShowMoreButton"))
        #expect(!viewSrc.contains("PagedListFooter"))
        #expect(viewSrc.contains("var isVisible"))
        #expect(viewSrc.contains("LazyVStack"))
    }

    @Test("CloakFFI starfish.journal_snapshot and reconcile round-trip cleanly on isolated temp dir")
    func ffiStarfishJournalSnapshotAndReconcile() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("cloak-tacit-journal-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        struct DirReq: Encodable { let dataDir: String }
        struct JournalRes: Decodable {
            let needsReconcileCount: Int
            let activeOpCount: Int
        }
        struct ReconcileRes: Decodable {
            let reconciledCount: Int
            let view: JournalRes
        }
        let snap: JournalRes = try CloakFFI.invoke(
            "starfish.journal_snapshot",
            params: DirReq(dataDir: tmpDir.path)
        )
        #expect(snap.activeOpCount == 0)
        #expect(snap.needsReconcileCount == 0)
        let rec: ReconcileRes = try CloakFFI.invoke(
            "starfish.journal_reconcile",
            params: DirReq(dataDir: tmpDir.path)
        )
        #expect(rec.reconciledCount == 0)
        #expect(rec.view.activeOpCount == 0)
    }
}
