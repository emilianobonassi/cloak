import CloakFFI
import Foundation
import Testing

@Suite("PQC Local Audit DTOs, Presentation & FFI Contract")
struct PqcAuditTests {
    @Test("DTOs decode camelCase Rust JSON and group findings Upgrade -> Manual -> Quantum-Ready")
    func decodingAndScorecardGrouping() throws {
        let json = """
        {
          "schemaVersion": "cloak.pqc-audit.v1",
          "mode": "offlineMachine",
          "offlineOnly": true,
          "targetLabel": "This Mac",
          "scannedAt": "2026-12-14T19:00:00Z",
          "platform": "macOS 26.2 (aarch64)",
          "summary": {
            "quantumReady": 1,
            "upgradeRecommended": 1,
            "manualCheck": 1,
            "notInUseCount": 2,
            "filesScanned": 0,
            "symlinksSkipped": 0,
            "bytesSent": 0
          },
          "findings": [
            {
              "id": "openssl:homebrew",
              "technology": "openssl",
              "title": "OpenSSL & TLS Tooling",
              "source": "machine",
              "evidence": "/opt/homebrew/bin/openssl: OpenSSL 3.5.0",
              "status": "quantumReady",
              "urgency": "prepare_soon",
              "owner": "you",
              "summary": "OpenSSL 3.5+ enables hybrid X25519MLKEM768.",
              "verifyCommand": "openssl version",
              "cookbookId": "openssl"
            },
            {
              "id": "1password:version",
              "technology": "1password",
              "title": "1Password CLI & Vaults",
              "source": "machine",
              "evidence": "op: 2.30.0",
              "status": "manualCheck",
              "urgency": "track_and_plan",
              "owner": "vendor",
              "summary": "Vault wrapping is vendor-managed RSA-2048.",
              "verifyCommand": "op --version",
              "cookbookId": "1password"
            },
            {
              "id": "pins:ssh-kex-pin",
              "technology": "pins",
              "title": "Classical Algorithm Pin",
              "source": "machine",
              "evidence": "effective SSH KexAlgorithms starts with ecdh-sha2-nistp256 (classical)",
              "status": "upgradeRecommended",
              "urgency": "fix_now",
              "owner": "you",
              "summary": "Override KexAlgorithms in ~/.ssh/config.",
              "verifyCommand": "ssh -G github.com | grep -i '^kexalgorithms'",
              "cookbookId": "pins"
            }
          ],
          "notInUse": ["wireguard (wg not found)", "sops (sops not found)"],
          "notes": ["Offline local audit only — 0 bytes left this Mac."]
        }
        """

        let report = try JSONDecoder().decode(PqcAuditReportDTO.self, from: Data(json.utf8))
        #expect(report.offlineOnly)
        #expect(report.summary.bytesSent == 0)
        #expect(report.findings.count == 3)

        let groups = PqcAuditPresentation.groupedFindings(from: report)
        #expect(groups.map(\.status) == [.upgradeRecommended, .manualCheck, .quantumReady])
        #expect(groups[0].findings.first?.technology == "pins")
        #expect(groups[1].findings.first?.owner == "vendor")
        #expect(groups[2].findings.first?.technology == "openssl")
    }

    @Test("Four-state honesty captions stay calm and accurate across all phases")
    func honestyCaptions() throws {
        let idle = PqcAuditPresentation.honestyCaption(for: .idle)
        #expect(idle.contains("Not scanned yet"))
        #expect(idle.contains("send nothing"))

        let scanning = PqcAuditPresentation.honestyCaption(for: .scanning(target: "This Mac"))
        #expect(scanning.contains("Scanning This Mac"))

        let emptyJSON = """
        {
          "schemaVersion": "cloak.pqc-audit.v1",
          "mode": "offlineRepo",
          "offlineOnly": true,
          "targetLabel": "demo-repo",
          "scannedAt": "2026-12-14T19:00:00Z",
          "platform": "macOS 26.2 (aarch64)",
          "summary": {
            "quantumReady": 0,
            "upgradeRecommended": 0,
            "manualCheck": 0,
            "notInUseCount": 0,
            "filesScanned": 4,
            "symlinksSkipped": 0,
            "bytesSent": 0
          },
          "findings": [],
          "notInUse": [],
          "notes": []
        }
        """
        let emptyReport = try JSONDecoder().decode(PqcAuditReportDTO.self, from: Data(emptyJSON.utf8))
        let ready = PqcAuditPresentation.honestyCaption(for: .ready(report: emptyReport))
        #expect(ready.contains("demo-repo"))

        let failed = PqcAuditPresentation.honestyCaption(for: .failed(message: "Permission denied"))
        #expect(failed.contains("Permission denied"))
    }

