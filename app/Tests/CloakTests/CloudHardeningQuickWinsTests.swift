import CloakChat
import CloakDoor
import Foundation
import Testing

@Suite("Cloud 14-Provider Hardening Quick Wins")
struct CloudHardeningQuickWinsTests {
    @Test func strictPrivacyBoundaryRoutesAndPreChargeClassification() {
        let strictRoutes: [Door.MacRoute] = [
            .near,
            .phala,
            .orbioIncognito,
            .openGradientPrivate,
            .openGradientVerified,
        ]
        for route in strictRoutes {
            #expect(route.requiresStrictPrivacyBoundary)
        }
        let nonStrictRoutes: [Door.MacRoute] = [
            .local,
            .venice,
            .surplus,
            .tempo,
            .zkapi,
            .primeInference,
            .openRouter,
            .engy,
            .deepInfra,
            .akashMl,
            .chutes,
            .orbioGateway,
        ]
        for route in nonStrictRoutes {
            #expect(!route.requiresStrictPrivacyBoundary)
        }

        #expect(Door.MacRoute.openRouter.title == "OpenRouter · API Key")
        #expect(Door.isDefinitePreChargeFailure(CloakDoor.Failure(501, "chutes_e2ee_not_configured", "blocked")))
        #expect(Door.isDefinitePreChargeFailure(CloakDoor.Failure(403, "offline_session", "offline")))
        #expect(Door.isDefinitePreChargeFailure(CloakDoor.Failure(403, "wallet_terms_required", "terms")))
        #expect(!Door.isDefinitePreChargeFailure(CloakDoor.Failure(502, "provider_failed", "drop")))
    }

    @Test func providerUsageReceiptsAndAnalyticsAttribution() {
        let phalaUsage = CloudUsageReceipt.forProviderCompletion(
            rail: "Phala account (API key)",
            promptTokens: 1_000,
            answerTokens: 500,
            inputPerMillionUSD: 1,
            outputPerMillionUSD: 2
        )
        #expect(phalaUsage.status == .estimated)
        #expect(phalaUsage.costSource == .estimated)
        #expect(phalaUsage.computeValueMicroUSD == 2_000)
        #expect(phalaUsage.promptTokens == 1_000)
        #expect(phalaUsage.completionTokens == 500)

        let engyUsage = CloudUsageReceipt.forProviderCompletion(
            rail: "Engy (SN53) · API Key",
            promptTokens: 200,
            answerTokens: 50
        )
        #expect(engyUsage.status == .unresolved)
        #expect(engyUsage.costSource == .unknown)
        #expect(engyUsage.computeValueMicroUSD == nil)

        #expect(CloudSpendAnalytics.matchProvider("Phala account (API key)", fallback: "boundless") == "phala")
        #expect(CloudSpendAnalytics.matchProvider("Orbio Incognito · Attested Private Text", fallback: "boundless") == "orbio_incognito")
        #expect(CloudSpendAnalytics.matchProvider("OpenGradient Verified · Base $OPG x402", fallback: "boundless") == "opengradient_verified")
        #expect(CloudSpendAnalytics.matchProvider("Prime Inference · API Key", fallback: "boundless") == "prime_inference")
        #expect(CloudSpendAnalytics.displayName(for: "phala") == "Phala")
        #expect(CloudSpendAnalytics.displayName(for: "prime_inference") == "Prime")
        #expect(CloudSpendAnalytics.displayName(for: "opengradient_verified") == "OpenGradient Verified")
    }
}
