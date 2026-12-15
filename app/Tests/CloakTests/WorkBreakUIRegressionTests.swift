@testable import CloakChat
@testable import CloakControl
@testable import CloakDarkbloom
import Foundation
import Testing

@Suite("Work BreakUI Regression Tests")
struct WorkBreakUIRegressionTests {
    @Test("DarkbloomCloudEarnings.formatMicroUSD groups thousands and preserves dust")
    func darkbloomMicroUSDGrouping() {
        #expect(DarkbloomCloudEarnings.formatMicroUSD(0) == "$0.00")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(1) == "<$0.0001")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(50) == "$0.0001")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(12_888) == "$0.0129")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(15_921_027) == "$15.92")
        let huge = DarkbloomCloudEarnings.formatMicroUSD(12_345_678_900_000)
        #expect(huge.contains("12") && huge.contains("345") && huge.contains("678") && !huge.contains("12345678"))
    }

    @Test("DarkbloomSnapshot.Model.resolvedDisplayName falls back to id when blank")
    func darkbloomModelDisplayNameFallback() {
        let blank = DarkbloomSnapshot.Model(id: "darkbloom/qwen3-8b", displayName: "   \n\t ")
        #expect(blank.resolvedDisplayName == "darkbloom/qwen3-8b")
        let named = DarkbloomSnapshot.Model(id: "m1", displayName: "  Qwen3 8B  ")
        #expect(named.resolvedDisplayName == "Qwen3 8B")
    }

    @Test("PoidhBounty compactReward compacts long decimals while reward keeps exact wei precision")
    func poidhCompactVsExactReward() throws {
        let raw = """
        {"id":1200,"chainId":8453,"onChainId":214,"url":"https://poidh.xyz/base/bounty/1200",
         "title":"  Proof   Title  ","description":"Line one\\n\\n\\nImportant spec",
         "amount":"12345678912345678901234567","issuer":"0x71C7656EC7ab88b098defB751B7401B5f6d8976F",
         "inProgress":true,"isCanceled":false,"isVoting":false,"isMultiplayer":false,"hasClaims":false,"hasParticipants":false}
        """
        let rec = try JSONDecoder().decode(PoidhBounty.Record.self, from: Data(raw.utf8))
        let bounty = try PoidhBounty(rec)
        #expect(bounty.reward == "12,345,678.912345678901234567 ETH")
        #expect(bounty.compactReward.hasSuffix(" ETH"))
        #expect(bounty.compactReward.count < bounty.reward.count)
        #expect(bounty.requirementsPreview == "Line one Important spec")

        let dustRaw = raw.replacingOccurrences(of: "12345678912345678901234567", with: "1")
        let dustRec = try JSONDecoder().decode(PoidhBounty.Record.self, from: Data(dustRaw.utf8))
        let dust = try PoidhBounty(dustRec)
        #expect(dust.compactReward == "<0.000001 ETH")
        #expect(dust.reward == "0.000000000000000001 ETH")
    }

    @Test("yukonDate rejects epoch 0, epoch 1, and pre-2020 dates while accepting fractional ISO8601")
    func yukonDateLowerBound() {
        #expect(yukonDate("1970-01-01T00:00:00Z") == nil)
        #expect(yukonDate("1970-01-01T00:00:01Z") == nil)
        #expect(yukonDate("2019-12-31T23:59:59Z") == nil)
        #expect(yukonDate("2026-12-14T10:00:00Z") != nil)
        #expect(yukonDate("2026-12-14T10:00:00.123456Z") != nil)
    }

    @Test("ArkhaiDraft keeps canonical en_US formatting inside briefs")
    func arkhaiCanonicalBriefLocale() throws {
        let draft = ArkhaiDraft(
            count: "2", hours: "4", ceiling: "30.00",
            quotes: "gpu-west-1 | H200 | 2 | 4 | USD | 3.00 | 1.00 | 2028-01-01T00:00Z"
        )
        let now = Date(timeIntervalSince1970: 1_765_000_000)
        let rows = draft.compare(at: now)
        let selected = try #require(draft.selectReview(1, at: now))
        let brief = try #require(selected.brief(rows))
        #expect(brief.contains("USD\u{00A0}13.00"))
        #expect(brief.contains("USD\u{00A0}30.00"))
    }

