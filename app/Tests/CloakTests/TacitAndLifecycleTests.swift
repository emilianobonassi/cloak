import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("Private Funds Lifecycle Teardown & Tacit/STARFISH Dev-Gate Invariants")
struct TacitAndLifecycleTests {
    @Test("PrivateFundsTeardownCoordinator handles all 13 reasons, hard-locks on Local only downgrade, and keeps rail activation idempotent")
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

        #expect(PrivateFundsTeardownReason.allCases.count == 13)
        for (idx, reason) in PrivateFundsTeardownReason.allCases.enumerated() {
            var didReset = false
            coordinator.deactivateAll(reason: reason, resetSelection: { didReset = true })
            #expect(coordinator.sessionGeneration == UInt64(idx + 1))
            #expect(didReset)
        }
        #expect(evmDeactivations == PrivateFundsTeardownReason.allCases)
        #expect(tacitDeactivations == PrivateFundsTeardownReason.allCases)
        #expect(clipboardClears == 13)

        // Non-locked-out profile change invokes profileChanged without wiping clipboard
        let genBefore = coordinator.sessionGeneration
        coordinator.handleSecurityOrProfileChange(reason: .securityProfileChanged, lockedOut: false)
        #expect(coordinator.sessionGeneration == genBefore + 1)
        #expect(profileChanges == [.securityProfileChanged, .securityProfileChanged])
        #expect(clipboardClears == 13)

        // P0 Regression: downgrading securityProfile to .localOnly (lockedOut == true) MUST deliver a hard-lock reason!
        coordinator.handleSecurityOrProfileChange(reason: .securityProfileChanged, lockedOut: true)
        #expect(coordinator.sessionGeneration == genBefore + 2)
        #expect(evmDeactivations.last?.locksWalletsHard == true)
        #expect(tacitDeactivations.last?.locksWalletsHard == true)
        #expect(clipboardClears == 14)

        // Explicit offlineEnforced lockdown delivers hard-lock reason
        coordinator.handleSecurityOrProfileChange(reason: .offlineEnforced, lockedOut: true)
        #expect(coordinator.sessionGeneration == genBefore + 3)
        #expect(evmDeactivations.last == .offlineEnforced)
        #expect(tacitDeactivations.last == .offlineEnforced)
        #expect(clipboardClears == 15)

        // Rail switch deactivates inactive adapters while staying idempotent on repeated activation of active rail
        evmDeactivations.removeAll(); tacitDeactivations.removeAll()
        let genRail = coordinator.sessionGeneration
        coordinator.activateRail("evm", reason: .railSwitched)
        #expect(coordinator.sessionGeneration == genRail + 1)
        #expect(coordinator.activeRailID == "evm")
        #expect(evmDeactivations.isEmpty)
        #expect(tacitDeactivations == [.railSwitched])

        coordinator.activateRail("evm", reason: .railSwitched)
        #expect(coordinator.sessionGeneration == genRail + 1)
        #expect(tacitDeactivations.count == 1)

        coordinator.activateRail(nil, reason: .railSwitched)
        #expect(coordinator.sessionGeneration == genRail + 2)
        #expect(evmDeactivations == [.railSwitched])

        coordinator.stopAllForQuit()
        #expect(quitCount == 2)
        #expect(clipboardClears == 18)

        for hard in [PrivateFundsTeardownReason.systemSleep, .screenSleep, .emergencyLockdown, .offlineEnforced, .projectProfileSwitched] {
            #expect(hard.locksWalletsHard)
        }
        for soft in [PrivateFundsTeardownReason.windowClosed, .windowHidden, .windowMiniaturized, .sphereChanged, .railSwitched] {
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
        let blocked = TacitCeremonyPreFlight(freeBytes: 10_000_000_000, cpuCores: 8, qosPauseReason: nil, transportOptIn: true)
        #expect(!blocked.diskReady && !blocked.readyToRun)
        let batteryPaused = TacitCeremonyPreFlight(freeBytes: 30_000_000_000, cpuCores: 8, qosPauseReason: "Paused on battery", transportOptIn: true)
        #expect(!batteryPaused.qosReady && !batteryPaused.readyToRun)
        let ok = TacitCeremonyPreFlight(freeBytes: 30_000_000_000, cpuCores: 8, qosPauseReason: nil, transportOptIn: true)
        #expect(ok.readyToRun)
        #expect(TacitCeremonyPreFlight.verifySHA256(data: Data("abc".utf8), expectedHex: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"))
        #expect(!TacitCeremonyPreFlight.verifySHA256(data: Data("abc".utf8), expectedHex: TacitCeremonyPreFlight.pinnedDarwinArm64Sha256))
    }

    @Test("CloakFFI starfish.* ops are available in dev-private-funds builds")
    func ffiStarfishDevOpsRoundTrip() throws {
        struct Reg: Decodable { let quantumStatusNotice: String }
        let reg: Reg = try CloakFFI.invoke("starfish.registry")
        #expect(reg.quantumStatusNotice.contains("ML-KEM-768"))
        #expect(reg.quantumStatusNotice.contains("Ziren"))
    }
    #endif
}
