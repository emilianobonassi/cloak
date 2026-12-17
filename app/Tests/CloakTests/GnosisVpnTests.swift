@testable import CloakChat
import CloakControl
import CloakFFI
import Foundation
import Testing

struct GnosisVpnTests {
    private func sampleDestination(
        id: String,
        name: String,
        country: String?,
        ready: Bool,
        active: Bool = false
    ) -> GnosisVpnDestinationDTO {
        GnosisVpnDestinationDTO(
            id: id,
            displayName: name,
            description: nil,
            country: country,
            address: "0x1111111111111111111111111111111111111111",
            hops: 2,
            source: "discovered",
            healthState: ready ? "ready" : "no_route",
            readyToConnect: ready,
            percentOfBest: ready ? 95 : nil,
            quickProbeRttMs: ready ? 42 : nil,
            slotsAvailable: ready ? 12 : nil,
            slotsTotal: ready ? 20 : nil,
            serverVersion: "1.4.2",
            lastError: nil,
            isRecent: false,
            isActive: active
        )
    }

    @Test func destinationFilterHandlesQueryAndReadyOnly() {
        let items = [
            sampleDestination(id: "berlin-a1b2", name: "Berlin Exit", country: "DE", ready: true),
            sampleDestination(id: "zurich-c3d4", name: "Zurich Exit", country: "CH", ready: false),
            sampleDestination(id: "amsterdam-e5f6", name: "Amsterdam Exit", country: "NL", ready: true),
        ]

        let ready = GnosisVpnDestinationFilter.apply(destinations: items, query: "", readyOnly: true)
        #expect(ready.map(\.id) == ["berlin-a1b2", "amsterdam-e5f6"])

        let byCountry = GnosisVpnDestinationFilter.apply(destinations: items, query: "ch", readyOnly: false)
        #expect(byCountry.map(\.id) == ["zurich-c3d4"])

        let combined = GnosisVpnDestinationFilter.apply(destinations: items, query: "ch", readyOnly: true)
        #expect(combined.isEmpty)
    }

    @Test func generationGuardRejectsStaleTokensAndRegressingRevisions() {
        var guardState = GnosisVpnGenerationGuard()
        let first = guardState.generation
        let acceptedFirst = guardState.accept(token: first, revision: 2)
        #expect(acceptedFirst)
        let acceptedRegressed = guardState.accept(token: first, revision: 1)
        #expect(!acceptedRegressed)

        let second = guardState.invalidate()
        #expect(second != first)
        #expect(!guardState.isCurrent(first))
        let acceptedStale = guardState.accept(token: first, revision: 3)
        #expect(!acceptedStale)
        let acceptedSecond = guardState.accept(token: second, revision: 3)
        #expect(acceptedSecond)
    }

    @Test func displayHelpersShortenAddressesAndMapStates() {
        #expect(
            GnosisVpnDisplayHelpers.shortMiddle("0x1234567890abcdef1234567890abcdef12345678")
                == "0x123456…345678"
        )
        #expect(GnosisVpnDisplayHelpers.binaryStateLabel("hashMismatch") == "Checksum mismatch")
        #expect(GnosisVpnDisplayHelpers.binaryStateLabel("verified") == "Verified")
    }

    @Test func ffiStatusAndPinRoundTripWorkWithoutPrivilegedDaemon() async throws {
        let tmp = FileManager.default.temporaryDirectory
            .resolvingSymlinksInPath()
            .appendingPathComponent("cloak-gvpn-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }

        let fakeCtl = tmp.appendingPathComponent("gnosis_vpn-ctl")
        try Data("#!/bin/sh\necho ok\n".utf8).write(to: fakeCtl)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fakeCtl.path)

        let snap = try await GnosisVpnEngine.status(
            dataDir: tmp.path,
            profile: .localOnly,
            offlineSessionEnforced: false,
            cloakTorRunning: false
        )
        #expect(!snap.posture.connectAllowed)
        #expect(snap.posture.code == "blocked_local_only")
        #expect(snap.torVsMixnet.count == 4)

        // Pinning a binary outside standard_install_dirs() must fail closed as unsafe.
        do {
            _ = try await GnosisVpnEngine.pinBinary(
                dataDir: tmp.path,
                role: "ctl",
                binaryPath: fakeCtl.path,
                expectedSha256: String(repeating: "a", count: 64)
            )
            Issue.record("Expected unsafe binary error when pinning outside standard install dirs")
        } catch let err as CloakFFIError {
            #expect(err.code == "gnosis_vpn_unsafe_binary")
        }

        // Pinning an arbitrary system binary with wrong basename must also be rejected.
        do {
            _ = try await GnosisVpnEngine.pinBinary(
                dataDir: tmp.path,
                role: "ctl",
                binaryPath: "/usr/bin/true",
                expectedSha256: String(repeating: "a", count: 64)
            )
            Issue.record("Expected unsafe binary error when pinning wrong basename")
        } catch let err as CloakFFIError {
            #expect(err.code == "gnosis_vpn_unsafe_binary")
        }
    }
}
