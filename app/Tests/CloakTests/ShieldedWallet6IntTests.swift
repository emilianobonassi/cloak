@testable import CloakChat
import Foundation
import Testing

@Suite("Shielded Wallet 6-Integration State Machines, Hardware Policy & Break-UI Fixtures")
struct ShieldedWallet6IntTests {
    @Test("Ledger Nano S EOL blocks before semver parsing even on unverified 0.0.0 firmware")
    func nanoSEolPrecedesSemverParse() {
        let decision = ShieldedHardwarePolicy.evaluate(
            vendor: "ledger",
            model: "nano_s",
            transport: "usb_hid",
            firmwareVersion: "0.0.0",
            appVersion: nil
        )
        #expect(!decision.isAllowed)
        #expect(decision.blockReason?.lowercased().contains("end-of-life") == true)
        #expect(ShieldedHardwareDisclosure.summary.contains("NOT on-device 0zk signing"))
        #expect(ShieldedHardwareDisclosure.summary.contains("real hardware"))
    }

    @Test("SandboxedWalletProcess builds deny-all sandbox policy with exact loopback ports")
    func sandboxedWalletProcessPolicy() {
        let offline = SandboxedWalletProcess.sandboxPolicy(tunnelPort: nil)
        #expect(offline.contains("(deny network*)"))
        #expect(!offline.contains("remote tcp"))

        let online = SandboxedWalletProcess.sandboxPolicy(
            tunnelPort: 41234,
            loopbackPorts: [8545],
            bindLoopbackPort: 49152
        )
        #expect(online.contains("(allow network-outbound (remote tcp \"localhost:41234\"))"))
        #expect(online.contains("(allow network-outbound (remote tcp \"localhost:8545\"))"))
        #expect(online.contains("(allow network-bind (local tcp \"localhost:49152\"))"))
    }

    @Test("ZcashSessionStateReducer fences stale generation and locked state while preserving outcomeUnknown")
    func zcashSessionReducerFences() {
        #expect(!ZcashSessionStateReducer.shouldApplySyncResult(startedGen: 1, currentGen: 2, isLocked: false))
        #expect(!ZcashSessionStateReducer.shouldApplySyncResult(startedGen: 2, currentGen: 2, isLocked: true))
        #expect(ZcashSessionStateReducer.shouldApplySyncResult(startedGen: 2, currentGen: 2, isLocked: false))

        let outcome = ZcashSessionStateReducer.outcomeAfterSendError(
            existingPending: ["tx1"],
            newlyPersisted: ["tx2"],
            online: true
        )
        #expect(outcome == .outcomeUnknown(txids: ["tx1", "tx2"]))
    }

    @Test("Break-UI worst-case notes and activity datasets preserve redaction and exact formatting")
    func breakUIWorstCaseNotesAndActivityFixtures() {
        let now: Int64 = 1_800_000_000
        let notes = ShieldedNotesSnapshot(
            chainId: 1,
            asOfBlock: 21_480_999,
            asOfUnix: now,
            notes: [
                ShieldedNoteRecord(
                    id: "n-huge",
                    tokenSymbol: "USDC",
                    amountDecimal: "12345678.901234",
                    chainId: 1,
                    lockReason: .spendable,
                    receivedAtUnix: now - 300,
                    commitmentPrefix: "0x9f8e7d6c5b4a3210fedcba9876543210"
                ),
                ShieldedNoteRecord(
                    id: "n-epoch",
                    tokenSymbol: "WETH",
                    amountDecimal: "0.000001",
                    chainId: 1,
                    lockReason: .poiStandby(remainingSeconds: 1800, standbyEndsAtUnix: now + 1800),
                    receivedAtUnix: 0,
                    commitmentPrefix: "0x11112222333344445555666677778888"
                ),
            ]
        )
        #expect(notes.spendableNotes.count == 1)
        #expect(notes.lockedNotes.count == 1)
        #expect(notes.spendableNotes[0].formattedAmount.contains("12,345,678.90"))

        let entries: [ShieldedActivityEntry] = (0..<1_000).map { i in
            let kind: ShieldedActionKind = i == 0 ? .unshield : .shield
            let amount = i == 0 ? "12345678.90" : "\(i + 1)"
            let status: ShieldedActivityStatus = i == 0 ? .poiStandby : .confirmed
            let ts: Int64 = i == 0 ? 1 : now - Int64(i * 3600)
            let counterparty = i == 0
                ? "Aleksandra Wiśniewska-Kowalczyk · نور الهدى عبد الرحمن · [evil](https://example.com) · <script>alert(1)</script>"
                : "Pool #\(i)"
            return ShieldedActivityEntry(
                id: "act-\(i)",
                kind: kind,
                tokenSymbol: "USDC",
                amountDecimal: amount,
                feeDecimal: "0.42",
                status: status,
                timestampUnix: ts,
                txHash: String(format: "0x%064x", i),
                counterpartyLabel: counterparty,
                broadcastMode: .publicBroadcaster
            )
        }
        let activity = ShieldedActivitySnapshot(chainId: 1, asOfUnix: now, entries: entries)
        #expect(activity.entries.count == 1_000)
        #expect(activity.entries[0].formattedSignedAmount == "−12,345,678.9 USDC")
    }
}
