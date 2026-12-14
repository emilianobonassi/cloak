@testable import CloakChat
import Foundation
import Testing
@Suite("Shielded Wallet Phase 4B — USB-Only Hardware-Derived Custody & 2-Hop AI Activation")
struct ShieldedWalletHardwareCustodyTests {
    @Test("USB-only policy blocks Bluetooth/BLE, EOL Nano S, and unsafe Ledger/Trezor versions fail-closed")
    func usbPolicyBlocksUnsafeTransportsAndVersions() {
        let cases: [(vendor: String, model: String, transport: String, fw: String, app: String?, allowed: Bool, reason: String?)] = [
            ("ledger", "nano_x", "bluetooth", "2.2.4", "1.12.0", false, "Bluetooth"),
            ("ledger", "nano_x", "usb_hid", "2.2.4", "1.10.4", false, "1.11.0"),
            ("ledger", "nano_s", "usb_hid", "2.1.0", "1.12.0", false, "end-of-life"),
            ("trezor", "trezor_safe_3", "usb_hid", "2.6.9", nil, false, nil),
            ("ledger", "nano_x", "usb_hid", "2.2.4", "1.12.0", true, nil),
            ("trezor", "trezor_safe_3", "usb_hid", "2.8.0", nil, true, nil),
        ]
        for tc in cases {
            let res = ShieldedHardwarePolicy.evaluate(vendor: tc.vendor, model: tc.model, transport: tc.transport, firmwareVersion: tc.fw, appVersion: tc.app)
            #expect(res.isAllowed == tc.allowed)
            if let reason = tc.reason { #expect(res.blockReason?.contains(reason) == true) }
        }
    }
    @Test("Ledger 64-byte USB HID APDU framing and Trezor wire framing round-trip cleanly")
    func hidFramersRoundTrip() {
        #expect(LedgerHIDFramer.getAppConfigurationAPDU == Data([0xE0, 0x06, 0x00, 0x00, 0x00]))
        let parsedVer = LedgerHIDFramer.parseAppConfigurationResponse(Data([0x01, 1, 12, 0, 0x90, 0x00]))
        #expect(parsedVer == HardwareSemVer(major: 1, minor: 12, patch: 0))
        let challenge = ShieldedHardwareDisclosure.challengeMessage(accountIndex: 0)
        let apdus = LedgerHIDFramer.signPersonalMessageAPDUs(accountIndex: 0, message: challenge)
        #expect(!apdus.isEmpty)
        let packets = LedgerHIDFramer.frameHIDPackets(apdu: apdus[0])
        #expect(packets.count >= 2)
        #expect(packets.allSatisfy { $0.count == 64 })
        #expect(LedgerHIDFramer.unframeHIDPackets(packets) == apdus[0])
        let trezorPackets = TrezorWireFramer.frameWireMessage(messageType: 0, payload: Data())
        #expect(trezorPackets.count == 1)
        #expect(trezorPackets[0].prefix(3) == Data([0x3F, 0x23, 0x23])) // "?##"
    }
    @Test("2-hop PrivateAIFundingQuote preserves 24-field golden vector when nil and binds field #25 when set")
    func twoHopAiQuoteDigestAndVerifier() {
        let fixedNow: Int64 = 1_760_000_000
        func makeQuote(destinationDepositAddress: String?) -> PrivateAIFundingQuote {
            PrivateAIFundingQuote(
                quoteId: "golden-ai-1", target: .veniceBaseUsdc, sourceChainId: .ethereum, destinationChainId: .base,
                sourceTokenSymbol: "USDC", sourceTokenAddress: "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
                sourceAmountDecimal: "25", destinationTokenSymbol: "USDC",
                freshEphemeralAddress: "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
                destinationDepositAddress: destinationDepositAddress, addressIndex: 0,
                isolatedTorCircuitId: "cloak-ai-golden-01",
                routeSummary: "Shielded USDC -> Across -> fresh one-time USDC ephemeral address (index #0)",
                estimatedAiCreditsUsd: "24.875", minReceivedDecimal: "24.750625", feeDecimal: "0.125",
                chainlinkReferenceRateDecimal: "1",
                chainlinkOracle: ChainlinkOracleReference(
                    feedAddress: "0x8fFfFfd4AfB6115b954Bd326cbe7B4BA576818f6", pairLabel: "USDC/USD",
                    referenceRateDecimal: "1", updatedAtUnix: fixedNow - 30, heartbeatSeconds: 3_600,
                    roundId: "18446744073709561299"),
                expiresAtUnix: fixedNow + 180, privacyGuarantees: [], residualRisks: [])
        }
        let baseline = makeQuote(destinationDepositAddress: nil)
        #expect(baseline.computeCanonicalSha256() == "0ec9b700b762be7a3e780dac85084b9d1575c2bcc26c16182a4c19c2c7c1fe5e")
        let escrow = "0x000000000000000000000000000000000000a101", mainEOA = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"
        let twoHop = makeQuote(destinationDepositAddress: escrow)
        #expect(twoHop.computeCanonicalSha256() != baseline.computeCanonicalSha256())
        let req = PrivateAIFundingQuoteRequest(
            target: .veniceBaseUsdc, sourceChainId: .ethereum, sourceTokenSymbol: "USDC",
            sourceTokenAddress: "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48", sourceAmountDecimal: "25",
            maxSlippageBps: 50, requireIsolatedTorCircuit: true, destinationDepositAddress: escrow)
        #expect(PrivateAIFundingVerifier.verify(quote: twoHop, against: req, securityProfile: .privateCloud, knownPublicEOAs: [mainEOA], nowUnix: fixedNow).isApproved)
        // Destination equal to main public EOA MUST fail closed!
        let linked = makeQuote(destinationDepositAddress: mainEOA)
        #expect(!PrivateAIFundingVerifier.verify(quote: linked, against: req, securityProfile: .privateCloud, knownPublicEOAs: [mainEOA], nowUnix: fixedNow).isApproved)
    }
    @Test("Live Rust cloak-wallet subprocess hardwareDevices RPC decodes cleanly in Swift")
    func liveRustHardwareDevicesRoundTrip() throws {
        guard let binary = locateCompiledWalletBinary() else { return }
        let proc = Process()
        proc.executableURL = binary
        let stdinPipe = Pipe()
        let stdoutPipe = Pipe()
        proc.standardInput = stdinPipe
        proc.standardOutput = stdoutPipe
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        try stdinPipe.fileHandleForWriting.write(contentsOf: Data("{\"op\":\"hardwareDevices\",\"accountIndex\":0}\n".utf8))
        try stdinPipe.fileHandleForWriting.close()
        proc.waitUntilExit()
        #expect(proc.terminationStatus == 0)
        let rawOut = stdoutPipe.fileHandleForReading.readDataToEndOfFile()
        let line = try #require(String(decoding: rawOut, as: UTF8.self).split(separator: "\n").first)
        let obj = try #require(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        let okData = try JSONSerialization.data(withJSONObject: try #require(obj["ok"]))
        let resp = try HardwareDevicesResponse.decodeRPC(okData)
        #expect(resp.usbOnly == true)
        #expect(resp.bluetoothBlocked == true)
        #expect(resp.custodyModel == ShieldedHardwareDisclosure.custodyModel)
        #expect(resp.challengeMessage == ShieldedHardwareDisclosure.challengeMessage(accountIndex: 0))
        #expect(resp.minimumVersions.ledgerEthereumApp == ShieldedHardwarePolicy.minLedgerEthereumApp.description)
    }
}
