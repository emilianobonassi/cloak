#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import CloakChat
import Foundation
import SwiftUI

extension BreakUIStore {
    var aztecWallet: AztecWallet? {
        guard mode != .off else { return nil }
        return Self.makeAztecBreakUIWallet(mode: mode)
    }

    static func makeAztecBreakUIWallet(mode: BreakUIDatasetMode) -> AztecWallet {
        let w = AztecWallet(breakUIFixture: true)
        let isWorst = mode == .worst || mode == .huge
        let now = Int64(Date().timeIntervalSince1970)
        let l2Dai = ZkMoneyProfile.daiL2Address
        let l2Usdc = "0x" + String(repeating: "22", count: 32)
        let l2Long = "0x" + String(repeating: "33", count: 32)
        let acctAddr = "0x1a2b3c4d5e6f708192a3b4c5d6e7f809102132435465768798a9bacbdcedfe01"

        let tokens: [AztecCuratedToken] = {
            switch mode {
            case .empty:
                return []
            case .one:
                return [
                    AztecCuratedToken(
                        symbol: "OXDAI", name: "Oxide Private DAI", network: "sandbox",
                        l2TokenAddress: l2Dai, l1TokenAddress: ZkMoneyProfile.daiL1Address,
                        l1PortalAddress: ZkMoneyProfile.daiPortalAddress,
                        defaultMaxFeeAtomic: "100000", decimals: 18, l1ChainId: 1,
                        verified: true, isLocalSandboxFixture: true
                    ),
                ]
            case .demo:
                return [
                    AztecCuratedToken(
                        symbol: "OXDAI", name: "Oxide Private DAI", network: "sandbox",
                        l2TokenAddress: l2Dai, l1TokenAddress: ZkMoneyProfile.daiL1Address,
                        l1PortalAddress: ZkMoneyProfile.daiPortalAddress,
                        defaultMaxFeeAtomic: "100000", decimals: 18, l1ChainId: 1,
                        verified: true, isLocalSandboxFixture: true
                    ),
                    AztecCuratedToken(
                        symbol: "USDC", name: "USD Coin (Sandbox)", network: "sandbox",
                        l2TokenAddress: l2Usdc, l1TokenAddress: ZkMoneyProfile.usdcL1Address,
                        l1PortalAddress: ZkMoneyProfile.swapEscrowFactory,
                        defaultMaxFeeAtomic: "100000", decimals: 6, l1ChainId: 1,
                        verified: true, isLocalSandboxFixture: true
                    ),
                ]
            case .worst, .huge, .off:
                return [
                    AztecCuratedToken(
                        symbol: "OXDAI",
                        name: "Aleksandra Wiśniewska-Kowalczyk — Benachrichtigungseinstellungen Private DAI",
                        network: "sandbox", l2TokenAddress: l2Dai,
                        l1TokenAddress: ZkMoneyProfile.daiL1Address,
                        l1PortalAddress: ZkMoneyProfile.daiPortalAddress,
                        defaultMaxFeeAtomic: "100000", decimals: 18, l1ChainId: 1,
                        verified: true, isLocalSandboxFixture: true
                    ),
                    AztecCuratedToken(
                        symbol: "USDC",
                        name: "Đặng Thị Ngọc Hân · نور الهدى عبد الرحمن · 王秀英 · 👩🏽‍💻 Priya",
                        network: "sandbox", l2TokenAddress: l2Usdc,
                        l1TokenAddress: ZkMoneyProfile.usdcL1Address,
                        l1PortalAddress: ZkMoneyProfile.swapEscrowFactory,
                        defaultMaxFeeAtomic: "100000", decimals: 6, l1ChainId: 1,
                        verified: true, isLocalSandboxFixture: true
                    ),
                    AztecCuratedToken(
                        symbol: "J",
                        name: "<script>alert(1)</script> **bold** &amp;",
                        network: "sandbox", l2TokenAddress: l2Long,
                        l1TokenAddress: ZkMoneyProfile.usdtL1Address,
                        l1PortalAddress: ZkMoneyProfile.daiPortalAddress,
                        defaultMaxFeeAtomic: "100000", decimals: 6, l1ChainId: 1,
                        verified: true, isLocalSandboxFixture: false
                    ),
                ]
            }
        }()

        let spendable: [AztecBalancesSnapshot.PrivateBalance] = {
            switch mode {
            case .empty:
                return []
            case .one:
                return [.init(tokenAddress: l2Dai, amountAtomic: "1000000000000000000", symbol: "OXDAI")]
            case .demo:
                return [
                    .init(tokenAddress: l2Dai, amountAtomic: "125050000000000000000", symbol: "OXDAI"),
                    .init(tokenAddress: l2Usdc, amountAtomic: "40000000", symbol: "USDC"),
                ]
            case .worst, .huge, .off:
                return [
                    .init(tokenAddress: l2Dai, amountAtomic: "12345678900000000000000000", symbol: "OXDAI"),
                    .init(tokenAddress: l2Usdc, amountAtomic: "1", symbol: "USDC"),
                    .init(tokenAddress: l2Long, amountAtomic: "0", symbol: "J"),
                ]
            }
        }()

        let claims: [AztecBalancesSnapshot.PendingBridgeClaim] = {
            switch mode {
            case .empty:
                return []
            case .one, .demo:
                return [
                    .init(
                        claimId: "clm-1", tokenAddress: ZkMoneyProfile.daiL1Address,
                        amountAtomic: "250000000000000000000",
                        secretHashHex: "0x" + String(repeating: "ab", count: 32),
                        status: "awaiting_claim", depositNonce: 1
                    ),
                ]
            case .worst, .huge, .off:
                return [
                    .init(
                        claimId: "clm-worst-1", tokenAddress: ZkMoneyProfile.daiL1Address,
                        amountAtomic: "12345678900000000000000000",
                        secretHashHex: "0x" + String(repeating: "cd", count: 32),
                        status: "awaiting_claim", depositNonce: 1_284
                    ),
                    .init(
                        claimId: "clm-worst-2", tokenAddress: ZkMoneyProfile.usdcL1Address,
                        amountAtomic: "2499500000",
                        secretHashHex: "0x" + String(repeating: "ef", count: 32),
                        status: "claiming", depositNonce: 1_285
                    ),
                ]
            }
        }()

        let grantCount = mode == .empty ? 0 : (mode == .one ? 1 : (mode == .huge ? 1_000 : (isWorst ? 6 : 2)))
        let authWits: [AztecAuthWitGrant] = (0..<grantCount).map { i in
            let caller: String
            let scope: String
            let exp: Int64
            let status: String
            if !isWorst {
                caller = i == 0 ? "Aztec Swap Router" : "zk.money ClaimFPC"
                scope = i == 0 ? "Spend up to 50.00 OXDAI for private swap" : "Pay sponsored gas fee for private claim"
                exp = now + 86_400 * Int64(i + 1)
                status = "active"
            } else {
                switch i % 6 {
                case 0:
                    caller = "bartholomew.fitzgerald@northwind-industries-holdings.example.com"
                    scope = "Aleksandra Wiśniewska-Kowalczyk · Benachrichtigungseinstellungen private swap up to 12,345,678.90 OXDAI with Paramètres de confidentialité et de sécurité"
                    exp = now + 3_600
                    status = "active"
                case 1:
                    caller = "J"
                    scope = ""
                    exp = 0
                    status = "active"
                case 2:
                    caller = "Đặng Thị Ngọc Hân · 👩🏽‍💻 Priya"
                    scope = "<script>alert(1)</script> **bold** &amp; https://example.com/workspaces/acme/projects/q3-launch/docs/9f8e7d6c5b4a?tab=comments"
                    exp = now - 86_400 * 12
                    status = "active"
                case 3:
                    caller = "نور الهدى عبد الرحمن · 王秀英"
                    scope = "Line one\nLine two — revoked operator grant"
                    exp = now + 86_400
                    status = "revoked"
                case 4:
                    caller = ""
                    scope = "Missing caller fallback check"
                    exp = now + 7_200
                    status = "active"
                default:
                    caller = "Permission #\(i + 1)"
                    scope = "Contract-scoped private note authorization #\(i + 1)"
                    exp = now + 14_400
                    status = i % 3 == 0 ? "revoked" : "active"
                }
            }
            return AztecAuthWitGrant(
                authwitId: "aw-\(i)",
                callerLabel: caller,
                scopeSummary: scope,
                visibility: i % 2 == 0 ? "private" : "public",
                status: status,
                expiresAtUnix: exp
            )
        }

        let txCount = mode == .empty ? 0 : (mode == .one ? 1 : (mode == .huge ? 1_000 : (isWorst ? 6 : 3)))
        let statuses = ["finalized", "submitted", "persisted", "outcome_unknown", "failed"]
        let kinds = ["private_transfer", "bridge_claim", "bridge_withdraw"]
        let txs: [AztecBalancesSnapshot.TxItem] = (0..<txCount).map { i in
            let st = !isWorst ? (i == 0 ? "finalized" : "submitted") : statuses[i % statuses.count]
            let kind = kinds[i % kinds.count]
            let amt = isWorst && i == 0 ? "12345678900000000000000000" : "\(40 + i)000000000000000000"
            return AztecBalancesSnapshot.TxItem(
                txHash: String(format: "0x%064x", i + 0xA27EC001),
                actionKind: kind,
                status: st,
                tokenAddress: l2Dai,
                amountAtomic: amt,
                proverEngine: i % 2 == 0 ? "native_bb" : "bb",
                provingDurationMs: UInt64(1_850 + (i % 9) * 320)
            )
        }

        let summaryDict: [String: Any] = {
            var d: [String: Any] = [
                "walletId": "azw_breakui",
                "network": "sandbox",
                "accountAddress": acctAddr,
                "accountType": isWorst ? AztecAccountType.ecdsaR1SecureEnclave.rawValue : AztecAccountType.schnorr.rawValue,
                "accountContractName": isWorst ? "EcdsaRAccountContract" : "SchnorrAccountContract",
                "status": isWorst ? "reconciling" : "ready",
                "sessionGeneration": 1,
                "pendingTxHashes": isWorst ? ["0x" + String(repeating: "11", count: 32)] : [],
                "activeAuthWitCount": authWits.filter { $0.status == "active" }.count,
            ]
            if isWorst { d["p256PublicKeyHex"] = "0x" + String(repeating: "5a", count: 64) }
            return d
        }()
        let summaryData = (try? JSONSerialization.data(withJSONObject: summaryDict)) ?? Data()
        let summary = try! JSONDecoder().decode(AztecAccountSummary.self, from: summaryData)
        let snap = AztecBalancesSnapshot(
            accountAddress: acctAddr,
            status: isWorst ? "reconciling" : "ready",
            accountType: summary.accountType,
            accountContractName: summary.accountContractName,
            p256PublicKeyHex: summary.p256PublicKeyHex,
            syncedBlock: isWorst ? 12_345_678 : 42_100,
            proverActive: !isWorst,
            curatedTokens: tokens,
            spendablePrivate: spendable,
            pendingBridgeClaims: claims,
            feeCredit: .init(asset: "FEE_JUICE", amountAtomic: isWorst ? "1234567890" : "500000"),
            recentTransactions: txs
        )

        let lookup: ZkMoneyHandleLookup? = {
            switch mode {
            case .empty: return nil
            case .one, .demo:
                return .resolved(
                    bareTag: "alice",
                    handle: "alice.zk.money",
                    l1OxideAccount: "0x11223344556677889900aabbccddeeff11223344",
                    l2Address: acctAddr,
                    rollupVersion: ZkMoneyProfile.rollupVersion,
                    hasSipaStealthKey: true,
                    isCurrentRollup: true
                )
            case .worst, .huge, .off:
                return .registeredPendingMetadata(
                    bareTag: "benachrichtigungseinstellungen1",
                    handle: "benachrichtigungseinstellungen1.zk.money",
                    l1OxideAccount: "0x11223344556677889900aabbccddeeff11223344",
                    nameHashHex: "0x" + String(repeating: "9f", count: 32)
                )
            }
        }()

        let oxide: ZkMoneyOxideVerification? = mode == .empty ? nil : ZkMoneyOxideVerification(
            verifiedAtUnix: now,
            pcr0MatchesOnChain: !isWorst,
            onChainPCR0HashHex: isWorst ? "0x" + String(repeating: "00", count: 32) : ZkMoneyProfile.expectedPCR0HashHex,
            expectedPCR0HashHex: ZkMoneyProfile.expectedPCR0HashHex,
            portalRollupVersion: ZkMoneyProfile.rollupVersion,
            portalTxCapAtomic: "5000000000000000000000",
            portalAvailableAtomic: isWorst ? "12345678900000000000000000" : "84250000000000000000000",
            portalGlobalLimitAtomic: "250000000000000000000000"
        )

        let reqLink = ZkMoneyLinkCodec.encodeV3RequestLink(
            requesterTag: isWorst ? "benachrichtigungseinstellungen1" : "alice",
            amountAtomic: isWorst ? "12345678900000000000000000" : "40500000000000000000",
            note: isWorst
                ? "Aleksandra Wiśniewska-Kowalczyk · <script>alert(1)</script> · نور الهدى"
                : "Private dinner split"
        )
        let inspectedLink = reqLink.flatMap { ZkMoneyLinkCodec.inspect(urlString: $0) }
        let handoffCount = mode == .empty ? 0 : (mode == .one ? 1 : (mode == .huge ? 1_000 : (isWorst ? 6 : 2)))
        let handoffStatuses: [AztecZkTlsStatus] = [
            .intentReady, .awaitingDesktopApproval, .settledShielded, .provingAztecNote, .rejected, .expired,
        ]
        let handoffs: [AztecZkTlsHandoffSession] = (0..<handoffCount).map { i in
            let sid = String(format: "550e8400-e29b-41d4-a716-%012x", i + 1)
            let st: AztecZkTlsStatus = !isWorst
                ? (i == 0 ? .intentReady : .awaitingDesktopApproval)
                : handoffStatuses[i % handoffStatuses.count]
            let amt = isWorst && i == 0 ? 249_999 : 4_000 + i * 100
            let cur: AztecFiatCurrency = [.eur, .gbp, .usd][i % 3]
            let expIso = "2026-12-16T12:00:00Z"
            return AztecZkTlsHandoffSession(
                sessionId: sid,
                status: st,
                action: i % 2 == 0 ? .fund : .claim,
                network: "aztec-sandbox",
                isPreviewNetwork: true,
                fiatRail: "revolut",
                revolutRevtag: isWorst && i == 0 ? "benachrichtigungseinstellung" : "alice.pay",
                revolutPayUrl: "https://revolut.me/alice.pay",
                expectedAmountDisplay: AztecZkTlsPrivacyGuard.formatFiatAmount(currency: cur, minorUnits: amt),
                fiatCurrency: cur,
                fiatAmountMinor: amt,
                targetAsset: [.oxdai, .dai, .usdc][i % 3],
                zkTlsScheme: AztecZkTlsScheme.allCases[i % AztecZkTlsScheme.allCases.count],
                notaryLabel: "Peer Nitro Attester",
                intentHash: "sha256:" + String(repeating: "a", count: 64),
                recipientCommitment: "sha256:" + String(repeating: "b", count: 64),
                aztecRecipientShort: "0x1a2b..fe01",
                qrUrl: AztecHandoffQRCodec.encodeURL(
                    sessionId: sid, action: .fund, network: "aztec-sandbox",
                    fingerprint: "0123456789abcdef", expiresAt: expIso
                ),
                torRouted: true,
                localProofVerified: st == .awaitingDesktopApproval || st == .settledShielded,
                proofCommitment: st == .awaitingDesktopApproval || st == .settledShielded
                    ? "sha256:" + String(repeating: "c", count: 64) : nil,
                nullifierHash: st == .awaitingDesktopApproval || st == .settledShielded
                    ? "sha256:" + String(repeating: "d", count: 64) : nil,
                approvalId: st == .awaitingDesktopApproval ? "11111111-2222-4333-8444-555555555555" : nil,
                noteCommitment: st == .settledShielded ? "sha256:" + String(repeating: "e", count: 64) : nil,
                txHash: nil,
                memoTag: isWorst && i == 0
                    ? "Aleksandra Wiśniewska-Kowalczyk · نور الهدى"
                    : "Revolut top-up #\(i + 1)",
                revision: UInt64(i + 1),
                createdAt: "2026-12-16T09:00:00Z",
                expiresAt: expIso,
                updatedAt: "2026-12-16T09:05:00Z",
                errorMessage: st == .rejected ? "Approval rejected on iPhone." : nil
            )
        }

        w.applyBreakUIFixture(
            network: .sandbox,
            online: true,
            offlineSessionEnforced: false,
            packStaged: true,
            packInstalled: true,
            packBusy: false,
            hasLocalHelper: true,
            hasWallet: true,
            account: summary,
            balances: snap,
            authWits: authWits,
            p256HardwareBacked: !isWorst,
            p256LocalKeyMissing: isWorst,
            torBootstrapping: false,
            proving: false,
            lastProvingSummary: isWorst
                ? "Proved locally in 4.2s · Local ZK prover"
                : "Proved locally in 1.9s · Local ZK prover",
            zkMoneyHandleLookup: lookup,
            zkMoneyOxideStatus: oxide,
            zkMoneyInspectedLink: inspectedLink,
            zkMoneyRequestLink: reqLink,
            revolutHandoffs: handoffs
        )
        return w
    }
}