    @Test("DarkbloomCooling.Fan.id and DarkbloomInsights totals never trap or wrap on NaN/UInt64.max")
    func darkbloomBreakUINaNAndOverflowSafety() {
        let nanFan = DarkbloomCooling.Fan(name: "Left Exhaust", rpm: .nan, maxRpm: .nan)
        #expect(nanFan.id == "Left Exhaust-0")
        let infFan = DarkbloomCooling.Fan(name: "Right", rpm: .infinity, maxRpm: .infinity)
        #expect(infFan.id == "Right-0")
        let maxedDay = DarkbloomInsights.Day(id: "2026-12-14", workMicroUsd: .max, baseRewardMicroUsd: 500)
        #expect(maxedDay.totalMicroUsd == .max)
        let maxedTotals = DarkbloomInsights.Totals(workMicroUsd: .max, baseRewardMicroUsd: 1)
        #expect(maxedTotals.totalMicroUsd == .max)
    }

    @Test("DarkbloomActionGraph sanitizes multiline extreme daemon text and keeps button labels bounded")
    func darkbloomActionGraphSanitizesWorstCaseText() {
        let hugeReadiness = String(repeating: "Awaiting attestation\nنور الهدى <script>alert(1)</script> Benachrichtigungseinstellungen ", count: 20)
        let model = DarkbloomSnapshot.Model(
            id: "bartholomew-fitzgerald/Qwen3.8-235B-A22B-UD-Q4_K_XL-FINAL-v12",
            displayName: "Aleksandra Wiśniewska-Kowalczyk · Benachrichtigungseinstellungen <script>alert(1)</script>",
            sizeGb: 18,
            memoryGb: 20,
            downloaded: false,
            eligible: true,
            network: true
        )
        let gUntrusted = DarkbloomActionGraph.evaluate(
            state: .serving, connected: true, isOn: true, alsoServe: true, canAlsoServe: true,
            installProgress: nil,
            snapshot: DarkbloomSnapshot(linked: true, state: "running", providerStatus: "untrusted", models: [model], readiness: hugeReadiness),
            cloudEarnings: nil, cloudEarningsError: nil, linking: nil, recommended: model,
            eligibleCount: 1, activeDownloadModel: nil, activeChatModelID: nil, localEndpointAvailable: true,
            pausedByQoS: false, qosDecision: .allow, localBurstYielded: false, lastHandoffNote: nil,
            resourcePolicyNeedsApply: false, networkServingAllowed: true, offlineSessionEnforced: false,
            securityProfileTitle: "All modes", idleMaxRAMGB: 0
        )
        // Needs model fires first; button label stays crisp "Download Model", not a 90-char model name
        #expect(gUntrusted.nextStep?.primaryTitle == "Download Model")
        #expect(gUntrusted.blockers.contains(where: { $0.id == "identity_unverified" }))
        let unverifiedBlocker = gUntrusted.blockers.first(where: { $0.id == "identity_unverified" })
        #expect((unverifiedBlocker?.detail.count ?? 0) <= 280)
        #expect(unverifiedBlocker?.detail.contains("\n") == false)
    }

    @Test("PearlFormatting formats 1M+ context windows and handles 0/1/many counts")
    func pearlContextAndCountFormatting() {
        #expect(PearlFormatting.formatContextWindow(1_500_000)?.hasSuffix("M ctx") == true)
        #expect(PearlFormatting.formatMaxOutputTokens(2_000_000)?.hasSuffix("M out") == true)
        #expect(PearlFormatting.formatCount(1, singular: "model", plural: "models") == "1 model")
        #expect(PearlFormatting.formatCount(1_284, singular: "model", plural: "models").contains("models"))
    }
}
