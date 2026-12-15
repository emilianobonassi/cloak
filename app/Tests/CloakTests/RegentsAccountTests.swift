@testable import CloakChat
import CryptoKit
import Darwin
import Foundation
import Testing
private final class InMemoryRegentsStorage: RegentsAccountSessionStorage, @unchecked Sendable {
    private let lock = NSLock()
    private var stored: SealedRegentsAccountSession?
    func load() throws(RegentsAccountError) -> SealedRegentsAccountSession? {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }
    func save(_ session: SealedRegentsAccountSession) throws(RegentsAccountError) {
        lock.lock()
        stored = session
        lock.unlock()
    }
    func clear() throws(RegentsAccountError) {
        lock.lock()
        stored = nil
        lock.unlock()
    }
}
private actor MockRegentsTransport: RegentsAccountTransport {
    var requestCount = 0
    var approved = false
    var consumed = false
    var lastChallenge: String?
    var lastPubKey: String?
    var revoked = false
    var overrideQRUrl: String?
    var pollHTTPStatusOverride: Int?
    var onSummary: (@Sendable () -> Void)?
    var oversizedDirectory = false
    var largePackageBytes: Int?
    func setApproved(_ value: Bool) { approved = value }
    func configure(qrUrl: String? = nil, pollStatus: Int? = nil, onSummary: (@Sendable () -> Void)? = nil) {
        overrideQRUrl = qrUrl; pollHTTPStatusOverride = pollStatus; self.onSummary = onSummary
    }
    func configureLimits(oversizedDirectory: Bool = false, largePackageBytes: Int? = nil) {
        self.oversizedDirectory = oversizedDirectory
        self.largePackageBytes = largePackageBytes
    }
    func send(_ request: URLRequest) async throws(RegentsAccountError) -> RegentsHTTPResponse {
        requestCount += 1
        let path = request.url?.path ?? ""
        if path.hasSuffix("/device-link/start") {
            let json = (try? JSONSerialization.jsonObject(with: request.httpBody ?? Data())) as? [String: Any]
            lastChallenge = json?["pkceChallengeS256"] as? String
            lastPubKey = json?["deviceSigningPubKeyB64Url"] as? String
            let payload: [String: Any] = [
                "linkId": "lnk_swift_001",
                "shortCode": "RGT-9021",
                "qrUrl": overrideQRUrl ?? "https://regents.sh/link?id=lnk_swift_001&c=RGT-9021",
                "pollIntervalSeconds": 1,
                "expiresAtUnix": 2_000_000_300,
            ]
            return RegentsHTTPResponse(
                statusCode: 201,
                body: try! JSONSerialization.data(withJSONObject: payload)
            )
        }
        if path.hasSuffix("/device-link/poll") {
            let json = (try? JSONSerialization.jsonObject(with: request.httpBody ?? Data())) as? [String: Any]
            let linkId = json?["linkId"] as? String ?? ""
            let verifier = json?["pkceVerifier"] as? String ?? ""
            let sig = json?["deviceSignatureB64Url"] as? String ?? ""
            let pkceOK = RegentsAccountCrypto.pkceS256Challenge(for: verifier) == lastChallenge
            let sigOK = RegentsAccountCrypto.verifyPollSignature(
                publicKeyB64Url: lastPubKey ?? "",
                linkId: linkId,
                pkceVerifier: verifier,
                signatureB64Url: sig
            )
            guard pkceOK, sigOK else {
                return RegentsHTTPResponse(statusCode: 403, body: Data("{\"status\":\"denied\"}".utf8))
            }
            if consumed {
                return RegentsHTTPResponse(statusCode: 403, body: Data("{\"status\":\"consumed\"}".utf8))
            }
            if !approved {
                return RegentsHTTPResponse(
                    statusCode: 200,
                    body: Data("{\"status\":\"pending\",\"expiresAtUnix\":2000000300}".utf8)
                )
            }
            consumed = true
            let body = """
            {
              "status": "approved",
              "deviceId": "dev_mac_swift",
              "deviceSessionToken": "clkdev_swift_tok",
              "sessionExpiresAtUnix": 2000086400,
              "account": {
                "privyUserId": "did:privy:swift001",
                "handle": "cloak.regents",
                "displayName": "Cloak Mac",
                "linkedWallets": [
                  {
                    "chainType": "ethereum",
                    "address": "0x2222222222222222222222222222222222222222",
                    "walletClientType": "privy",
                    "readOnly": false
                  }
                ],
                "linkedDevices": [
                  {
                    "deviceId": "dev_ios_swift",
                    "platform": "ios",
                    "label": "iPhone",
                    "boxPubKeyB64Url": "mockIosPubKey",
                    "lastSeenAtUnix": 2000000100
                  }
                ]
              }
            }
            """
            return RegentsHTTPResponse(statusCode: pollHTTPStatusOverride ?? 200, body: Data(body.utf8))
        }
        if path.hasSuffix("/account/summary") {
            onSummary?()
            return RegentsHTTPResponse(statusCode: 200, body: Data(#"{"privyUserId":"did:privy:swift001","handle":"cloak.regents","linkedWallets":[],"linkedDevices":[]}"#.utf8))
        }
        if path.hasSuffix("/device-link/revoke") {
            revoked = true
            return RegentsHTTPResponse(statusCode: 200, body: Data("{\"revoked\":true}".utf8))
        }
        if path.hasSuffix("/cloak/presence") {
            return RegentsHTTPResponse(statusCode: 200, body: Data("{\"ok\":true}".utf8))
        }
        if path.hasSuffix("/cloak/directory") {
            if oversizedDirectory {
                return RegentsHTTPResponse(statusCode: 200, body: Data(repeating: 0x20, count: 2 * 1024 * 1024 + 1))
            }
            return RegentsHTTPResponse(statusCode: 200, body: Data(#"{"privyUserId":"did:privy:swift001","desktopActiveAtKeyboard":true,"cloakDesktops":[{"deviceId":"dev_mac_swift","platform":"macos","label":"MacBook Pro","boxPubKeyB64Url":"mockBox","tailscaleOrigin":"https://mbp.tailnet.ts.net:8443","fingerprint":"0123456789abcdef","activeAtKeyboard":true,"lastSeenAtUnix":2000000100}],"cloudSprites":[{"id":7,"spriteName":"dev-sprite","url":"https://dev.sprites.dev","status":"stopped","observedAt":"2026-12-09T14:00:00Z","wakeOnOpenOnly":true}],"siwaAgents":[{"id":"agt_1","name":"Hermes","harness":"hermes","wallet":"0x2222222222222222222222222222222222222222","lastContactAt":null}]}"#.utf8))
        }
        if path.hasSuffix("/cloak/inbox") {
            let item = #"{"id":"inb_1","kind":"cloak_approval","approvalKind":"secret_tripwire","machineId":"dev_mac_swift","machineName":"MacBook Pro","title":"Secret blocked","summary":"API key detected","status":"pending","pushSuppressedReason":"desktop_keyboard_active","createdAt":"2026-12-09T14:00:00Z"}"#
            if request.httpMethod == "POST" {
                return RegentsHTTPResponse(statusCode: 201, body: Data("{\"item\":\(item),\"suppressMobilePush\":true}".utf8))
            }
            return RegentsHTTPResponse(statusCode: 200, body: Data("{\"desktopActiveAtKeyboard\":true,\"items\":[\(item)]}".utf8))
        }
        if path.hasSuffix("/account/techtree/orders") {
            let payload = Data("swift-mock-base-x402-package".utf8)
            let sha = SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
            let json = #"{"orders":[{"id":"11111111-1111-4111-8111-111111111111","title":"Base x402 Skill Uplift","lane":"skills","offer":"skills-pilot-x402-v1","state":"delivered","active":false,"payment_rail":"base_x402","payer_wallet":"0x2222222222222222222222222222222222222222","preferred_model":"gemini-4-neon","stage":"Delivered","progress_percent":100,"verdict":"improved","package_ready":true,"package_filename":"base-x402-skill.tar.gz","package_sha256":"\#(sha)"}]}"#
            return RegentsHTTPResponse(statusCode: 200, body: Data(json.utf8))
        }
        if path.hasSuffix("/account/techtree/orders/11111111-1111-4111-8111-111111111111/package") {
            let payload = Data("swift-mock-base-x402-package".utf8)
            let sha = SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
            return RegentsHTTPResponse(
                statusCode: 200,
                body: payload,
                headers: ["x-package-sha256": sha, "content-disposition": "attachment; filename=\"base-x402-skill.tar.gz\""]
            )
        }
        if path.hasSuffix("/account/techtree/orders/22222222-2222-4222-8222-222222222222/package") {
            return RegentsHTTPResponse(
                statusCode: 200,
                body: Data("tampered-swift-package".utf8),
                headers: ["x-package-sha256": String(repeating: "0", count: 64)]
            )
        }
        if path.hasSuffix("/account/techtree/orders/33333333-3333-4333-8333-333333333333/package") {
            return RegentsHTTPResponse(statusCode: 200, body: Data("missing-header-swift-package".utf8))
        }
        if path.hasSuffix("/account/techtree/orders/44444444-4444-4444-8444-444444444444/package") {
            return RegentsHTTPResponse(
                statusCode: 200,
                body: Data("malformed-header-swift-package".utf8),
                headers: ["x-package-sha256": "not-64-hex-chars"]
            )
        }
        if path.hasSuffix("/account/techtree/orders/55555555-5555-4555-8555-555555555555/package") {
            let payload = Data(repeating: 0x41, count: largePackageBytes ?? (3 * 1024 * 1024))
            let sha = SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
            return RegentsHTTPResponse(
                statusCode: 200,
                body: payload,
                headers: ["x-package-sha256": sha]
            )
        }
        return RegentsHTTPResponse(statusCode: 404, body: Data("{}".utf8))
    }
}
@Suite("Optional Regents Account (Privy QR/PKCE) — SecurityProfile, Crypto & Isolation")
struct RegentsAccountTests {
    @Test("Blocks all network calls under Local only and Anon only")
    func blocksRestrictedProfilesWithZeroNetwork() async throws {
        let storage = InMemoryRegentsStorage()
        let transport = MockRegentsTransport()
        let client = try RegentsAccountClient(storage: storage, transport: transport, nowUnix: { 2_000_000_000 })
        for restricted in [SecurityProfile.localOnly, SecurityProfile.anonCloud] {
            do {
                _ = try await client.startDeviceLink(
                    profile: restricted,
                    deviceLabel: "Mac",
                    cloakVersion: "0.7.3"
                )
                Issue.record("Expected profileBlocked for \(restricted)")
            } catch RegentsAccountError.profileBlocked {
                // Expected fail-closed behavior.
            }
        }
        #expect(await transport.requestCount == 0)
    }
    @Test("Enforces PKCE S256, Ed25519 signature, read-only Privy wallet, single-use replay, and offline disconnect")
    func fullLifecycleAndCustodyInvariants() async throws {
        let storage = InMemoryRegentsStorage()
        let transport = MockRegentsTransport()
        let client = try RegentsAccountClient(storage: storage, transport: transport, nowUnix: { 2_000_000_000 })
        let pending = try await client.startDeviceLink(
            profile: .privateCloud,
            deviceLabel: "MacBook Pro",
            cloakVersion: "0.7.3"
        )
        #expect(pending.shortCode == "RGT-9021")
        #expect(pending.qrUrl.scheme == "https")
        let before = try await client.pollDeviceLink(profile: .privateCloud, pending: pending)
        #expect(before == .pending(expiresAtUnix: 2_000_000_300))
        await transport.setApproved(true)
        let after = try await client.pollDeviceLink(profile: .privateCloud, pending: pending)
        guard case .approved(let deviceId, let account) = after else {
            Issue.record("Expected approved status, got \(after)")
            return
        }
        #expect(deviceId == "dev_mac_swift")
        #expect(account.privyUserId == "did:privy:swift001")
        #expect(account.linkedWallets.count == 1)
        #expect(account.linkedWallets[0].readOnly == true)
        #expect(account.linkedDevices.first?.platform == "ios")
        // Single-use replay blocked!
        let replay = try await client.pollDeviceLink(profile: .privateCloud, pending: pending)
        #expect(replay == .consumed)
        // Switching to Local only suspends account without deleting user's choice until disconnect.
        let suspended = try client.status(in: .localOnly)
        #expect(suspended.connected)
        #expect(suspended.suspendedByProfile)
        // Disconnect under Local only wipes local Keychain immediately with zero outbound calls.
        let reqsBefore = await transport.requestCount
        let remoteRevoked = try await client.disconnect(profile: .localOnly)
        #expect(!remoteRevoked)
        #expect(await transport.requestCount == reqsBefore)
        #expect(try !client.status(in: .privateCloud).connected)
    }
    @Test("Rejects non-HTTPS remote Regents API base URLs")
    func rejectsPlainHTTP() {
        #expect(throws: RegentsAccountError.httpsRequired) {
            _ = try RegentsAccountClient(apiBase: URL(string: "http://regents.sh")!)
        }
    }
    @Test("Presence, directory, and inbox obey PrivateCloud-only gate and https://*.ts.net validation")
    func presenceDirectoryInboxAndTailscaleGate() async throws {
        let storage = InMemoryRegentsStorage(), transport = MockRegentsTransport()
        let client = try RegentsAccountClient(storage: storage, transport: transport, nowUnix: { 2_000_000_000 })
        do {
            _ = try await client.startDeviceLink(profile: .privateCloud, deviceLabel: "Mac", cloakVersion: "0.7.3", tailscaleOrigin: "https://evil.example.com")
            Issue.record("Expected invalidEndpoint for non-ts.net tailscaleOrigin")
        } catch RegentsAccountError.invalidEndpoint {}
        let pending = try await client.startDeviceLink(profile: .privateCloud, deviceLabel: "Mac", cloakVersion: "0.7.3", tailscaleOrigin: "https://mbp.tailnet.ts.net:8443", fingerprint: "0123456789abcdef")
        await transport.setApproved(true)
        _ = try await client.pollDeviceLink(profile: .privateCloud, pending: pending)
        let reqsBeforeRestricted = await transport.requestCount
        for restricted in [SecurityProfile.localOnly, .anonCloud] {
            do { try await client.reportPresence(profile: restricted, activeAtKeyboard: true, idleSeconds: 2); Issue.record("Expected profileBlocked") } catch RegentsAccountError.profileBlocked {}
            do { _ = try await client.fetchDirectory(profile: restricted); Issue.record("Expected profileBlocked") } catch RegentsAccountError.profileBlocked {}
            do { _ = try await client.fetchInbox(profile: restricted); Issue.record("Expected profileBlocked") } catch RegentsAccountError.profileBlocked {}
            do { _ = try await client.postInboxApproval(profile: restricted, request: .init(approvalKind: "secret_tripwire", title: "T", summary: "S")); Issue.record("Expected profileBlocked") } catch RegentsAccountError.profileBlocked {}
        }
        #expect(await transport.requestCount == reqsBeforeRestricted)
        try await client.reportPresence(profile: .privateCloud, activeAtKeyboard: true, idleSeconds: 5, tailscaleOrigin: "https://mbp.tailnet.ts.net:8443", fingerprint: "0123456789abcdef")
        let dir = try await client.fetchDirectory(profile: .privateCloud)
        #expect(dir.desktopActiveAtKeyboard && dir.cloakDesktops.first?.activeAtKeyboard == true && dir.cloakDesktops.first?.tailscaleOrigin == "https://mbp.tailnet.ts.net:8443" && dir.cloudSprites.first?.id == "7" && dir.siwaAgents.count == 1)
        let posted = try await client.postInboxApproval(profile: .privateCloud, request: .init(approvalKind: "secret_tripwire", machineId: "dev_mac_swift", machineName: "MacBook Pro", title: "Secret blocked", summary: "API key detected"))
        #expect(posted.suppressMobilePush && posted.item.id == "inb_1" && posted.item.kind == "cloak_approval" && posted.item.approvalKind == "secret_tripwire")
        let inbox = try await client.fetchInbox(profile: .privateCloud)
        #expect(inbox.desktopActiveAtKeyboard && inbox.items.count == 1)
    }

    @Test("Rejects cross-origin phishing qrUrl, non-2xx approved polls, expired sessions, and disconnect resurrection")
    func adversarialSecurityInvariants() async throws {
        let storage = InMemoryRegentsStorage(), transport = MockRegentsTransport()
        let client = try RegentsAccountClient(storage: storage, transport: transport, nowUnix: { 2_000_000_000 })
        // 1. Cross-origin phishing qrUrl rejected fail-closed.
        await transport.configure(qrUrl: "https://evil.example/phish?id=1")
        do { _ = try await client.startDeviceLink(profile: .privateCloud, deviceLabel: "Mac", cloakVersion: "0.9.0"); Issue.record("Expected invalidEndpoint") } catch RegentsAccountError.invalidEndpoint {}

        // 2. Non-2xx HTTP 403 carrying status="approved" must never save a session.
        await transport.configure(qrUrl: nil, pollStatus: 403)
        await transport.setApproved(true)
        let pending = try await client.startDeviceLink(profile: .privateCloud, deviceLabel: "Mac", cloakVersion: "0.9.0")
        #expect(!pending.debugDescription.contains("signingPrivateKeyRaw: Data") && pending.debugDescription.contains("<redacted>"))
        do { _ = try await client.pollDeviceLink(profile: .privateCloud, pending: pending); Issue.record("Expected protocolError") } catch RegentsAccountError.protocolError {}
        #expect(try storage.load() == nil)

        // 3. Expired session reports disconnected in status() and makes 0 network calls on authenticated endpoints.
        func makeSession(id: String, token: String, expiresAt: Int64) throws -> SealedRegentsAccountSession {
            let raw = #"{"version":1,"deviceId":"\#(id)","deviceSessionToken":"\#(token)","sessionExpiresAtUnix":\#(expiresAt),"deviceSigningPubKeyB64Url":"pub","deviceBoxPubKeyB64Url":"box","account":{"privyUserId":"did:privy:\#(id)","linkedWallets":[],"linkedDevices":[]}}"#
            return try JSONDecoder().decode(SealedRegentsAccountSession.self, from: Data(raw.utf8))
        }
        let expired = try makeSession(id: "dev_exp", token: "clkdev_secret_tok", expiresAt: 1_999_999_999)
        #expect(!expired.debugDescription.contains("clkdev_secret_tok") && expired.debugDescription.contains("<redacted>"))
        try storage.save(expired)
        let st = try client.status(in: .privateCloud)
        #expect(!st.connected && st.profileNotice?.contains("expired") == true)
        let reqsBefore = await transport.requestCount
        do { _ = try await client.fetchDirectory(profile: .privateCloud); Issue.record("Expected challengeExpired") } catch RegentsAccountError.challengeExpired {}
        #expect(await transport.requestCount == reqsBefore)
        #expect(try storage.load() == nil)

        // 4. Concurrent disconnect during refreshSummary must NOT resurrect deleted session.
        try storage.save(try makeSession(id: "dev_live", token: "clkdev_live_tok", expiresAt: 2_000_086_400))
        await transport.configure(onSummary: { try? storage.clear() })
        do { _ = try await client.refreshSummary(profile: .privateCloud); Issue.record("Expected challengeRejected") } catch RegentsAccountError.challengeRejected {}
        #expect(try storage.load() == nil)
    }

    @Test("Lists Techtree uplift orders and downloads SHA-256 verified .tar.gz packages on macOS")
    func techtreeOrdersAndVerifiedPackageDownload() async throws {
        let storage = InMemoryRegentsStorage(), transport = MockRegentsTransport()
        let client = try RegentsAccountClient(storage: storage, transport: transport, nowUnix: { 2_000_000_000 })
        let pending = try await client.startDeviceLink(profile: .privateCloud, deviceLabel: "MacBook Pro", cloakVersion: "0.11.1")
        await transport.setApproved(true)
        _ = try await client.pollDeviceLink(profile: .privateCloud, pending: pending)

        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-techtree-dl-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let reqsBefore = await transport.requestCount
        for restricted in [SecurityProfile.localOnly, .anonCloud] {
            do { _ = try await client.fetchTechtreeOrders(profile: restricted); Issue.record("Expected profileBlocked") } catch RegentsAccountError.profileBlocked {}
            do {
                _ = try await client.downloadTechtreeOrderPackage(
                    profile: restricted,
                    orderId: "11111111-1111-4111-8111-111111111111",
                    destinationDirectory: tmpDir
                )
                Issue.record("Expected profileBlocked")
            } catch RegentsAccountError.profileBlocked {}
        }
        #expect(await transport.requestCount == reqsBefore)

        let orders = try await client.fetchTechtreeOrders(profile: .privateCloud)
        #expect(orders.count == 1)
        #expect(orders[0].paymentRail == "base_x402")
        #expect(orders[0].packageReady == true)

        let downloaded = try await client.downloadTechtreeOrderPackage(
            profile: .privateCloud,
            orderId: orders[0].id,
            expectedSha256: orders[0].packageSha256,
            preferredFilename: orders[0].packageFilename,
            destinationDirectory: tmpDir
        )
        #expect(downloaded.sha256 == orders[0].packageSha256)
        #expect(try Data(contentsOf: downloaded.savedURL) == Data("swift-mock-base-x402-package".utf8))

        let badDir = tmpDir.appendingPathComponent("bad", isDirectory: true)
        do {
            _ = try await client.downloadTechtreeOrderPackage(
                profile: .privateCloud,
                orderId: "22222222-2222-4222-8222-222222222222",
                destinationDirectory: badDir
            )
            Issue.record("Expected SHA-256 mismatch error")
        } catch RegentsAccountError.protocolError {}
        #expect(!FileManager.default.fileExists(atPath: badDir.path))

        // Missing or malformed X-Package-SHA256 must be rejected (even with expectedSha256 == nil) with zero files written.
        for badOrderId in [
            "33333333-3333-4333-8333-333333333333",
            "44444444-4444-4444-8444-444444444444",
        ] {
            do {
                _ = try await client.downloadTechtreeOrderPackage(
                    profile: .privateCloud,
                    orderId: badOrderId,
                    expectedSha256: nil,
                    destinationDirectory: badDir
                )
                Issue.record("Expected protocolError for missing/malformed X-Package-SHA256 on \(badOrderId)")
            } catch RegentsAccountError.protocolError {}
            #expect(!FileManager.default.fileExists(atPath: badDir.path))
        }

        // Malformed or mismatched expectedSha256 must also reject with zero files written.
        for badExpected in ["", "not-hex", String(repeating: "f", count: 64)] {
            do {
                _ = try await client.downloadTechtreeOrderPackage(
                    profile: .privateCloud,
                    orderId: orders[0].id,
                    expectedSha256: badExpected,
                    destinationDirectory: badDir
                )
                Issue.record("Expected protocolError for bad expectedSha256 \(badExpected)")
            } catch RegentsAccountError.protocolError {}
            #expect(!FileManager.default.fileExists(atPath: badDir.path))
        }

        // Dangling symlinks must be treated as occupied (never clobbered), and saved packages use 0o600 permissions.
        let symDir = tmpDir.appendingPathComponent("sym", isDirectory: true)
        try FileManager.default.createDirectory(at: symDir, withIntermediateDirectories: true)
        let danglingTarget = symDir.appendingPathComponent("nonexistent-victim")
        let occupiedLink = symDir.appendingPathComponent("base-x402-skill.tar.gz")
        try FileManager.default.createSymbolicLink(at: occupiedLink, withDestinationURL: danglingTarget)
        #expect(RegentsAccountClient.nonCollidingURL(in: symDir, filename: "base-x402-skill.tar.gz").lastPathComponent == "base-x402-skill-2.tar.gz")

        let symSaved = try await client.downloadTechtreeOrderPackage(
            profile: .privateCloud,
            orderId: orders[0].id,
            expectedSha256: orders[0].packageSha256,
            preferredFilename: "base-x402-skill.tar.gz",
            destinationDirectory: symDir
        )
        #expect(symSaved.filename == "base-x402-skill-2.tar.gz")
        var linkStat = stat()
        #expect(lstat(occupiedLink.path, &linkStat) == 0 && (linkStat.st_mode & S_IFMT) == S_IFLNK)
        #expect(!FileManager.default.fileExists(atPath: danglingTarget.path))
        var fileStat = stat()
        #expect(lstat(symSaved.savedURL.path, &fileStat) == 0 && (fileStat.st_mode & 0o777) == 0o600)
        let symDirEntries = try FileManager.default.contentsOfDirectory(atPath: symDir.path)
        #expect(symDirEntries.allSatisfy { !$0.hasSuffix(".tmp") })
    }

    @Test("Preserves 2 MiB JSON response cap while allowing up to 32 MiB for Techtree package downloads")
    func enforcesSeparateJSONAndPackageResponseLimits() async throws {
        #expect(NoRedirectRegentsTransport.defaultMaxResponseBytes == 2 * 1024 * 1024)
        #expect(RegentsAccountLimits.maxJSONResponseBytes == 2 * 1024 * 1024)
        #expect(RegentsAccountLimits.maxTechtreePackageBytes == 32 * 1024 * 1024)

        let storage = InMemoryRegentsStorage(), transport = MockRegentsTransport()
        let client = try RegentsAccountClient(storage: storage, transport: transport, nowUnix: { 2_000_000_000 })
        let pending = try await client.startDeviceLink(profile: .privateCloud, deviceLabel: "MacBook Pro", cloakVersion: "0.11.1")
        await transport.setApproved(true)
        _ = try await client.pollDeviceLink(profile: .privateCloud, pending: pending)

        // JSON API endpoint exceeding 2 MiB must be rejected.
        await transport.configureLimits(oversizedDirectory: true)
        do {
            _ = try await client.fetchDirectory(profile: .privateCloud)
            Issue.record("Expected protocolError when JSON response exceeds 2 MiB")
        } catch RegentsAccountError.protocolError {}

        // Techtree package download > 2 MiB (e.g. 3 MiB) must succeed within the 32 MiB package cap.
        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-techtree-cap-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }
        await transport.configureLimits(oversizedDirectory: false, largePackageBytes: 3 * 1024 * 1024)
        let saved = try await client.downloadTechtreeOrderPackage(
            profile: .privateCloud,
            orderId: "55555555-5555-4555-8555-555555555555",
            destinationDirectory: tmpDir
        )
        #expect(saved.sizeBytes == 3 * 1024 * 1024)

        // Techtree package download exceeding 32 MiB must be rejected without writing to disk.
        let overDir = tmpDir.appendingPathComponent("over", isDirectory: true)
        await transport.configureLimits(oversizedDirectory: false, largePackageBytes: 32 * 1024 * 1024 + 1)
        do {
            _ = try await client.downloadTechtreeOrderPackage(
                profile: .privateCloud,
                orderId: "55555555-5555-4555-8555-555555555555",
                destinationDirectory: overDir
            )
            Issue.record("Expected protocolError when package exceeds 32 MiB")
        } catch RegentsAccountError.protocolError {}
        #expect(!FileManager.default.fileExists(atPath: overDir.path))
    }
}
