import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("Private Funds Lifecycle Teardown & Tacit/STARFISH Dev-Gate Invariants")
struct TacitAndLifecycleTests {
    @Test("PrivateFundsTeardownCoordinator handles all 13 TeardownReasons, bumps sessionGeneration, invokes all adapters, and clears clipboard")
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

        // Locked-out profile change triggers hard deactivate + clipboard clear
        coordinator.handleSecurityOrProfileChange(reason: .offlineEnforced, lockedOut: true)
        #expect(coordinator.sessionGeneration == genBefore + 2)
        #expect(evmDeactivations.last == .offlineEnforced)
        #expect(tacitDeactivations.last == .offlineEnforced)
        #expect(clipboardClears == 14)

        // Rail switch deactivates inactive adapters while staying idempotent on repeated activation of the active rail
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

        // Switching to overview (nil) tears down the previously active rail
        coordinator.activateRail(nil, reason: .railSwitched)
        #expect(coordinator.sessionGeneration == genRail + 2)
        #expect(evmDeactivations == [.railSwitched])

        // Quit stops every registered rail and clears clipboard
        coordinator.stopAllForQuit()
        #expect(quitCount == 2)
        #expect(clipboardClears == 17)

        // Hard-lock classification matrix
        for hard in [PrivateFundsTeardownReason.systemSleep, .screenSleep, .emergencyLockdown, .offlineEnforced, .projectProfileSwitched] {
            #expect(hard.locksWalletsHard)
        }
        for soft in [PrivateFundsTeardownReason.windowClosed, .windowHidden, .windowMiniaturized, .sphereChanged, .railSwitched] {
            #expect(!soft.locksWalletsHard)
        }
    }

    #if CLOAK_DEV_PRIVATE_FUNDS
    @Test("TacitPayDraft validates decimal amounts, trims whitespace, rejects bidi/control chars, and stays honestly labelled")
    func payDraftFormattingAndRejection() throws {
        let draft = try TacitPayDraft.build(asset: .eth, amountText: "  0.25 ", memo: " coffee check ")
        #expect(draft.baseUnits == 250_000_000_000_000_000)
        #expect(draft.formattedAmount == "0.25 ETH")
        #expect(draft.previewLine.hasPrefix("PREVIEW (local format only, unbroadcast) · 0.25 ETH · coffee check"))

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

    @Test("TacitERC8810 encodes entryOf(address) via Keccak-256 and decodes 8-word registry entries")
    func erc8810CallCodecAndEntryDecode() {
        let call = TacitERC8810.encodeEntryOf(address: "0x0000000000000c9e1d42cbd694a1dd3715e22d83")
        #expect(call != nil)
        #expect(call?.count == 2 + 8 + 64)
        #expect(TacitERC8810.encodeEntryOf(address: "0xnotanaddress") == nil)

        let w0 = String(repeating: "aa", count: 32)
        let w1 = String(repeating: "00", count: 32)
        let w2 = String(format: "%064x", 1_797_180_000)
        let w3 = String(format: "%064x", 1_797_180_000)
        let w4 = String(format: "%064x", 1)
        let w5 = String(format: "%064x", 1)
        let w6 = String(format: "%064x", 1)
        let w7 = String(repeating: "00", count: 32)
        let decoded = TacitERC8810.decodeEntry(hex: "0x" + w0 + w1 + w2 + w3 + w4 + w5 + w6 + w7)
        #expect(decoded?.registered == true)
        #expect(decoded?.permanent == true)
        #expect(decoded?.nonce == 1)
        #expect(decoded?.alg == 1)
        #expect(decoded?.keyAuthorized == true)
        #expect(TacitERC8810.decodeCodeKind(hex: "0x") == "EOA")
        #expect(TacitERC8810.decodeCodeKind(hex: "0xef0100" + String(repeating: "11", count: 20)) == "EIP-7702")
    }

    @Test("TacitStarfishABI decodes packed 4x u64 caps and dual-leg disabled bitmask")
    func starfishABIDecoders() {
        let packed = "0x" + String(format: "%016x%016x%016x%016x", 1_000_000_000 as UInt64, 10_000_000_000_000 as UInt64, 2_500_000_000_000 as UInt64, 1_000_000_000 as UInt64)
        let caps = TacitStarfishABI.decodeCaps(packed)
        #expect(caps == [1_000_000_000, 10_000_000_000_000, 2_500_000_000_000, 1_000_000_000])
        #expect(TacitStarfishABI.formatUnits(1_000_000_000, symbol: "ETH") == "10 ETH")
        let legsBoth = TacitStarfishABI.legsStatus(disabledMask: 0)
        #expect(legsBoth.count == 2 && legsBoth[0].active && legsBoth[1].active)
        let legsOnlyZiren = TacitStarfishABI.legsStatus(disabledMask: 2)
        #expect(legsOnlyZiren[0].active && !legsOnlyZiren[1].active)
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