    @Test("Live TLS probe UI gate fails closed on LocalOnly, Offline Session, and missing Tor")
    func liveProbeGateFailClosed() {
        let localGate = PqcAuditPresentation.liveProbeGate(
            securityProfileRaw: "localOnly",
            offlineSessionEnforced: false,
            preferTor: false,
            torSocketAvailable: true
        )
        #expect(!localGate.allowed)
        #expect(localGate.reason?.contains("Local-only") == true)

        let offlineGate = PqcAuditPresentation.liveProbeGate(
            securityProfileRaw: "privateCloud",
            offlineSessionEnforced: true,
            preferTor: false,
            torSocketAvailable: true
        )
        #expect(!offlineGate.allowed)
        #expect(offlineGate.reason?.contains("Offline Session") == true)

        let anonNoTor = PqcAuditPresentation.liveProbeGate(
            securityProfileRaw: "anonCloud",
            offlineSessionEnforced: false,
            preferTor: false,
            torSocketAvailable: false
        )
        #expect(!anonNoTor.allowed)
        #expect(anonNoTor.useTor)

        let anonWithTor = PqcAuditPresentation.liveProbeGate(
            securityProfileRaw: "anonCloud",
            offlineSessionEnforced: false,
            preferTor: false,
            torSocketAvailable: true
        )
        #expect(anonWithTor.allowed)
        #expect(anonWithTor.useTor)

        let privateDirect = PqcAuditPresentation.liveProbeGate(
            securityProfileRaw: "privateCloud",
            offlineSessionEnforced: false,
            preferTor: false,
            torSocketAvailable: false
        )
        #expect(privateDirect.allowed)
        #expect(!privateDirect.useTor)
    }

    @Test("Domain validator blocks private, loopback, IP literals, and flag injection")
    func domainValidatorSafety() {
        #expect(PqcAuditPresentation.isValidProbeDomain("example.com"))
        #expect(PqcAuditPresentation.isValidProbeDomain("api.cloudflare.com"))
        #expect(!PqcAuditPresentation.isValidProbeDomain(""))
        #expect(!PqcAuditPresentation.isValidProbeDomain("localhost"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("127.0.0.1"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("169.254.169.254"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("dev.local"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("db.internal"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("-connect"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("https://example.com"))
        #expect(!PqcAuditPresentation.isValidProbeDomain("example.com/path"))
    }

    @Test("FFI round-trip: pqc.cookbook, offline pqc.scan_repo, and LocalOnly live probe refusal")
    func ffiContractRoundTrip() async throws {
        let sshCookbook = try CloakFFI.pqcCookbook(technology: "openssh")
        #expect(sshCookbook.technology == "openssh")
        #expect(!sshCookbook.steps.isEmpty)
        #expect(sshCookbook.verifyCommand.contains("ssh -G"))

        let allCookbooks = try CloakFFI.listPqcCookbooks()
        #expect(allCookbooks.count >= 18)

        let tmp = FileManager.default.temporaryDirectory
            .appending(path: "cloak-pqc-ffi-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }
        try Data("module example.com/test\n\ngo 1.22\n".utf8).write(to: tmp.appending(path: "go.mod"))

        let repoReport = try await CloakFFI.scanPqcRepoAsync(at: tmp.path)
        #expect(repoReport.offlineOnly)
        #expect(repoReport.summary.bytesSent == 0)
        #expect(repoReport.findings.contains { $0.technology == "go" && $0.status == .upgradeRecommended })

        do {
            _ = try await CloakFFI.probePqcTlsEndpoint(
                host: "example.com",
                securityProfile: "localOnly",
                offlineSessionEnforced: false,
                viaTor: false,
                torSocksProxy: nil
            )
            Issue.record("Expected LocalOnly live TLS probe to fail closed")
        } catch let err as CloakFFIError {
            #expect(err.code == "local_only_profile")
        }
    }
}
