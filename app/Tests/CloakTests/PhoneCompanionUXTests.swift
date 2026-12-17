@testable import CloakChat
import CryptoKit
import Foundation
import Testing

@Suite("Phone Companion UX, ApprovalBindingV3 & Break-UI Regression")
struct PhoneCompanionUXTests {
    private static let sampleEpochDate = Date(timeIntervalSince1970: 1_797_271_200) // 2026-12-14T18:00:00Z

    private func decodeApproval(
        status: String = "pending",
        expiresAt: String = "2026-12-14T18:05:00Z",
        schemaVersion: Int? = 3,
        stage: String? = "claimOrFund",
        policyEpoch: UInt64? = 4,
        note: String? = nil,
        title: String = "Claim Task #42"
    ) throws -> CloakRemoteApprovalRequest {
        var obj: [String: Any] = [
            "id": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbb1",
            "kind": "taskmarket_action",
            "title": title,
            "summary": "Claim verified USDC bounty on Base.",
            "amountMicroUSD": 2_500_000,
            "formattedAmount": "$2.50",
            "sourceRail": "taskmarket",
            "destinationRail": "base",
            "reason": "Taskmarket claim requires owner confirmation.",
            "deviceName": "Sean Mac Studio",
            "status": status,
            "createdAt": "2026-12-14T18:00:00Z",
            "expiresAt": expiresAt,
            "challengeNonce": "nonce-0123456789abcdef0123456789abcdef",
        ]
        if let schemaVersion { obj["schemaVersion"] = schemaVersion }
        if let stage { obj["stage"] = stage }
        if let policyEpoch { obj["policyEpoch"] = policyEpoch }
        if schemaVersion == 3 {
            obj["artifactOrArgsSha256"] = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            obj["currency"] = "USDC"
            obj["postureHash"] = "sha256:fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
            obj["approvingPrincipalId"] = "11111111-1111-4111-8111-111111111111"
        }
        if let note { obj["note"] = note }
        let data = try JSONSerialization.data(withJSONObject: obj)
        return try JSONDecoder().decode(CloakRemoteApprovalRequest.self, from: data)
    }

    // MARK: - 1. Pairing Lifecycle & Expiry

