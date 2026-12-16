import CloakChat
import CloakDoor
import Foundation
import Testing

@Suite("Arcium Blackthorn Cloud Provider")
struct BlackthornTests {
    @Test func routeMetadataAndStrictPrivacyBoundary() {
        let route = Door.MacRoute.blackthorn
        #expect(route.rawValue == "blackthorn")
        #expect(route.isCompatCloud)
        #expect(route.requiresStrictPrivacyBoundary)
        #expect(route.providerName == "Blackthorn")
        #expect(route.title.contains("Blackthorn"))
        #expect(route.title.contains("MPC"))
        #expect(Door.MacRoute.allCases.contains(.blackthorn))
    }

    @Test func keychainDescriptorAndSpendAnalyticsAttribution() {
        #expect(ProviderKeychain.blackthorn.account == "blackthorn")
        #expect(ProviderKeychain.blackthorn.label.contains("Blackthorn"))
        #expect(
            CloudSpendAnalytics.matchProvider(
                "Arcium Blackthorn portal credits (GPU-CC + MPC)",
                fallback: "boundless"
            ) == "blackthorn"
        )
        #expect(CloudSpendAnalytics.displayName(for: "blackthorn") == "Blackthorn")

        let usage = CloudUsageReceipt.forProviderCompletion(
            rail: "Arcium Blackthorn portal credits (GPU-CC + MPC)",
            promptTokens: 2_000,
            answerTokens: 500
        )
        #expect(usage.promptTokens == 2_000)
        #expect(usage.completionTokens == 500)
        #expect(usage.status == .unresolved)
        #expect(usage.costSource == .unknown)
    }

    @Test func preChargeClassificationAndRouteTransportDescription() {
        #expect(
            Door.isDefinitePreChargeFailure(
                CloakDoor.Failure(403, "offline_session", "offline")
            )
        )
        let transport = Door.routeTransportDescription(
            .blackthorn,
            nearTor: true,
            tokenTor: true,
            primeTor: true,
            orbioTor: true
        )
        #expect(transport.contains("Blackthorn"))
        #expect(transport.contains("MPC"))
    }
}
