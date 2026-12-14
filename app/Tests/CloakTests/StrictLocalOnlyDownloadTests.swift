import CloakChat
@testable import CloakSupervisor
import Testing

@Suite("Strict Local only zero external egress & download mode gate")
struct StrictLocalOnlyDownloadTests {
    @Test("allowsDirectModelDownloads is true only for All modes")
    func allowsDirectModelDownloadsRequiresAllModes() {
        #expect(!SecurityProfile.localOnly.allowsDirectModelDownloads)
        #expect(!SecurityProfile.anonCloud.allowsDirectModelDownloads)
        #expect(SecurityProfile.privateCloud.allowsDirectModelDownloads)
    }

    @Test("DownloadModeBlockReason evaluates every profile and offline combination")
    func blockReasonCoversFullProfileMatrix() {
        #expect(DownloadModeBlockReason.evaluate(profile: .localOnly, offlineSessionEnforced: false) == .localOnly)
        #expect(DownloadModeBlockReason.evaluate(profile: .anonCloud, offlineSessionEnforced: false) == .anonOnly)
        #expect(DownloadModeBlockReason.evaluate(profile: .privateCloud, offlineSessionEnforced: false) == nil)
        #expect(DownloadModeBlockReason.evaluate(profile: .localOnly, offlineSessionEnforced: true) == .offlineSession)
        #expect(DownloadModeBlockReason.evaluate(profile: .anonCloud, offlineSessionEnforced: true) == .offlineSession)
        #expect(DownloadModeBlockReason.evaluate(profile: .privateCloud, offlineSessionEnforced: true) == .offlineSession)
    }

    @Test("Local only flags any external traffic as leak even when provisioningActive is true")
    func localOnlyNeverPermitsProvisioningEgress() {
        let dirSock = NetworkTrafficMonitor.ExternalSocket(
            pid: 10, processName: "RegentsCloak", remoteAddress: "18.155.129.30", remotePort: 443, isTor: false
        )
        let torSock = NetworkTrafficMonitor.ExternalSocket(
            pid: 11, processName: "tor", remoteAddress: "185.220.101.1", remotePort: 9001, isTor: true
        )
        #expect(
            NetworkTrafficMonitor.evaluatePolicy(
                profileRaw: "localOnly", torState: .off, torBps: 0, directBps: 1024,
                externalSockets: [dirSock], provisioningActive: true, offlineSessionEnforced: false
            ).0 == .localOnlyLeak
        )
        #expect(
            NetworkTrafficMonitor.evaluatePolicy(
                profileRaw: "localOnly", torState: .on, torBps: 512, directBps: 0,
                externalSockets: [torSock], provisioningActive: true, offlineSessionEnforced: false
            ).0 == .localOnlyLeak
        )
        #expect(
            NetworkTrafficMonitor.evaluatePolicy(
                profileRaw: "anonCloud", torState: .on, torBps: 0, directBps: 1024,
                externalSockets: [dirSock], provisioningActive: true, offlineSessionEnforced: false
            ).0 == .torOnlyDirectLeak
        )
        #expect(
            NetworkTrafficMonitor.evaluatePolicy(
                profileRaw: "privateCloud", torState: .off, torBps: 0, directBps: 4096,
                externalSockets: [dirSock], provisioningActive: true, offlineSessionEnforced: false
            ).0 == .authorizedProvisioning
        )
    }

    @Test("Local only allowed/blocked descriptions reflect strict zero external egress")
    func localOnlyDescriptionsReflectZeroEgress() {
        #expect(SecurityProfile.localOnly.allowedItems.allSatisfy { !$0.lowercased().contains("downloads you start") })
        #expect(SecurityProfile.localOnly.blockedItems.contains { $0.lowercased().contains("hugging face") })
    }
}