    @Test("Pairing payload round-trips LAN, Tailscale, platform aliases, and rejects malformed inputs")
    func pairingPayloadLifecycleAndRejections() throws {
        let json = #"{"v":2,"type":"cloak-pair","invite":"inv-tok-123","lan":"https://192.168.1.42:17654/","server":"https://studio.tailnet.ts.net:8443/","bonjour":"Sean Studio","name":"Sean Studio","fp":"0123456789abcdef","os":"macos"}"#
        let parsed = try CloakPairingPayload.parse(json)
        #expect(parsed.version == 2)
        #expect(parsed.platform == .macos)
        #expect(parsed.lanOrigin?.absoluteString == "https://192.168.1.42:17654/")
        #expect(parsed.tailscaleOrigin?.absoluteString == "https://studio.tailnet.ts.net:8443/")

        let urlRoundTrip = try CloakPairingPayload.parse(parsed.pairingURL().absoluteString)
        #expect(urlRoundTrip.invite == parsed.invite)
        #expect(urlRoundTrip.lanOrigin?.absoluteString == "https://192.168.1.42:17654")
        #expect(urlRoundTrip.tailscaleOrigin?.absoluteString == "https://studio.tailnet.ts.net:8443")

        #expect(throws: CloakPairingPayload.ParseError.unsupportedFormat) {
            try CloakPairingPayload.parse("https://evil.example.com/pair?invite=abc")
        }
        #expect(throws: CloakPairingPayload.ParseError.missingInvite) {
            try CloakPairingPayload.parse("regentsmobile://cloak-pair?v=2&lan=https://10.0.0.2:17654")
        }
        #expect(throws: CloakPairingPayload.ParseError.invalidTailscaleOrigin) {
            try CloakPairingPayload.parse("regentsmobile://cloak-pair?v=2&invite=tok&server=http://mac.tailnet.ts.net:8443")
        }
        #expect(throws: CloakPairingPayload.ParseError.invalidTailscaleOrigin) {
            try CloakPairingPayload.parse("regentsmobile://cloak-pair?v=2&invite=tok&server=https://user:pass@mac.tailnet.ts.net:8443")
        }
        #expect(throws: CloakPairingPayload.ParseError.invalidLANOrigin) {
            try CloakPairingPayload.parse("regentsmobile://cloak-pair?v=2&invite=tok&lan=https://192.168.1.10:17654/extra")
        }
        #expect(throws: CloakPairingPayload.ParseError.invalidFingerprint) {
            try CloakPairingPayload.parse("regentsmobile://cloak-pair?v=2&invite=tok&lan=https://192.168.1.10:17654&fp=0123456789ABCDEF")
        }
    }

    @Test("Bonjour TXT metadata clamps 128-char device names to 64 bytes and strips invalid Tailscale origins")
    func bonjourMetadataBreakUIBounds() throws {
        let longName = String(repeating: "W", count: 128)
        let meta = CloakBonjourMetadata(
            deviceName: longName,
            fingerprint: "fedcba9876543210",
            tailscaleOrigin: "https://not-tailscale.example.com:8443",
            platform: .macos
        )
        let txt = meta.txtRecordDictionary()
        #expect(txt["ts"] == nil)
        let decoded = try #require(CloakBonjourMetadata(txtRecord: txt))
        #expect(decoded.deviceName.count == 64)
        #expect(decoded.tailscaleOrigin == nil)
        #expect(decoded.fingerprint == "fedcba9876543210")
    }

    @Test("RFC 3339 parser handles whole-second, fractional-second, timezone-offset, and malformed inputs")
    func rfc3339ParsingVariants() throws {
        let whole = try #require(CloakCompanionUX.parseRFC3339("2026-12-14T18:05:00Z"))
        let fractional = try #require(CloakCompanionUX.parseRFC3339("2026-12-14T18:05:00.500Z"))
        let offset = try #require(CloakCompanionUX.parseRFC3339("2026-12-14T13:05:00-05:00"))
        #expect(abs(whole.timeIntervalSince(offset)) < 0.001)
        #expect(abs(fractional.timeIntervalSince(whole) - 0.5) < 0.01)
        #expect(CloakCompanionUX.parseRFC3339("") == nil)
        #expect(CloakCompanionUX.parseRFC3339("not-a-timestamp") == nil)
    }

    // MARK: - 2. ApprovalBindingV3 Wire Round-Trip, Expiry & Stale PolicyEpoch

    @Test("ApprovalBindingV3 fields survive CloakRemoteApprovalCreateInput encode and CloakRemoteApprovalRequest decode")
    func approvalBindingV3WireRoundTrip() throws {
        let input = CloakRemoteApprovalCreateInput(
            kind: .taskmarketAction,
            title: "Fund Task Escrow",
            summary: "Lock 5.00 USDC on Base for Task #99.",
            amountMicroUSD: 5_000_000,
            formattedAmount: "$5.00",
            sourceRail: "taskmarket",
            destinationRail: "base",
            destinationAddress: "0x1111111111111111111111111111111111111111",
            reason: "Escrow funding requires biometric confirmation.",
            ttlSeconds: 300,
            schemaVersion: 3,
            stage: "claimOrFund",
            artifactOrArgsSha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            currency: "USDC",
            policyEpoch: 7,
            postureHash: "sha256:fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
            approvingPrincipalId: "11111111-1111-4111-8111-111111111111"
        )
        let encoded = try JSONEncoder().encode(input)
        let decodedInput = try JSONDecoder().decode(CloakRemoteApprovalCreateInput.self, from: encoded)
        #expect(decodedInput == input)
        #expect(decodedInput.schemaVersion == 3)
        #expect(decodedInput.stage == "claimOrFund")
        #expect(decodedInput.policyEpoch == 7)
        #expect(decodedInput.currency == "USDC")

        let req = try decodeApproval(schemaVersion: 3, stage: "finalPublish", policyEpoch: 9)
        #expect(req.schemaVersion == 3)
        #expect(req.stage == "finalPublish")
        #expect(req.policyEpoch == 9)
        #expect(req.postureHash?.hasPrefix("sha256:") == true)

        // Legacy v1/v2 approvals without v3 fields remain fully decodable.
        let legacy = try decodeApproval(schemaVersion: nil, stage: nil, policyEpoch: nil)
        #expect(legacy.schemaVersion == nil)
        #expect(legacy.policyEpoch == nil)
    }

    @Test("Approval UX resolution handles pending countdown, sub-second floor, exact expiry boundary, and malformed expiry")
    func approvalUXExpiryBoundaries() throws {
        let req = try decodeApproval(status: "pending", expiresAt: "2026-12-14T18:05:00Z", policyEpoch: 4)
        let expDate = try #require(CloakCompanionUX.parseRFC3339("2026-12-14T18:05:00Z"))

        #expect(req.uxResolution(now: expDate.addingTimeInterval(-125), livePolicyEpoch: 4) == .pending(remainingSeconds: 125))
        #expect(req.uxResolution(now: expDate.addingTimeInterval(-0.4), livePolicyEpoch: 4) == .pending(remainingSeconds: 1))
        #expect(req.uxResolution(now: expDate, livePolicyEpoch: 4) == .expired)
        #expect(req.uxResolution(now: expDate.addingTimeInterval(1), livePolicyEpoch: 4) == .expired)

        let badExp = try decodeApproval(status: "pending", expiresAt: "invalid-date", policyEpoch: 4)
        #expect(badExp.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 4) == .expired)

        let approved = try decodeApproval(status: "approved", policyEpoch: 4)
        #expect(approved.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 5) == .approved)

        let cancelled = try decodeApproval(status: "cancelled", policyEpoch: 4)
        #expect(cancelled.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 4) == .cancelled)

        let rejectedWithReason = try decodeApproval(status: "rejected", policyEpoch: 4, note: "  User declined on phone  ")
        #expect(rejectedWithReason.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 4) == .rejected(reason: "User declined on phone"))

        let rejectedBlank = try decodeApproval(status: "rejected", policyEpoch: 4, note: "   ")
        #expect(rejectedBlank.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 4) == .rejected(reason: nil))
    }

    @Test("Stale PolicyEpoch drift triggers calm non-jargon explanation both live and post-server rejection")
    func stalePolicyEpochDriftResolutionAndCopy() throws {
        let pending = try decodeApproval(status: "pending", expiresAt: "2026-12-14T18:05:00Z", policyEpoch: 4)
        #expect(pending.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 5) == .stalePolicyDrift)
        #expect(pending.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 4) == .pending(remainingSeconds: 300))
        #expect(pending.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: nil) == .pending(remainingSeconds: 300))
        #expect(pending.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 0) == .pending(remainingSeconds: 300))

        let serverRejected = try decodeApproval(
            status: "rejected",
            policyEpoch: 4,
            note: "policy_epoch_drift: Mac security posture changed after this approval was requested."
        )
        #expect(serverRejected.uxResolution(now: Self.sampleEpochDate, livePolicyEpoch: 4) == .stalePolicyDrift)

        let explanation = CloakCompanionUX.stalePolicyExplanation(title: String(repeating: "PublishReport", count: 10))
        #expect(explanation.contains("security settings on this Mac tightened"))
        #expect(!explanation.contains("policy_epoch_drift"))
        #expect(!CloakCompanionRedactor.containsForbiddenLeak(explanation))
        #expect(explanation.count < 220)
    }

    // MARK: - 3. LocalOnly / AnonOnly Lockout & Redaction

    @Test("SecurityProfile lockout disables companion cloud integrations in LocalOnly and AnonOnly")
    func securityProfileLockoutAndRedaction() throws {
        #expect(!SecurityProfile.localOnly.allowsCloudIntegrations)
        #expect(!SecurityProfile.anonCloud.allowsCloudIntegrations)
        #expect(SecurityProfile.privateCloud.allowsCloudIntegrations)

        let disabledBoundless = CloakCompanionWalletsSummary.Boundless(status: .disabled, depositAddress: nil, walletBalanceMicroUSD: 0, activeDepositMicroUSD: 0, totalMicroUSD: 0, canRefill: false)
        let activeBoundless = CloakCompanionWalletsSummary.Boundless(status: .ready, depositAddress: "0x1111111111111111111111111111111111111111", walletBalanceMicroUSD: 1_000_000, activeDepositMicroUSD: 0, totalMicroUSD: 1_000_000, canRefill: true)
        let disabledSurplus = CloakCompanionWalletsSummary.Surplus(status: .disabled, billingMode: .wallet, depositAddress: nil, walletBalanceMicroUSD: 0, apiCreditMicroUSD: 0, totalMicroUSD: 0, canRefill: false)
        let disabledVenice = CloakCompanionWalletsSummary.Venice(status: .disabled, billingMode: .wallet, depositAddress: nil, walletBalanceMicroUSD: 0, usdCreditMicroUSD: 0, diemCreditMicroUSD: 0, totalMicroUSD: 0, canRefill: false)
        let disabledArc = CloakCompanionWalletsSummary.Arc(status: .disabled, depositAddress: nil, erc20BalanceMicroUSD: 0, gatewayBalanceMicroUSD: 0, totalMicroUSD: 0, pendingCCTPBurns: 0, bridgeAvailable: false, canRefill: false)
        let lockedShielded = CloakCompanionWalletsSummary.Shielded(status: .locked)

        for restricted in [SecurityProfile.localOnly, .anonCloud] {
            let clean = CloakCompanionWalletsSummary(
                generatedAt: "2026-12-14T18:00:00Z", deviceName: "Mac", securityProfile: restricted,
                totalSpendableMicroUSD: 0, formattedTotalUSD: "$0.00", isLowBalance: false,
                boundless: disabledBoundless, surplus: disabledSurplus, venice: disabledVenice, arc: disabledArc, shielded: lockedShielded
            )
            #expect(!(try CloakCompanionRedactor.validatedSummaryData(clean)).isEmpty)

            let leaked = CloakCompanionWalletsSummary(
                generatedAt: "2026-12-14T18:00:00Z", deviceName: "Mac", securityProfile: restricted,
                totalSpendableMicroUSD: 1_000_000, formattedTotalUSD: "$1.00", isLowBalance: false,
                boundless: activeBoundless, surplus: disabledSurplus, venice: disabledVenice, arc: disabledArc, shielded: lockedShielded
            )
            #expect(throws: CloakCompanionRedactor.RedactionError.securityProfileViolation) {
                try CloakCompanionRedactor.validatedSummaryData(leaked)
            }
        }

        // Control status / Taskmarket task page permits txHash while still blocking keys in any other field.
        let validTaskJSON = Data(#"{"id":"tm_1","title":"Check checksums","status":"paid","rewardMicroUSD":2500000,"formattedRewardUSD":"$2.50","canCancel":false,"canAccept":false,"createdAt":"2026-12-14T18:00:00Z","txHash":"0x0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","detail":"Settled on Base"}"#.utf8)
        let validTask = try JSONDecoder().decode(CloakTaskmarketTask.self, from: validTaskJSON)
        #expect(!(try CloakCompanionRedactor.validatedTaskmarketTasksData(.init(tasks: [validTask], nextCursor: nil))).isEmpty)

        let leakedTaskJSON = Data(#"{"id":"tm_2","title":"Key 0x0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","status":"running","rewardMicroUSD":2500000,"formattedRewardUSD":"$2.50","canCancel":true,"canAccept":false,"createdAt":"2026-12-14T18:00:00Z","detail":"Running"}"#.utf8)
        let leakedTask = try JSONDecoder().decode(CloakTaskmarketTask.self, from: leakedTaskJSON)
        #expect(throws: CloakCompanionRedactor.RedactionError.forbiddenSecretOrPathDetected) {
            try CloakCompanionRedactor.validatedTaskmarketTasksData(.init(tasks: [leakedTask], nextCursor: nil))
        }
    }

    @Test("Approval policy fails closed to local confirmation when device is revoked or unpaired")
    func approvalPolicyRevocationFallback() {
        let policy = CloakRemoteApprovalPolicy()
        for kind in [
            CloakRemoteApprovalKind.taskmarketAction, .shieldedWithdrawal, .railgunShielded,
            .privacyPoolsV2, .zkapiCredential, .pqFrameTx, .aztecZkTlsFund, .aztecZkTlsClaim,
        ] {
            if case .requireRemoteFaceID = policy.evaluate(kind: kind, amountMicroUSD: 1_000_000, spentTodayMicroUSD: 0, isPhonePaired: true) {
            } else {
                Issue.record("Expected remote biometric confirmation for \(kind.rawValue) when paired")
            }
            if case .requireLocalConfirmation = policy.evaluate(kind: kind, amountMicroUSD: 1_000_000, spentTodayMicroUSD: 0, isPhonePaired: false) {
            } else {
                Issue.record("Expected local confirmation fallback for \(kind.rawValue) after revocation")
            }
        }
        #expect(CloakRemoteApprovalKind.aztecZkTlsFund.isPrivateMoneyRail)
        #expect(CloakRemoteApprovalKind.aztecZkTlsClaim.isPrivateMoneyRail)
        #expect(CloakBonjourConstants.capabilities.contains("aztec-zktls"))
    }

    // MARK: - 4. Break-UI Worst-Case Inputs & Transcript Bounds

    struct LabelCase: Sendable {
        let input: String?
        let maxLength: Int
        let expected: String
    }

    struct CountdownCase: Sendable {
        let seconds: Int
        let expected: String
    }

    @Test("Device label normalizes empty, 1-char, non-positive maxLength, and normal strings cleanly", arguments: [
        LabelCase(input: nil, maxLength: 64, expected: "Mobile device"),
        LabelCase(input: "", maxLength: 64, expected: "Mobile device"),
        LabelCase(input: "   \n\t  ", maxLength: 64, expected: "Mobile device"),
        LabelCase(input: "A", maxLength: 64, expected: "A"),
        LabelCase(input: "Sean's Pixel 10 Pro", maxLength: 64, expected: "Sean's Pixel 10 Pro"),
        LabelCase(input: "Pixel", maxLength: 0, expected: "…"),
        LabelCase(input: "Pixel", maxLength: -5, expected: "…"),
        LabelCase(input: "Pixel", maxLength: 1, expected: "…"),
        LabelCase(input: "A", maxLength: 0, expected: "A"),
    ])
    func deviceLabelStandardAndEmptyCases(_ tc: LabelCase) {
        #expect(CloakCompanionUX.deviceLabel(tc.input, maxLength: tc.maxLength) == tc.expected)
    }

    @Test("Device label truncates extreme unbreakable, RTL Arabic, Hebrew, and emoji names safely", arguments: [
        String(repeating: "X", count: 128),
        "هاتف_سعيد_المتصل_بشبكة_خاصة_جداً_لاختبار_الواجهة_العربية_الطويلة_جداً",
        "טלפון_עבודה_ראשי_עם_שם_ארוך_מאוד_לבדיקת_גבולות_ממשק_משתמש_במערכת",
        String(repeating: "📱🔐", count: 40),
    ])
    func deviceLabelWorstCaseTruncation(extreme: String) {
        let clamped = CloakCompanionUX.deviceLabel(extreme, maxLength: 48)
        #expect(!clamped.isEmpty)
        #expect(clamped.count <= 48)
        #expect(clamped.hasSuffix("…"))
    }

    @Test("Countdown formatter handles negative, zero, sub-minute, exact-minute, and multi-minute values", arguments: [
        CountdownCase(seconds: -15, expected: "0s left"),
        CountdownCase(seconds: 0, expected: "0s left"),
        CountdownCase(seconds: 1, expected: "1s left"),
        CountdownCase(seconds: 59, expected: "59s left"),
        CountdownCase(seconds: 60, expected: "1m 0s left"),
        CountdownCase(seconds: 65, expected: "1m 5s left"),
        CountdownCase(seconds: 300, expected: "5m 0s left"),
    ])
    func remainingTextFormatting(_ tc: CountdownCase) {
        #expect(CloakCompanionUX.remainingText(tc.seconds) == tc.expected)
    }

    @Test("PhoneTranscript enforces message count, title length, parent chain, duplicate IDs, and non-empty text bounds")
    func phoneTranscriptValidationBounds() throws {
        let m1 = UUID(), m2 = UUID(), tid = UUID(), thread = UUID()
        let validJSON = Data("""
        {"id":"\(tid.uuidString)","threadID":"\(thread.uuidString)","title":"Quick handoff","messages":[
          {"id":"\(m1.uuidString)","role":"user","text":"Summarize this doc"},
          {"id":"\(m2.uuidString)","parentID":"\(m1.uuidString)","role":"assistant","text":"Summary ready.","model":"Qwen 3.8"}
        ]}
        """.utf8)
        let valid = try JSONDecoder().decode(PhoneTranscript.self, from: validJSON)
        let conv = try valid.localConversation(source: "Pixel 10")
        #expect(conv.turns.count == 1)
        #expect(conv.turns[0].answer == "Summary ready.")
        #expect(conv.turns[0].handoffSourceDevice == "Pixel 10")

        // Broken parentID chain must fail closed.
        let brokenChainJSON = Data("""
        {"id":"\(tid.uuidString)","threadID":"\(thread.uuidString)","title":"Bad chain","messages":[
          {"id":"\(m1.uuidString)","role":"user","text":"Hello"},
          {"id":"\(m2.uuidString)","parentID":"\(UUID().uuidString)","role":"assistant","text":"Orphan"}
        ]}
        """.utf8)
        let brokenChain = try JSONDecoder().decode(PhoneTranscript.self, from: brokenChainJSON)
        #expect(throws: (any Error).self) { try brokenChain.localConversation() }

        // Duplicate message UUID must fail closed.
        let duplicateIDJSON = Data("""
        {"id":"\(tid.uuidString)","threadID":"\(thread.uuidString)","title":"Dup ID","messages":[
          {"id":"\(m1.uuidString)","role":"user","text":"First"},
          {"id":"\(m1.uuidString)","parentID":"\(m1.uuidString)","role":"assistant","text":"Second"}
        ]}
        """.utf8)
        let duplicateID = try JSONDecoder().decode(PhoneTranscript.self, from: duplicateIDJSON)
        #expect(throws: (any Error).self) { try duplicateID.localConversation() }

        // Oversized title (> 512 chars) must fail closed.
        let longTitle = String(repeating: "T", count: 513)
        let longTitleJSON = Data("""
        {"id":"\(tid.uuidString)","threadID":"\(thread.uuidString)","title":"\(longTitle)","messages":[
          {"id":"\(m1.uuidString)","role":"user","text":"Hello"}
        ]}
        """.utf8)
        let oversized = try JSONDecoder().decode(PhoneTranscript.self, from: longTitleJSON)
        #expect(throws: (any Error).self) { try oversized.localConversation() }

        // Whitespace-only message must fail closed.
        let blankJSON = Data("""
        {"id":"\(tid.uuidString)","threadID":"\(thread.uuidString)","title":"Blank","messages":[
          {"id":"\(m1.uuidString)","role":"user","text":"   \\n  "}
        ]}
        """.utf8)
        let blank = try JSONDecoder().decode(PhoneTranscript.self, from: blankJSON)
        #expect(throws: (any Error).self) { try blank.localConversation() }

        // Excessive message count (> 512) must fail closed.
        var prev: String?
        var manyMsgs: [[String: Any]] = []
        for idx in 0..<513 {
            let id = UUID().uuidString
            var item: [String: Any] = ["id": id, "role": idx.isMultiple(of: 2) ? "user" : "assistant", "text": "Turn \(idx)"]
            if let prev { item["parentID"] = prev }
            manyMsgs.append(item)
            prev = id
        }
        let manyJSON = try JSONSerialization.data(withJSONObject: [
            "id": tid.uuidString, "threadID": thread.uuidString, "title": "Overflow", "messages": manyMsgs,
        ])
        let many = try JSONDecoder().decode(PhoneTranscript.self, from: manyJSON)
        #expect(throws: (any Error).self) { try many.localConversation() }
    }
}
