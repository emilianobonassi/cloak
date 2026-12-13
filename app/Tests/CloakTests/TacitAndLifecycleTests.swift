import CloakChat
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
            // Simulates mounted ShieldedWalletView.onChange(of: rail) firing when privateRail resets from .zcash/.tacit -> .evm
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

        // Entering surface and idempotent re-entry (e.g. onBecomeKey) MUST NOT bump sessionGeneration or clear clipboard
        evmDeactivations.removeAll()
        tacitDeactivations.removeAll()
        #expect(coordinator.enterSurface(railID: "evm", termsAccepted: true))
        let genActive = coordinator.sessionGeneration
        let clearsActive = clipboardClears
        #expect(coordinator.enterSurface(railID: "evm", termsAccepted: true))
        #expect(coordinator.sessionGeneration == genActive)
        #expect(clipboardClears == clearsActive)

        // Switching rail via selectRail while active deactivates prior rail and clears clipboard
        #expect(coordinator.selectRail(nil, termsAccepted: true))
        #expect(coordinator.surfaceState == .active(railID: nil))
        #expect(evmDeactivations == [.railSwitched])
        #expect(clipboardClears == clearsActive + 1)

        coordinator.stopAllForQuit()
        #expect(quitCount == 2)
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

    #if CLOAK_DEV_PRIVATE_FUNDS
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

    @Test("CloakFFI starfish.* ops are available in dev-private-funds builds")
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
    #endif
}