extension BreakUISnapshotRunner {
    static func runAztecBreakUISnapshots(out: URL, store s: BreakUIStore) {
        var timings: [String] = []
        let mk = { (w: AztecWallet, tab: AztecTab) in AztecWalletView.breakUIView(wallet: w, tab: tab) }

        let wDemo = BreakUIStore.makeAztecBreakUIWallet(mode: .demo)
        snap("24_aztec_demo_zkmoney_680", out, w: 680, h: 1280, mk(wDemo, .zkMoney))
        snap("24_aztec_demo_assets_680", out, w: 680, h: 1180, mk(wDemo, .assets))
        snap("24_aztec_demo_permissions_680", out, w: 680, h: 920, mk(wDemo, .permissions))
        snap("24_aztec_demo_activity_680", out, w: 680, h: 920, mk(wDemo, .activity))

        let wEmpty = BreakUIStore.makeAztecBreakUIWallet(mode: .empty)
        snap("24_aztec_empty_unfunded_680", out, w: 680, h: 1080, mk(wEmpty, .assets))

        let wOffline = AztecWallet(breakUIFixture: true)
        wOffline.applyBreakUIFixture(
            network: .testnet, online: false, offlineSessionEnforced: true,
            packStaged: false, packInstalled: false, hasLocalHelper: false, hasWallet: false
        )
        snap("24_aztec_offline_locked_320", out, w: 320, h: 1280, mk(wOffline, .zkMoney))

        let wUnstaged = AztecWallet(breakUIFixture: true)
        wUnstaged.applyBreakUIFixture(
            network: .testnet, online: true, packStaged: false, packInstalled: false,
            hasLocalHelper: false, hasWallet: false
        )
        snap("24_aztec_pack_unstaged_680", out, w: 680, h: 1240, mk(wUnstaged, .zkMoney))

        let wOne = BreakUIStore.makeAztecBreakUIWallet(mode: .one)
        snap("24_aztec_one_assets_680", out, w: 680, h: 1080, mk(wOne, .assets))
        snap("24_aztec_one_permissions_680", out, w: 680, h: 820, mk(wOne, .permissions))
        snap("24_aztec_one_activity_680", out, w: 680, h: 820, mk(wOne, .activity))

        let wWorst = BreakUIStore.makeAztecBreakUIWallet(mode: .worst)
        snap("24_aztec_worst_zkmoney_680", out, w: 680, h: 1580, mk(wWorst, .zkMoney))
        snap("24_aztec_worst_zkmoney_320", out, w: 320, h: 1880, mk(wWorst, .zkMoney))
        snap("24_aztec_worst_zkmoney_xxl_680", out, w: 680, h: 1880, ts: .accessibility3, mk(wWorst, .zkMoney))
        snap("24_aztec_worst_zkmoney_rtl_680", out, w: 680, h: 1580, dir: .rightToLeft, mk(wWorst, .zkMoney))
        snap("24_aztec_worst_zkmoney_light_680", out, w: 680, h: 1580, scheme: .light, mk(wWorst, .zkMoney))
        snap("24_aztec_worst_assets_680", out, w: 680, h: 1580, mk(wWorst, .assets))
        snap("24_aztec_worst_assets_320", out, w: 320, h: 1880, mk(wWorst, .assets))
        snap("24_aztec_worst_assets_xxl_680", out, w: 680, h: 1880, ts: .accessibility3, mk(wWorst, .assets))
        snap("24_aztec_worst_permissions_680", out, w: 680, h: 1280, mk(wWorst, .permissions))
        snap("24_aztec_worst_permissions_320", out, w: 320, h: 1480, mk(wWorst, .permissions))
        snap("24_aztec_worst_activity_680", out, w: 680, h: 1280, mk(wWorst, .activity))
        snap("24_aztec_worst_activity_320", out, w: 320, h: 1480, mk(wWorst, .activity))

        snap("24_aztec_sheet_send_540", out, w: 540, h: 520, AztecWalletView.breakUISendSheet(wallet: wEmpty))
        snap("24_aztec_sheet_bridge_540", out, w: 540, h: 520, AztecWalletView.breakUIBridgeSheet(wallet: wWorst))
        snap("24_aztec_sheet_export_520", out, w: 520, h: 420, AztecWalletView.breakUIExportSheet(wallet: wWorst))

        let wHuge = BreakUIStore.makeAztecBreakUIWallet(mode: .huge)
        let tAct = Date()
        snap("24_aztec_1000_activity_680", out, w: 680, h: 1180, mk(wHuge, .activity))
        timings.append("aztec_1000_activity_ms=\(Int(Date().timeIntervalSince(tAct) * 1000))")
        let tPerm = Date()
        snap("24_aztec_1000_permissions_680", out, w: 680, h: 1180, mk(wHuge, .permissions))
        timings.append("aztec_1000_permissions_ms=\(Int(Date().timeIntervalSince(tPerm) * 1000))")
        let tHandoff = Date()
        snap("24_aztec_1000_handoffs_680", out, w: 680, h: 1680, mk(wHuge, .zkMoney))
        timings.append("aztec_1000_handoffs_ms=\(Int(Date().timeIntervalSince(tHandoff) * 1000))")
        try? (timings.joined(separator: "\n") + "\n").write(
            to: out.appending(path: "aztec_timings.txt"), atomically: true, encoding: .utf8
        )
    }
}
#endif
