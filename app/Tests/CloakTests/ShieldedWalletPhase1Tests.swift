import CloakChat
import Darwin
import Foundation
import Testing
@Suite("Shielded Wallet Phase 1 — Tor Tunnel, Clipboard, EIP-55 & Transport Policy")
struct ShieldedWalletPhase1Tests {
    @Test("SecurityProfile transport matrix enforces offline Local only, Tor-locked Anon only, and Tor-default All modes")
    func securityProfileTransportPolicyTruthTable() {
        #expect(ShieldedWalletTransportPolicy.decide(profile: .localOnly, allowDirectWithoutTor: false) == .offline)
        #expect(ShieldedWalletTransportPolicy.decide(profile: .localOnly, allowDirectWithoutTor: true) == .offline)
        #expect(ShieldedWalletTransportPolicy.decide(profile: .anonCloud, allowDirectWithoutTor: false) == .torRequired)
        #expect(ShieldedWalletTransportPolicy.decide(profile: .anonCloud, allowDirectWithoutTor: true) == .torRequired)
        #expect(ShieldedWalletTransportPolicy.decide(profile: .privateCloud, allowDirectWithoutTor: false) == .torRequired)
        #expect(ShieldedWalletTransportPolicy.decide(profile: .privateCloud, allowDirectWithoutTor: true) == .directClearnetOptIn)
    }
    @Test("Pure-Swift Keccak-256 EIP-55 accepts official vectors and rejects single-char mixed-case typos")
    func eip55OfficialVectorsAndStrictMixedCaseRejection() {
        let validVectors = [
            "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed", "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
            "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB", "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
            "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
        ]
        for addr in validVectors {
            #expect(ShieldedEIP55.validate(addr) == .valid(checksummed: addr))
            #expect(ShieldedEIP55.validate(addr.lowercased()) == .valid(checksummed: addr))
            #expect(ShieldedEIP55.validate("0x" + addr.dropFirst(2).uppercased()) == .valid(checksummed: addr))
        }
        let typo = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAEd"
        #expect(ShieldedEIP55.validate(typo) == .invalidChecksum(expected: "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"))
        #expect(ShieldedEIP55.validate("0x12345") == .invalidFormat)
        #expect(ShieldedEIP55.validate("5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed") == .invalidFormat)
        #expect(ShieldedEIP55.validate("0xzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz") == .invalidFormat)
    }
    @Test("CONNECT parser enforces port 443 and extracts Proxy-Authorization circuit tags")
    func connectHeaderParserRejectsNon443AndExtractsCircuitTag() {
        let auth = Data("broadcast:7".utf8).base64EncodedString()
        let okHead = Data("CONNECT ethereum-rpc.publicnode.com:443 HTTP/1.1\r\nHost: ethereum-rpc.publicnode.com:443\r\nProxy-Authorization: Basic \(auth)\r\n".utf8)
        let parsed = ShieldedWalletTunnel.parseConnect(in: okHead)
        #expect(parsed?.host == "ethereum-rpc.publicnode.com"); #expect(parsed?.port == 443); #expect(parsed?.circuitTag == "broadcast:7")
        #expect(ShieldedWalletTunnel.parseConnect(in: Data("CONNECT ethereum-rpc.publicnode.com:80 HTTP/1.1\r\n".utf8)) == nil)
        #expect(ShieldedWalletTunnel.parseConnect(in: Data("GET / HTTP/1.1\r\n".utf8)) == nil)
    }
    @Test("Tor tunnel sends RFC 1928+1929 IsolateSOCKSAuth with unique per-op creds, ATYP=0x03 remote DNS, and relays bytes")
    func torTunnelPerformsSocks5IsolateAuthRemoteDNSAndRelaysBytes() async throws {
        let mock = try TestUnixSocks5Server(mode: .echo); defer { mock.stop() }
        let tunnel = try await ShieldedWalletTunnel.start(allowing: ["ethereum-rpc.publicnode.com"], transport: .tor(socketPath: mock.socketPath)); defer { tunnel.stop() }
        let auth1 = Data("sync:1".utf8).base64EncodedString()
        let resp1 = try testSendLoopbackConnect(port: tunnel.port, request: "CONNECT ethereum-rpc.publicnode.com:443 HTTP/1.1\r\nProxy-Authorization: Basic \(auth1)\r\n\r\n", payload: "ping-1")
        #expect(resp1.header.contains("200 Connection established")); #expect(resp1.body == "echo:ping-1")
        let auth2 = Data("broadcast:2".utf8).base64EncodedString()
        let resp2 = try testSendLoopbackConnect(port: tunnel.port, request: "CONNECT ethereum-rpc.publicnode.com:443 HTTP/1.1\r\nProxy-Authorization: Basic \(auth2)\r\n\r\n", payload: "ping-2")
        #expect(resp2.header.contains("200 Connection established")); #expect(resp2.body == "echo:ping-2")
        let records = mock.snapshotRecords(); #expect(records.count == 2)
        for rec in records {
            #expect(rec.greeting == [0x05, 0x01, 0x02]); #expect(rec.atyp == 0x03)
            #expect(rec.host == "ethereum-rpc.publicnode.com"); #expect(rec.port == 443)
        }
        #expect(records[0].username.contains("sync:1")); #expect(records[1].username.contains("broadcast:2"))
        #expect(records[0].username != records[1].username); #expect(records[0].password != records[1].password)
    }
    @Test("Tor tunnel rejects non-allowlisted host with 403 Forbidden without dialing Tor")
    func torTunnelBlocksNonAllowlistedHostWith403WithoutTouchingTor() async throws {
        let mock = try TestUnixSocks5Server(mode: .echo); defer { mock.stop() }
        let tunnel = try await ShieldedWalletTunnel.start(allowing: ["ethereum-rpc.publicnode.com"], transport: .tor(socketPath: mock.socketPath)); defer { tunnel.stop() }
        let resp = try testSendLoopbackConnect(port: tunnel.port, request: "CONNECT evil.example.com:443 HTTP/1.1\r\n\r\n").header
        #expect(resp.contains("403 Forbidden")); #expect(mock.snapshotRecords().isEmpty)
    }
    @Test("Tor tunnel fails closed with 502 Bad Gateway when Tor socket is missing or rejects auth — zero clearnet fallback")
    func torTunnelFailsClosedWith502WhenTorUnavailable() async throws {
        let missingPath = "/tmp/cloak-sw-missing-tor-\(UUID().uuidString).sock"
        let tunnelMissing = try await ShieldedWalletTunnel.start(allowing: ["ethereum-rpc.publicnode.com"], transport: .tor(socketPath: missingPath)); defer { tunnelMissing.stop() }
        #expect(try testSendLoopbackConnect(port: tunnelMissing.port, request: "CONNECT ethereum-rpc.publicnode.com:443 HTTP/1.1\r\n\r\n").header.contains("502 Bad Gateway"))
        let brokenTor = try TestUnixSocks5Server(mode: .rejectAuth); defer { brokenTor.stop() }
        let tunnelBroken = try await ShieldedWalletTunnel.start(allowing: ["ethereum-rpc.publicnode.com"], transport: .tor(socketPath: brokenTor.socketPath)); defer { tunnelBroken.stop() }
        #expect(try testSendLoopbackConnect(port: tunnelBroken.port, request: "CONNECT ethereum-rpc.publicnode.com:443 HTTP/1.1\r\n\r\n").header.contains("502 Bad Gateway"))
    }
    @Test("Clipboard auto-clears secrets after delay, preserves unrelated user copies, and wipes immediately on lock")
    @MainActor
    func clipboardAutoClearAndChangeCountSafety() async throws {
        let backing = MockPasteboardBacking()
        let clipboard = ShieldedWalletClipboard(backing: backing, clearDelay: .milliseconds(80), observeSleep: false)
        clipboard.copy("abandon ability able about above absent absorb abstract absurd abuse access accident", sensitive: true)
        #expect(backing.lastConcealed == true); #expect(backing.currentText != nil)
        let deadline = ContinuousClock.now + .seconds(15)
        while backing.currentText != nil, ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(20)) }
        #expect(backing.currentText == nil); #expect(backing.clearCalls == 1)
        clipboard.copy("0zk1qtestaddress", sensitive: false); #expect(backing.lastConcealed == false)
        backing.simulateExternalUserCopy("user-unrelated-clipboard")
        try await Task.sleep(for: .milliseconds(250))
        #expect(backing.currentText == "user-unrelated-clipboard"); #expect(backing.clearCalls == 1)
        clipboard.copy("secret-phrase", sensitive: true); #expect(backing.currentText == "secret-phrase")
        clipboard.clearNowIfOwned(); #expect(backing.currentText == nil); #expect(backing.clearCalls == 2)
    }
}
@MainActor
private final class MockPasteboardBacking: ShieldedPasteboardBacking {
    private(set) var changeCount = 0; private(set) var currentText: String?; private(set) var lastConcealed = false; private(set) var clearCalls = 0
    func write(_ text: String, concealed: Bool) -> Int { changeCount += 1; currentText = text; lastConcealed = concealed; return changeCount }
    func simulateExternalUserCopy(_ text: String) { changeCount += 1; currentText = text }
    func clear() { changeCount += 1; currentText = nil; clearCalls += 1 }
}
