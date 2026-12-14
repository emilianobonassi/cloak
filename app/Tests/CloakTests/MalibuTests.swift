import CloakChat
import CloakControl
import CloakDoor
import Foundation
import Testing

@Suite("Malibu Work & Cloud Integration")
struct MalibuTests {
    @Test("Invite parser accepts synthetic URL fragment and bare MAL1 key without echoing secret")
    func inviteParserValidatesAndRedacts() {
        let syntheticKey = "MAL1-S-k1-example-TEST0000000000000000000000"
        let urlForm = "https://malibu.tech/j#/\(syntheticKey)"

        let parsedURL = MalibuParsedInvite.parse(urlForm)
        guard case .success(let fromURL) = parsedURL else {
            Issue.record("Expected valid URL invite parse")
            return
        }
        #expect(fromURL.normalizedKey == syntheticKey)
        #expect(String(describing: fromURL) == "[REDACTED_MALIBU_INVITE]")
        #expect(!fromURL.debugDescription.contains(syntheticKey))

        let parsedBare = MalibuParsedInvite.parse(syntheticKey)
        guard case .success(let fromBare) = parsedBare else {
            Issue.record("Expected valid bare invite parse")
            return
        }
        #expect(fromBare.normalizedKey == syntheticKey)

        // Rejects foreign hosts, missing fragments, whitespace, and malformed keys.
        #expect(MalibuParsedInvite.parse("https://evil.example/j#/\(syntheticKey)") == .failure(.wrongHost))
        #expect(MalibuParsedInvite.parse("https://malibu.tech/j") == .failure(.missingInviteFragment))
        #expect(MalibuParsedInvite.parse("MAL1-short") == .failure(.invalidFormat))
        #expect(MalibuParsedInvite.parse("\(syntheticKey)\nrm -rf /") == .failure(.invalidFormat))
    }

    @Test("Posture gate fails closed under LocalOnly, AnonCloud, and Offline Session")
    func postureGateFailsClosed() {
        #expect(MalibuPostureGate.support == .privateCloudOnly)
        #expect(!MalibuPostureGate.canUseNetwork(profileRaw: "localOnly", offline: false))
        #expect(!MalibuPostureGate.canUseNetwork(profileRaw: "anonCloud", offline: false))
        #expect(!MalibuPostureGate.canUseNetwork(profileRaw: "privateCloud", offline: true))
        #expect(!MalibuPostureGate.canUseNetwork(profileRaw: "", offline: false))
        #expect(MalibuPostureGate.canUseNetwork(profileRaw: "privateCloud", offline: false))
        #expect(MalibuPostureGate.blockReason(profileRaw: "anonCloud", offline: false) != nil)
        #expect(MalibuPostureGate.blockReason(profileRaw: "privateCloud", offline: false) == nil)
    }

    @Test("RateLimitGate applies 429 Retry-After backoff and defaults to 60s when omitted")
    func rateLimitGateHandles429() {
        let now = Date(timeIntervalSince1970: 1_765_000_000)
        var gate = RateLimitGate()

        #expect(!MalibuPostureGate.applyRateLimitIfNeeded(statusCode: 200, retryAfterHeader: nil, gate: &gate, now: now))
        #expect(!gate.isLimited(at: now))

        #expect(MalibuPostureGate.applyRateLimitIfNeeded(statusCode: 429, retryAfterHeader: nil, gate: &gate, now: now))
        #expect(gate.isLimited(at: now))
        #expect(gate.remainingSeconds(at: now) == 60)

        #expect(MalibuPostureGate.applyRateLimitIfNeeded(statusCode: 429, retryAfterHeader: "180", gate: &gate, now: now))
        #expect(gate.remainingSeconds(at: now) == 180)
    }

