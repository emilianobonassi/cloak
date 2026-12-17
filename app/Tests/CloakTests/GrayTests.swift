@testable import CloakChat
import CloakDoor
import Foundation
import Testing

@Suite("MegaETH Gray.ai Cloud Provider")
struct GrayTests {
    @Test func routeMetadataAndBoundary() {
        let route = Door.MacRoute.gray
        #expect(route.rawValue == "gray")
        #expect(route.isCompatCloud)
        #expect(route.isCloud)
        #expect(!route.requiresStrictPrivacyBoundary)
        #expect(route.providerName == "MegaETH Gray.ai")
        #expect(route.title.contains("Gray.ai"))
        #expect(Door.MacRoute.allCases.contains(.gray))
    }

    @Test func keychainDescriptorAndSpendAnalytics() {
        #expect(ProviderKeychain.gray.account == "gray")
        #expect(ProviderKeychain.gray.label.contains("Gray.ai"))
        #expect(
            CloudSpendAnalytics.matchProvider(
                "MegaETH Gray.ai account (gCREDIT)",
                fallback: "boundless"
            ) == "gray"
        )
        #expect(CloudSpendAnalytics.displayName(for: "gray") == "MegaETH Gray.ai")
    }
}