    @Test("Live /v1/status, /v1/stats/models, and /v1/models decode with honest non-TEE disclosures")
    func decodesPublicEndpointsHonestly() throws {
        let statusJSON = Data("""
        {
          "status": "ok",
          "degraded": false,
          "pool": { "total_providers": 12, "ready": 10, "busy": 1, "degraded": 1, "draining": 0, "unavailable": 0 },
          "models": [
            {
              "id": "glm-5.3-flash-uncensored",
              "provider_count": 8,
              "ready_provider_count": 7,
              "total_slots": 16,
              "slots_free": 11,
              "max_context_tokens": 131072,
              "available": true
            }
          ]
        }
        """.utf8)
        let status = try JSONDecoder().decode(MalibuStatusResponse.self, from: statusJSON)
        #expect(status.pool.ready == 10)
        #expect(status.models.first?.slotsFree == 11)

        let statsJSON = Data("""
        {
          "models": [
            {
              "model": "glm-5.3-flash-uncensored",
              "ttft_p50_ms": 412.5,
              "ttft_p95_ms": 980.0,
              "decode_tok_per_s_p50": 68.4,
              "uptime_24h_pct": 99.6,
              "cache_hit_rate_pct": 42.1,
              "sample_count_24h": 1500
            }
          ]
        }
        """.utf8)
        let stats = try JSONDecoder().decode(MalibuModelStatsResponse.self, from: statsJSON)
        #expect(stats.models.count == 1)
        #expect(stats.models[0].decodeTokPerSP50 == 68.4)

        let modelsJSON = Data("""
        {
          "data": [
            {
              "id": "glm-5.3-flash-uncensored",
              "owned_by": "malibu",
              "hash_verification": { "status": "all_verified", "verified_count": 7, "total_count": 7 },
              "compute_integrity": { "status": "unavailable" },
              "relay_blind_request_encryption": { "status": "required_unavailable" }
            }
          ]
        }
        """.utf8)
        let models = try JSONDecoder().decode(MalibuModelsResponse.self, from: modelsJSON)
        let disclosures = MalibuDisclosureSummary.evaluate(from: models)
        #expect(!disclosures.isTEEVerified)
        #expect(disclosures.weightHashStatus.contains("Weight hashes verified"))
        #expect(disclosures.computeIntegrityStatus.contains("do not prove honest compute"))
        #expect(disclosures.relayBlindStatus.contains("plaintext"))
        #expect(disclosures.creditsNotice.contains("USDC payouts are not live"))
    }

    @Test("Verified installer enforces pinned origin, SHA-256 TOCTOU check, and symlink rejection")
    func verifiedInstallerGuardsOriginHashAndSymlinks() throws {
        #expect(MalibuVerifiedInstaller.validateSourceURL(MalibuEndpoints.installScriptURL))
        #expect(MalibuVerifiedInstaller.validateSourceURL(MalibuEndpoints.uninstallScriptURL))
        #expect(!MalibuVerifiedInstaller.validateSourceURL(URL(string: "http://get.malibu.tech/install.sh")!))
        #expect(!MalibuVerifiedInstaller.validateSourceURL(URL(string: "https://evil.malibu.tech/install.sh")!))
        #expect(!MalibuVerifiedInstaller.validateSourceURL(URL(string: "https://get.malibu.tech/other.sh")!))

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("malibu-installer-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let file = dir.appendingPathComponent("install.sh")
        let bytes = Data("#!/bin/bash\necho ok\n".utf8)
        try bytes.write(to: file)
        let sha = MalibuVerifiedInstaller.sha256Hex(of: bytes)
        #expect(MalibuVerifiedInstaller.verifyStagedFileMatches(path: file.path, expectedSHA256Hex: sha))

        // Tampering on disk fails TOCTOU check.
        try Data("#!/bin/bash\necho tampered\n".utf8).write(to: file)
        #expect(!MalibuVerifiedInstaller.verifyStagedFileMatches(path: file.path, expectedSHA256Hex: sha))

        // Symlink swap is rejected via O_NOFOLLOW.
        let link = dir.appendingPathComponent("link.sh")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: file)
        let tamperedSha = MalibuVerifiedInstaller.sha256Hex(of: Data("#!/bin/bash\necho tampered\n".utf8))
        #expect(!MalibuVerifiedInstaller.verifyStagedFileMatches(path: link.path, expectedSHA256Hex: tamperedSha))
    }

    @Test("CLI diagnostic actions use fixed read-only argv arrays and never invoke a shell")
    func cliActionsAreFixedArgvOnly() {
        for action in MalibuCLIAction.allCases {
            #expect(!action.arguments.isEmpty)
            #expect(!action.arguments.contains("sh"))
            #expect(!action.arguments.contains("-c"))
        }
        #expect(MalibuCLIAction.autotuneCheckJSON.arguments.contains("--no-submit-hardware-evidence"))
        #expect(!MalibuCLIAction.updateCheck.isOfflineSafe)
    }

    @Test("Door.MacRoute includes Malibu as an OpenAI-compatible non-strict-enclave cloud route")
    func doorRouteRegistersMalibu() {
        #expect(Door.MacRoute.malibu.rawValue == "malibu")
        #expect(Door.MacRoute.malibu.isCloud)
        #expect(Door.MacRoute.malibu.isCompatCloud)
        #expect(!Door.MacRoute.malibu.requiresStrictPrivacyBoundary)
    }
}
